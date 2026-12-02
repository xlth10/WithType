//! macOS single-modifier hotkeys (`RightOption`, `RightCommand`, etc.) with hybrid tap-or-hold.
//! Uses a passive `CGEventTapOptionListenOnly` tap on a dedicated CFRunLoop thread so combos
//! such as `RightOption + 2` or `RightCmd + C` cleanly cancel the single-modifier trigger.

use std::{
    collections::HashMap,
    ffi::c_void,
    ptr,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex, OnceLock,
    },
    thread,
    time::Duration,
};
use tauri::{AppHandle, Emitter, Manager};

type CF = *const c_void;

const K_CG_HID_EVENT_TAP: u32 = 0;
const K_CG_HEAD_INSERT_EVENT_TAP: u32 = 0;
const K_CG_EVENT_TAP_OPTION_LISTEN_ONLY: u32 = 1;
const K_CG_EVENT_KEY_DOWN: u32 = 10;
const K_CG_EVENT_FLAGS_CHANGED: u32 = 12;
const K_CG_EVENT_TAP_DISABLED_BY_TIMEOUT: u32 = 0xFFFFFFFE;
const K_CG_EVENT_TAP_DISABLED_BY_USER_INPUT: u32 = 0xFFFFFFFF;
const K_CG_KEYBOARD_EVENT_KEYCODE: u32 = 9;

const FLAG_SHIFT: u64 = 0x0002_0000;
const FLAG_CONTROL: u64 = 0x0004_0000;
const FLAG_ALTERNATE: u64 = 0x0008_0000;
const FLAG_COMMAND: u64 = 0x0010_0000;
const ALL_MODIFIERS: u64 = FLAG_SHIFT | FLAG_CONTROL | FLAG_ALTERNATE | FLAG_COMMAND;

const DEV_RCTL: u64 = 0x2000;
const DEV_LCMD: u64 = 0x0008;
const DEV_RCMD: u64 = 0x0010;
const DEV_LOPT: u64 = 0x0020;
const DEV_ROPT: u64 = 0x0040;
const DEV_RSHIFT: u64 = 0x0004;

const HOLD_THRESHOLD_MS: u64 = 280;

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    static kCFRunLoopCommonModes: CF;
    fn CFMachPortCreateRunLoopSource(allocator: CF, port: CF, order: isize) -> CF;
    fn CFRunLoopGetCurrent() -> CF;
    fn CFRunLoopAddSource(rl: CF, source: CF, mode: CF);
    fn CFRunLoopRun();
    fn CFRelease(value: CF);
}

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn AXIsProcessTrusted() -> u8;
    fn CGEventTapCreate(
        tap: u32,
        place: u32,
        options: u32,
        events_of_interest: u64,
        callback: extern "C" fn(CF, u32, CF, *mut c_void) -> CF,
        user_info: *mut c_void,
    ) -> CF;
    fn CGEventTapEnable(tap: CF, enable: bool);
    fn CGEventGetFlags(event: CF) -> u64;
    fn CGEventGetIntegerValueField(event: CF, field: u32) -> i64;
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum SingleModifier {
    RightOption,
    LeftOption,
    RightCommand,
    LeftCommand,
    RightControl,
    RightShift,
}

