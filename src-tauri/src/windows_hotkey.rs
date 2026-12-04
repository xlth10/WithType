//! Passive Windows single-modifier gestures. The hook neither suppresses keys
//! nor retains ordinary keystrokes. Dispatch stays off the hook thread.
use std::time::{Duration, Instant};

const HOLD_THRESHOLD: Duration = Duration::from_millis(280);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Modifier {
    Alt,
    Control,
    Shift,
}

fn modifier(value: &str) -> Option<Modifier> {
    let value = value.trim();
    if value.contains('+') {
        return None;
    }
    match value
        .replace([' ', '-', '_'], "")
        .to_ascii_lowercase()
        .as_str()
    {
        "rightalt" | "rightoption" | "rightopt" | "ralt" | "roption" | "ropt" => {
            Some(Modifier::Alt)
        }
        "rightcontrol" | "rightctrl" | "rcontrol" | "rctrl" => Some(Modifier::Control),
        "rightshift" | "rshift" => Some(Modifier::Shift),
        _ => None,
    }
}

pub(crate) fn canonical_name(value: &str) -> Option<&'static str> {
    Some(match modifier(value)? {
        Modifier::Alt => "RightAlt",
        Modifier::Control => "RightControl",
        Modifier::Shift => "RightShift",
    })
}

#[derive(Debug, PartialEq)]
enum Decision {
    Trigger(String),
    Stop,
}

struct Press {
    key: Modifier,
    kind: String,
    down_at: Instant,
    can_hold: bool,
    started: bool,
    chord: bool,
}

#[derive(Default)]
struct Gesture(Option<Press>);
impl Gesture {
    fn down(
        &mut self,
        key: Option<Modifier>,
        kind: Option<&str>,
        now: Instant,
        blocked: bool,
        recording: bool,
    ) {
        if let Some(press) = self.0.as_mut() {
            if key != Some(press.key) {
                press.chord = true;
            }
            return;
        }
        if let (false, Some(key), Some(kind)) = (blocked, key, kind) {
            self.0 = Some(Press {
                key,
                kind: kind.into(),
                down_at: now,
                can_hold: !recording && matches!(kind, "dictation" | "ask" | "action"),
                started: false,
                chord: false,
            });
        }
    }

    fn tick(&mut self, now: Instant, blocked: bool) -> Option<Decision> {
        let press = self.0.as_mut()?;
        press.chord |= blocked;
        if press.can_hold
            && !press.chord
            && !press.started
            && now.duration_since(press.down_at) >= HOLD_THRESHOLD
        {
            press.started = true;
            return Some(Decision::Trigger(press.kind.clone()));
        }
        None
    }

    fn up(&mut self, key: Modifier, now: Instant, blocked: bool) -> Vec<Decision> {
        if self.0.as_ref().is_none_or(|press| press.key != key) {
            return vec![];
        }
        let overdue = self.tick(now, blocked);
        let press = self.0.take().unwrap();
        if press.started {
            return overdue.into_iter().chain([Decision::Stop]).collect();
        }
        if press.chord {
            vec![]
        } else {
            vec![Decision::Trigger(press.kind)]
        }
    }
}

#[cfg(windows)]
mod native {
    use super::*;
    use std::{
        collections::HashMap,
        ptr,
        sync::{atomic::Ordering, mpsc, Mutex, OnceLock},
        thread,
    };
    use tauri::{AppHandle, Manager};
    use windows_sys::Win32::{
        Foundation::{LPARAM, LRESULT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Input::KeyboardAndMouse::{
                GetAsyncKeyState, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_RCONTROL, VK_RMENU,
                VK_RSHIFT, VK_RWIN,
            },
            WindowsAndMessaging::{
                CallNextHookEx, GetMessageW, KillTimer, SetTimer, SetWindowsHookExW,
                UnhookWindowsHookEx, KBDLLHOOKSTRUCT, LLKHF_INJECTED, MSG, WH_KEYBOARD_LL,
                WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_TIMER,
            },
        },
    };