impl SingleModifier {
    pub(crate) fn canonical(self) -> &'static str {
        match self {
            Self::RightOption => "RightOption",
            Self::LeftOption => "LeftOption",
            Self::RightCommand => "RightCommand",
            Self::LeftCommand => "LeftCommand",
            Self::RightControl => "RightControl",
            Self::RightShift => "RightShift",
        }
    }

    pub(crate) fn from_keycode(keycode: u16) -> Option<Self> {
        match keycode {
            61 => Some(Self::RightOption),
            58 => Some(Self::LeftOption),
            54 => Some(Self::RightCommand),
            55 => Some(Self::LeftCommand),
            62 => Some(Self::RightControl),
            60 => Some(Self::RightShift),
            _ => None,
        }
    }

    pub(crate) fn keycode(self) -> u16 {
        match self {
            Self::RightOption => 61,
            Self::LeftOption => 58,
            Self::RightCommand => 54,
            Self::LeftCommand => 55,
            Self::RightControl => 62,
            Self::RightShift => 60,
        }
    }

    pub(crate) fn flag_mask(self) -> u64 {
        match self {
            Self::RightOption | Self::LeftOption => FLAG_ALTERNATE,
            Self::RightCommand | Self::LeftCommand => FLAG_COMMAND,
            Self::RightControl => FLAG_CONTROL,
            Self::RightShift => FLAG_SHIFT,
        }
    }

    pub(crate) fn device_mask(self) -> u64 {
        match self {
            Self::RightOption => DEV_ROPT,
            Self::LeftOption => DEV_LOPT,
            Self::RightCommand => DEV_RCMD,
            Self::LeftCommand => DEV_LCMD,
            Self::RightControl => DEV_RCTL,
            Self::RightShift => DEV_RSHIFT,
        }
    }
}

pub(crate) fn parse_single_modifier(value: &str) -> Option<SingleModifier> {
    let normalized: String = value
        .trim()
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .map(|ch| ch.to_ascii_lowercase())
        .collect();
    match normalized.as_str() {
        "rightoption" | "rightopt" | "rightalt" | "roption" | "ropt" | "ralt" => {
            Some(SingleModifier::RightOption)
        }
        "leftoption" | "leftopt" | "leftalt" | "loption" | "lopt" | "lalt" => {
            Some(SingleModifier::LeftOption)
        }
        "rightcommand" | "rightcmd" | "rightsuper" | "rcommand" | "rcmd" => {
            Some(SingleModifier::RightCommand)
        }
        "leftcommand" | "leftcmd" | "leftsuper" | "lcommand" | "lcmd" => {
            Some(SingleModifier::LeftCommand)
        }
        "rightcontrol" | "rightctrl" | "rcontrol" | "rctrl" => Some(SingleModifier::RightControl),
        "rightshift" | "rshift" => Some(SingleModifier::RightShift),
        _ => None,
    }
}

pub(crate) fn is_single_modifier(value: &str) -> bool {
    parse_single_modifier(value).is_some()
}

pub(crate) fn canonical_name(value: &str) -> Option<&'static str> {
    parse_single_modifier(value).map(SingleModifier::canonical)
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum PressDecision {
    None,
    ArmHold { kind: String, generation: u64 },
    Trigger { kind: String },
}

#[derive(Debug)]
struct ActivePress {
    modifier: SingleModifier,
    kind: String,
    generation: u64,
    hold_triggered: Arc<AtomicBool>,
    cancelled_by_chord: bool,
}

#[derive(Default)]
struct HotkeyMachine {
    bindings: HashMap<SingleModifier, String>,
    active: Option<ActivePress>,
    generation: u64,
    tap_port: usize,
}

impl HotkeyMachine {
    fn set_binding(&mut self, kind: &str, modifier: Option<SingleModifier>) {
        self.bindings.retain(|_, existing| existing != kind);
        if let Some(m) = modifier {
            self.bindings.insert(m, kind.to_string());
        }
        self.active = None;
        self.generation = self.generation.wrapping_add(1);
    }

    fn on_key_down(&mut self) {
        if let Some(active) = self.active.as_mut() {
            active.cancelled_by_chord = true;
            self.generation = self.generation.wrapping_add(1);
        }
    }

    fn on_flags_changed(
        &mut self,
        keycode: u16,
        flags: u64,
        capturing_shortcut: bool,
        can_hold_start: bool,
    ) -> PressDecision {
        let mods = flags & ALL_MODIFIERS;
        if let Some(mut active) = self.active.take() {
            if keycode != active.modifier.keycode() {
                active.cancelled_by_chord = true;
                self.generation = self.generation.wrapping_add(1);
                if mods != 0 {
                    self.active = Some(active);
                }
                return PressDecision::None;
            }
            let flag_up = (flags & active.modifier.flag_mask()) == 0;
            let device_bits = flags & 0xFFFF;
            let device_up = device_bits != 0 && (device_bits & active.modifier.device_mask()) == 0;
            if flag_up || device_up {
                let cancelled = active.cancelled_by_chord;
                let hold_fired = active.hold_triggered.load(Ordering::SeqCst);
                self.generation = self.generation.wrapping_add(1);
                if capturing_shortcut || cancelled {
                    return PressDecision::None;
                }
                // Both quick tap (hold didn't fire) and releasing after hold trigger dispatch once:
                // tap toggles state; hold-release stops the recording started by hold.
                let _ = hold_fired;
                return PressDecision::Trigger { kind: active.kind };
            }
            if mods != active.modifier.flag_mask() {
                active.cancelled_by_chord = true;
                self.generation = self.generation.wrapping_add(1);
            }
            self.active = Some(active);
            return PressDecision::None;
        }

        if capturing_shortcut {
            return PressDecision::None;
        }
        let Some(modifier) = SingleModifier::from_keycode(keycode) else {
            return PressDecision::None;
        };
        let Some(kind) = self.bindings.get(&modifier).cloned() else {
            return PressDecision::None;
        };
        let flag_down = (mods & modifier.flag_mask()) != 0 && mods == modifier.flag_mask();
        let device_bits = flags & 0xFFFF;
        let device_ok = device_bits == 0 || (device_bits & modifier.device_mask()) != 0;
        if !flag_down || !device_ok {
            return PressDecision::None;
        }
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        let hold_triggered = Arc::new(AtomicBool::new(false));
        self.active = Some(ActivePress {
            modifier,
            kind: kind.clone(),
            generation,
            hold_triggered,
            cancelled_by_chord: false,
        });
        if can_hold_start && matches!(kind.as_str(), "dictation" | "ask" | "action") {
            PressDecision::ArmHold { kind, generation }
        } else {
            PressDecision::None
        }
    }

    fn try_fire_hold(&mut self, generation: u64) -> Option<String> {
        let active = self.active.as_ref()?;
        if active.generation != generation || active.cancelled_by_chord {
            return None;
        }
        if active.hold_triggered.swap(true, Ordering::SeqCst) {
            return None;
        }
        Some(active.kind.clone())
    }
}

struct TapContext {
    app: AppHandle,
    machine: Mutex<HotkeyMachine>,
    thread_started: AtomicBool,
    generation_counter: AtomicU64,
}

static CONTEXT: OnceLock<Arc<TapContext>> = OnceLock::new();

fn context(app: &AppHandle) -> &Arc<TapContext> {
    CONTEXT.get_or_init(|| {
        Arc::new(TapContext {
            app: app.clone(),
            machine: Mutex::new(HotkeyMachine::default()),
            thread_started: AtomicBool::new(false),
            generation_counter: AtomicU64::new(0),
        })
    })
}

pub(crate) fn set_binding(app: &AppHandle, kind: &str, value: Option<&str>) -> Result<(), String> {
    let modifier = match value {
        Some(raw) if !raw.trim().is_empty() => Some(
            parse_single_modifier(raw)
                .ok_or_else(|| format!("不支持的单键修饰符：{raw}"))?,
        ),
        _ => None,
    };
    let ctx = context(app);
    if let Ok(mut machine) = ctx.machine.lock() {
        machine.set_binding(kind, modifier);
    }
    ensure_started(app);
    Ok(())
}

pub(crate) fn ensure_started(app: &AppHandle) {
    let ctx = context(app);
    if ctx.thread_started.swap(true, Ordering::SeqCst) {
        return;
    }
    let ctx_thread = Arc::clone(ctx);
    let _ = thread::Builder::new()
        .name("withtype-macos-hotkey".into())
        .spawn(move || run_tap_loop(ctx_thread));
}