    struct Hook {
        app: AppHandle,
        bindings: Mutex<HashMap<String, Modifier>>,
        gesture: Mutex<Gesture>,
        dispatch: mpsc::Sender<Decision>,
    }
    static HOOK: OnceLock<Result<Hook, String>> = OnceLock::new();

    fn capture(hook: &Hook) -> bool {
        hook.app
            .state::<crate::ShortcutCaptureState>()
            .0
            .load(Ordering::SeqCst)
    }
    fn recording(hook: &Hook) -> bool {
        hook.app
            .state::<crate::InteractionActiveState>()
            .capturing
            .load(Ordering::SeqCst)
    }
    fn other_modifier_is_down(key: u16) -> bool {
        [
            VK_LCONTROL,
            VK_LMENU,
            VK_LSHIFT,
            VK_LWIN,
            VK_RCONTROL,
            VK_RMENU,
            VK_RSHIFT,
            VK_RWIN,
        ]
        .into_iter()
        .any(|other| other != key && unsafe { GetAsyncKeyState(i32::from(other)) } < 0)
    }

    unsafe extern "system" fn callback(code: i32, message: WPARAM, info: LPARAM) -> LRESULT {
        if code >= 0 && info != 0 {
            if let Some(Ok(hook)) = HOOK.get() {
                let event = unsafe { &*(info as *const KBDLLHOOKSTRUCT) };
                let key = match event.vkCode as u16 {
                    VK_RMENU => Some(Modifier::Alt),
                    VK_RCONTROL => Some(Modifier::Control),
                    VK_RSHIFT => Some(Modifier::Shift),
                    _ => None,
                };
                if let Ok(mut gesture) = hook.gesture.lock() {
                    let now = Instant::now();
                    let blocked = capture(hook);
                    match message as u32 {
                        WM_KEYDOWN | WM_SYSKEYDOWN if event.flags & LLKHF_INJECTED == 0 => {
                            let bound =
                                key.and_then(|key| {
                                    hook.bindings.lock().ok()?.iter().find_map(|(kind, bound)| {
                                        (*bound == key).then(|| kind.clone())
                                    })
                                });
                            gesture.down(
                                key,
                                bound.as_deref(),
                                now,
                                blocked
                                    || (key.is_some()
                                        && other_modifier_is_down(event.vkCode as u16)),
                                recording(hook),
                            );
                        }
                        WM_KEYUP | WM_SYSKEYUP if event.flags & LLKHF_INJECTED == 0 => {
                            if let Some(key) = key {
                                for decision in gesture.up(key, now, blocked) {
                                    let _ = hook.dispatch.send(decision);
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        unsafe { CallNextHookEx(ptr::null_mut(), code, message, info) }
    }

    fn start(app: &AppHandle) -> Result<Hook, String> {
        let (dispatch, received) = mpsc::channel();
        let worker_app = app.clone();
        thread::Builder::new()
            .name("withtype-shortcut-dispatch".into())
            .spawn(move || {
                while let Ok(decision) = received.recv() {
                    match decision {
                        Decision::Trigger(kind) => {
                            crate::dispatch_shortcut_kind(&worker_app, &kind)
                        }
                        Decision::Stop => crate::background::trigger(&worker_app, "stop-recording"),
                    }
                }
            })
            .map_err(|error| error.to_string())?;
        let (ready, started) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("withtype-modifier-hook".into())
            .spawn(move || unsafe {
                let handle = SetWindowsHookExW(
                    WH_KEYBOARD_LL,
                    Some(callback),
                    GetModuleHandleW(ptr::null()),
                    0,
                );
                if handle.is_null() {
                    let _ = ready.send(Err(std::io::Error::last_os_error().to_string()));
                    return;
                }
                let timer = SetTimer(ptr::null_mut(), 0, 15, None);
                if timer == 0 {
                    let _ = ready.send(Err(std::io::Error::last_os_error().to_string()));
                } else {
                    let _ = ready.send(Ok(()));
                    let mut message: MSG = std::mem::zeroed();
                    while GetMessageW(&mut message, ptr::null_mut(), 0, 0) > 0 {
                        if message.message == WM_TIMER && message.wParam == timer {
                            if let Some(Ok(hook)) = HOOK.get() {
                                if let Ok(mut gesture) = hook.gesture.lock() {
                                    let busy = recording(hook)
                                        && gesture
                                            .0
                                            .as_ref()
                                            .is_some_and(|press| press.can_hold && !press.started);
                                    if let Some(decision) =
                                        gesture.tick(Instant::now(), capture(hook) || busy)
                                    {
                                        let _ = hook.dispatch.send(decision);
                                    }
                                }
                            }
                        }
                    }
                    KillTimer(ptr::null_mut(), timer);
                }
                UnhookWindowsHookEx(handle);
            })
            .map_err(|error| error.to_string())?;
        started.recv().map_err(|error| error.to_string())??;
        Ok(Hook {
            app: app.clone(),
            bindings: Mutex::new(HashMap::new()),
            gesture: Mutex::new(Gesture::default()),
            dispatch,
        })
    }

    pub(crate) fn set_binding(
        app: &AppHandle,
        kind: &str,
        value: Option<&str>,
    ) -> Result<(), String> {
        let hook = HOOK
            .get_or_init(|| start(app))
            .as_ref()
            .map_err(Clone::clone)?;
        let mut bindings = hook.bindings.lock().map_err(|error| error.to_string())?;
        if let Some(value) = value {
            bindings.insert(kind.into(), modifier(value).ok_or("不支持这个单修饰键")?);
        } else {
            bindings.remove(kind);
        }
        drop(bindings);
        if let Ok(mut gesture) = hook.gesture.lock() {
            if gesture
                .0
                .as_ref()
                .is_some_and(|press| press.kind == kind && !press.started)
            {
                gesture.0 = None;
            }
        }
        Ok(())
    }
}
#[cfg(windows)]
pub(crate) use native::set_binding;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn right_side_aliases_match_mac_imports_without_accepting_combos() {
        assert_eq!(canonical_name("RightOption"), Some("RightAlt"));
        assert_eq!(canonical_name("right ctrl"), Some("RightControl"));
        assert_eq!(canonical_name("RightShift"), Some("RightShift"));
        assert_eq!(canonical_name("RightAlt+A"), None);
        assert_eq!(canonical_name("LeftAlt"), None);
    }

    #[test]
    fn tap_toggles_and_hold_starts_at_threshold_then_stops_on_release() {
        let now = Instant::now();
        let mut gesture = Gesture::default();
        gesture.down(Some(Modifier::Alt), Some("dictation"), now, false, false);
        assert_eq!(
            gesture.up(Modifier::Alt, now + Duration::from_millis(279), false),
            [Decision::Trigger("dictation".into())]
        );
        gesture.down(Some(Modifier::Control), Some("ask"), now, false, false);
        assert_eq!(
            gesture.tick(now + HOLD_THRESHOLD, false),
            Some(Decision::Trigger("ask".into()))
        );
        assert_eq!(
            gesture.up(Modifier::Control, now + HOLD_THRESHOLD, false),
            [Decision::Stop]
        );
        gesture.down(Some(Modifier::Shift), Some("action"), now, false, false);
        assert_eq!(
            gesture.up(Modifier::Shift, now + HOLD_THRESHOLD, false),
            [Decision::Trigger("action".into()), Decision::Stop]
        );
    }

    #[test]
    fn chords_and_capture_cancel_without_leaking_a_started_recording() {
        let now = Instant::now();
        let mut gesture = Gesture::default();
        for blocked in [true, false] {
            gesture.down(Some(Modifier::Alt), Some("dictation"), now, blocked, false);
            gesture.down(None, None, now, false, false);
            assert_eq!(gesture.tick(now + HOLD_THRESHOLD, false), None);
            assert!(gesture
                .up(Modifier::Alt, now + HOLD_THRESHOLD, false)
                .is_empty());
        }
        gesture.down(Some(Modifier::Alt), Some("dictation"), now, false, false);
        assert!(gesture.tick(now + HOLD_THRESHOLD, false).is_some());
        gesture.down(None, None, now, false, true);
        assert_eq!(
            gesture.up(Modifier::Alt, now + HOLD_THRESHOLD, false),
            [Decision::Stop]
        );
    }
}