extern "C" fn event_tap_callback(
    _proxy: CF,
    event_type: u32,
    event: CF,
    user_info: *mut c_void,
) -> CF {
    let ctx = unsafe { &*(user_info as *const TapContext) };
    if event_type == K_CG_EVENT_TAP_DISABLED_BY_TIMEOUT
        || event_type == K_CG_EVENT_TAP_DISABLED_BY_USER_INPUT
    {
        if let Ok(machine) = ctx.machine.lock() {
            if machine.tap_port != 0 {
                unsafe { CGEventTapEnable(machine.tap_port as CF, true) };
            }
        }
        return event;
    }
    if event.is_null() {
        return event;
    }

    if event_type == K_CG_EVENT_KEY_DOWN {
        if let Ok(mut machine) = ctx.machine.lock() {
            machine.on_key_down();
        }
        return event;
    }

    if event_type != K_CG_EVENT_FLAGS_CHANGED {
        return event;
    }

    let keycode = unsafe { CGEventGetIntegerValueField(event, K_CG_KEYBOARD_EVENT_KEYCODE) } as u16;
    let flags = unsafe { CGEventGetFlags(event) };
    let capturing_shortcut = ctx
        .app
        .state::<crate::ShortcutCaptureState>()
        .0
        .load(Ordering::SeqCst);
    let recording_active = ctx
        .app
        .state::<crate::InteractionActiveState>()
        .capturing
        .load(Ordering::SeqCst);

    if capturing_shortcut {
        if let Some(modifier) = SingleModifier::from_keycode(keycode) {
            let mods = flags & ALL_MODIFIERS;
            if mods == modifier.flag_mask() {
                if let Ok(machine) = ctx.machine.lock() {
                    if let Some(kind) = machine.bindings.get(&modifier) {
                        let _ = ctx.app.emit("shortcut-capture-pressed", kind.clone());
                    }
                }
            }
        }
    }

    let decision = match ctx.machine.lock() {
        Ok(mut machine) => {
            machine.on_flags_changed(keycode, flags, capturing_shortcut, !recording_active)
        }
        Err(_) => PressDecision::None,
    };

    match decision {
        PressDecision::None => {}
        PressDecision::Trigger { kind } => {
            crate::dispatch_shortcut_kind(&ctx.app, &kind);
        }
        PressDecision::ArmHold { kind: _, generation } => {
            let _ = ctx.generation_counter.fetch_add(1, Ordering::Relaxed);
            let ctx_timer = Arc::clone(&CONTEXT.get().unwrap());
            let _ = thread::Builder::new()
                .name("withtype-hold-hotkey".into())
                .spawn(move || {
                    thread::sleep(Duration::from_millis(HOLD_THRESHOLD_MS));
                    if ctx_timer
                        .app
                        .state::<crate::InteractionActiveState>()
                        .capturing
                        .load(Ordering::SeqCst)
                    {
                        return;
                    }
                    let fired = ctx_timer
                        .machine
                        .lock()
                        .ok()
                        .and_then(|mut m| m.try_fire_hold(generation));
                    if let Some(kind) = fired {
                        crate::dispatch_shortcut_kind(&ctx_timer.app, &kind);
                    }
                });
        }
    }

    event
}

fn run_tap_loop(ctx: Arc<TapContext>) {
    let raw_ptr = Arc::as_ptr(&ctx) as *mut c_void;
    let mask = (1u64 << K_CG_EVENT_KEY_DOWN) | (1u64 << K_CG_EVENT_FLAGS_CHANGED);
    loop {
        if unsafe { AXIsProcessTrusted() } == 0 {
            thread::sleep(Duration::from_secs(2));
            continue;
        }
        let tap = unsafe {
            CGEventTapCreate(
                K_CG_HID_EVENT_TAP,
                K_CG_HEAD_INSERT_EVENT_TAP,
                K_CG_EVENT_TAP_OPTION_LISTEN_ONLY,
                mask,
                event_tap_callback,
                raw_ptr,
            )
        };
        if tap.is_null() {
            thread::sleep(Duration::from_secs(2));
            continue;
        }
        if let Ok(mut machine) = ctx.machine.lock() {
            machine.tap_port = tap as usize;
        }
        let source = unsafe { CFMachPortCreateRunLoopSource(ptr::null(), tap, 0) };
        if source.is_null() {
            unsafe { CFRelease(tap) };
            thread::sleep(Duration::from_secs(2));
            continue;
        }
        unsafe {
            let rl = CFRunLoopGetCurrent();
            CFRunLoopAddSource(rl, source, kCFRunLoopCommonModes);
            CGEventTapEnable(tap, true);
            CFRunLoopRun();
            CFRelease(source);
            CFRelease(tap);
        }
        thread::sleep(Duration::from_secs(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_canonical_and_alias_single_modifiers() {
        assert_eq!(
            parse_single_modifier("RightOption"),
            Some(SingleModifier::RightOption)
        );
        assert_eq!(
            parse_single_modifier(" right alt "),
            Some(SingleModifier::RightOption)
        );
        assert_eq!(
            parse_single_modifier("RightCommand"),
            Some(SingleModifier::RightCommand)
        );
        assert_eq!(
            parse_single_modifier("right_cmd"),
            Some(SingleModifier::RightCommand)
        );
        assert_eq!(parse_single_modifier("Ctrl+Alt+Space"), None);
        assert_eq!(canonical_name("right_opt"), Some("RightOption"));
    }

    #[test]
    fn quick_tap_triggers_toggle_once_on_release() {
        let mut m = HotkeyMachine::default();
        m.set_binding("dictation", Some(SingleModifier::RightOption));
        let arm = m.on_flags_changed(61, FLAG_ALTERNATE | DEV_ROPT, false, true);
        let generation = match arm {
            PressDecision::ArmHold { kind, generation } => {
                assert_eq!(kind, "dictation");
                generation
            }
            other => panic!("expected ArmHold, got {other:?}"),
        };
        let release = m.on_flags_changed(61, 0, false, true);
        assert_eq!(
            release,
            PressDecision::Trigger {
                kind: "dictation".into()
            }
        );
        assert_eq!(m.try_fire_hold(generation), None);
    }

    #[test]
    fn hold_fires_start_and_release_fires_stop() {
        let mut m = HotkeyMachine::default();
        m.set_binding("dictation", Some(SingleModifier::RightOption));
        let arm = m.on_flags_changed(61, FLAG_ALTERNATE | DEV_ROPT, false, true);
        let generation = match arm {
            PressDecision::ArmHold { generation, .. } => generation,
            other => panic!("expected ArmHold, got {other:?}"),
        };
        assert_eq!(m.try_fire_hold(generation).as_deref(), Some("dictation"));
        assert_eq!(m.try_fire_hold(generation), None);
        let release = m.on_flags_changed(61, 0, false, false);
        assert_eq!(
            release,
            PressDecision::Trigger {
                kind: "dictation".into()
            }
        );
    }

    #[test]
    fn keydown_chord_cancels_single_modifier_trigger() {
        let mut m = HotkeyMachine::default();
        m.set_binding("dictation", Some(SingleModifier::RightOption));
        let arm = m.on_flags_changed(61, FLAG_ALTERNATE | DEV_ROPT, false, true);
        let generation = match arm {
            PressDecision::ArmHold { generation, .. } => generation,
            other => panic!("expected ArmHold, got {other:?}"),
        };
        m.on_key_down();
        assert_eq!(m.try_fire_hold(generation), None);
        assert_eq!(m.on_flags_changed(61, 0, false, true), PressDecision::None);
    }

    #[test]
    fn second_modifier_cancels_single_modifier_trigger() {
        let mut m = HotkeyMachine::default();
        m.set_binding("ask", Some(SingleModifier::RightCommand));
        let _ = m.on_flags_changed(54, FLAG_COMMAND | DEV_RCMD, false, true);
        // Pressing Shift alongside Right Command cancels single-modifier trigger.
        assert_eq!(
            m.on_flags_changed(60, FLAG_COMMAND | FLAG_SHIFT | DEV_RCMD | DEV_RSHIFT, false, true),
            PressDecision::None
        );
        assert_eq!(
            m.on_flags_changed(60, FLAG_COMMAND | DEV_RCMD, false, true),
            PressDecision::None
        );
        assert_eq!(m.on_flags_changed(54, 0, false, true), PressDecision::None);
    }
}
