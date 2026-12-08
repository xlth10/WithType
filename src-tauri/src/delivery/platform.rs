use super::policy::{self, Editability, TextWitness};
use super::*;
use crate::{card_position::Rect, uia::FocusedField};
use std::{
    sync::mpsc::{self, Sender, SyncSender},
    thread,
    time::{Duration, Instant},
};
use windows::Win32::UI::Accessibility::IUIAutomationTextRange;
use windows_sys::Win32::{
    Foundation::POINT,
    Graphics::Gdi::ClientToScreen,
    System::DataExchange::GetClipboardSequenceNumber,
    UI::{
        HiDpi::{SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2},
        Input::KeyboardAndMouse::{
            GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
            KEYEVENTF_KEYUP, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
        },
        WindowsAndMessaging::{
            GetClassNameW, GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId, IsWindow, GUITHREADINFO,
        },
    },
};

#[cfg(test)]
#[path = "desktop_tests.rs"]
mod desktop_tests;

#[derive(Clone, Copy, PartialEq)]
struct Focus {
    window: isize,
    child: isize,
    pid: u32,
}
fn focus() -> Option<Focus> {
    unsafe {
        let window = GetForegroundWindow();
        if window.is_null() {
            return None;
        }
        let mut pid = 0;
        let tid = GetWindowThreadProcessId(window, &mut pid);
        if tid == 0 || pid == 0 {
            return None;
        }
        let mut info: GUITHREADINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
        let has_info = GetGUIThreadInfo(tid, &mut info) != 0;
        Some(Focus {
            window: window as isize,
            child: if has_info { info.hwndFocus as isize } else { 0 },
            pid,
        })
    }
}
impl Focus {
    fn matches(self, now: Self) -> bool {
        self.window == now.window
            && self.pid == now.pid
            && (self.child == now.child || self.child == 0 || now.child == 0)
    }
    fn hwnd(self) -> isize {
        if self.child != 0 {
            self.child
        } else {
            self.window
        }
    }
}
fn same_focus(initial: Option<Focus>) -> bool {
    initial.zip(focus()).is_some_and(|(a, b)| a.matches(b))
}

const CAPTURE_BUDGET: Duration = Duration::from_millis(1200);
const TARGET_WAIT: Duration = Duration::from_millis(1800);
const RESUME_WAIT: Duration = Duration::from_secs(120);

fn terminal_keys(focus: Focus) -> Option<policy::PasteKeys> {
    let mut class = [0u16; 256];
    let len = unsafe { GetClassNameW(focus.window as _, class.as_mut_ptr(), class.len() as i32) };
    policy::terminal_paste(&String::from_utf16_lossy(&class[..len.max(0) as usize]))
}

fn system_caret() -> Option<Rect> {
    unsafe {
        struct DpiGuard(*mut core::ffi::c_void);
        impl Drop for DpiGuard {
            fn drop(&mut self) {
                unsafe {
                    if !self.0.is_null() {
                        SetThreadDpiAwarenessContext(self.0);
                    }
                }
            }
        }
        let _dpi = DpiGuard(SetThreadDpiAwarenessContext(
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        ));
        if focus()?.pid == std::process::id() {
            return None;
        }
        let mut info: GUITHREADINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
        if GetGUIThreadInfo(0, &mut info) == 0 || info.hwndCaret.is_null() {
            return None;
        }
        let r = info.rcCaret;
        if r.bottom <= r.top || r.right < r.left {
            return None;
        }
        let mut point = POINT {
            x: r.left,
            y: r.top,
        };
        if ClientToScreen(info.hwndCaret, &mut point) == 0 {
            return None;
        }
        Some(Rect {
            x: point.x,
            y: point.y,
            width: (r.right - r.left).max(1),
            height: r.bottom - r.top,
        })
    }
}

struct Target {
    focus: Option<Focus>,
    before: Option<String>,
    // Release saved ranges before FocusedField drops its COM apartment.
    selection: Option<IUIAutomationTextRange>,
    field: Option<FocusedField>,
    witness: Option<TextWitness>,
    clipboard_seq: u32,
    capture: CaptureInfo,
    created: Instant,
    terminal: Option<policy::PasteKeys>,
}
impl Target {
    fn capture(
        clipboard_seq: u32,
        start: Option<Focus>,
        created: Instant,
        expires: Instant,
        include_selection: bool,
        allow_terminal: bool,
    ) -> Self {
        let started = Instant::now();
        let mut reason = Reason::Ready;
        let mut identity = start.map(|focus| TargetIdentity {
            window: focus.window,
            child: focus.child,
            process_id: focus.pid,
            focus_source: None,
            text_source: None,
            hresult: None,
        });
        // Console output is exposed as a read-only document, even while its
        // command line accepts input. Only known native terminal hosts qualify.
        let terminal = start.filter(|s| s.pid != std::process::id() && same_focus(start))
            .and_then(terminal_keys).filter(|_| allow_terminal && !include_selection);
        if terminal.is_some() {
            if let Some(identity) = &mut identity {
                identity.focus_source = Some("native_terminal");
                identity.text_source = Some("terminal_paste");
            }
            let mut capture = CaptureInfo::new(Reason::Compatibility, started.elapsed().as_millis() as u64);
            capture.target = identity;
            return Self { focus: start, before: None, selection: None, field: None,
                witness: None, clipboard_seq, capture, created, terminal };
        }
        let mut field = if Instant::now() >= expires {
            reason = Reason::CaptureTimeout;
            None
        } else if let Some(initial) = start {
            if initial.pid == std::process::id() {
                reason = Reason::OwnProcess;
                None
            } else if !same_focus(start) {
                reason = Reason::FocusChanged;
                None
            } else {
                match FocusedField::capture_from(Some(initial.hwnd()), Some(initial.pid), expires) {
                    Ok(field) => {
                        if let Some(identity) = &mut identity {
                            identity.focus_source = Some(field.focus_source);
                            identity.text_source = Some(field.text_source);
                        }
                        Some(field)
                    }
                    Err(error) => {
                        reason = error.reason;
                        if let Some(identity) = &mut identity {
                            identity.hresult = error.hresult;
                        }
                        None
                    }
                }
            }
        } else {
            reason = Reason::NoFocus;
            None
        };
        if include_selection {
            let mut context = field.as_ref()
                .map(|f| f.read_selection(expires))
                .unwrap_or_else(|| SelectionContext::from_reason(reason));
            if Instant::now() >= expires {
                reason = Reason::CaptureTimeout;
                context = SelectionContext::from_reason(reason);
            } else if start.is_some() && !same_focus(start) {
                reason = Reason::FocusChanged;
                context = SelectionContext::from_reason(reason);
            }
            let mut capture = CaptureInfo::new(reason, started.elapsed().as_millis() as u64);
            capture.queue_ms = started.saturating_duration_since(created).as_millis() as u64;
            capture.target = identity;
            capture.selection = Some(context);
            // Asking has no pending paste. Release COM objects immediately;
            // only the one-use reference snapshot waits for renderer adoption.
            return Self {
                focus: start,
                before: None,
                selection: None,
                field: None,
                witness: None,
                clipboard_seq,
                capture,
                created,
                terminal: None,
            };
        }
        let mut selection = field
            .as_ref()
            .filter(|_| Instant::now() < expires)
            .and_then(|f| f.selection_range());
        let witness = field
            .as_ref()
            .filter(|_| Instant::now() < expires)
            .and_then(|f| f.witness(256));
        let before = if witness.is_none() {
            field
                .as_ref()
                .filter(|_| Instant::now() < expires)
                .and_then(|f| f.read())
        } else {
            None
        };
        if let Some(f) = field.as_ref().filter(|_| Instant::now() < expires) {
            reason = match f.editability() {
                Editability::Writable => Reason::Ready,
                Editability::ReadOnly => Reason::ReadOnly,
                Editability::Unknown
                    if selection.is_some()
                        && (witness.is_some() || before.is_some())
                        && f.compatible_edit() =>
                {
                    Reason::Compatibility
                }
                Editability::Unknown => Reason::ProviderUnsupported,
            };
        }
        if Instant::now() >= expires {
            reason = Reason::CaptureTimeout;
            selection = None;
            field = None;
        } else if start.is_some() && !same_focus(start) {
            reason = Reason::FocusChanged;
            selection = None;
            field = None;
        }
        let mut capture = CaptureInfo::new(reason, started.elapsed().as_millis() as u64);
        capture.queue_ms = started.saturating_duration_since(created).as_millis() as u64;
        capture.target = identity;
        Self {
            focus: start,
            field,
            before,
            selection,
            witness,
            clipboard_seq,
            capture,
            created,
            terminal: None,
        }
    }
    fn missing() -> Self {
        Self {
            focus: None,
            field: None,
            before: None,
            selection: None,
            witness: None,
            clipboard_seq: unsafe { GetClipboardSequenceNumber() },
            capture: CaptureInfo::new(Reason::CaptureMissing, 0),
            created: Instant::now(),
            terminal: None,
        }
    }
    fn validate(&mut self) -> Result<(), Reason> {
        if let Some(keys) = self.terminal {
            return if same_focus(self.focus) && self.focus.and_then(terminal_keys) == Some(keys) {
                Ok(())
            } else { Err(Reason::FocusChanged) };
        }
        if self.field.is_none() {
            return Err(self.capture.reason);
        }
        if !same_focus(self.focus) {
            crate::debug_log("input validation rejected: stage=native_focus");
            return Err(Reason::FocusChanged);
        }
        let field = self.field.as_mut().ok_or(Reason::ProviderUnsupported)?;
        if !field.is_focused() && !field.rebind_native_edit() {
            crate::debug_log("input validation rejected: stage=uia_focus");
            return Err(Reason::FocusChanged);
        }
        field.guarded()?;
        if !field.enabled() {
            return Err(Reason::TargetDisabled);
        }
        let editable = field.editability();
        if !policy::may_paste(
            editable,
            editable == Editability::Unknown
                && self.selection.is_some()
                && (self.witness.is_some() || self.before.is_some())
                && field.compatible_edit(),
        ) {
            return Err(if editable == Editability::ReadOnly {
                Reason::ReadOnly
            } else {
                Reason::ProviderUnsupported
            });
        }
        if self
            .selection
            .as_ref()
            .is_some_and(|range| !field.selection_matches(range))
        {
            crate::debug_log("input validation rejected: stage=selection");
            return Err(Reason::SelectionChanged);
        }
        if let Some(witness) = &self.witness {
            let now = field.witness(256);
            if now.as_ref() != Some(witness) {
                crate::debug_log(&format!(
                    "input validation rejected: stage=witness readable={} before_changed={} selected_changed={} after_changed={}",
                    now.is_some(),
                    now.as_ref().is_some_and(|v| v.before != witness.before),
                    now.as_ref().is_some_and(|v| v.selected != witness.selected),
                    now.as_ref().is_some_and(|v| v.after != witness.after),
                ));
                return Err(Reason::ContentChanged);
            }
        } else if self
            .before
            .as_ref()
            .is_some_and(|text| field.read().as_ref() != Some(text))
        {
            crate::debug_log("input validation rejected: stage=field_content");
            return Err(Reason::ContentChanged);
        }
        if !same_focus(self.focus) {
            return Err(Reason::FocusChanged);
        }
        Ok(())
    }
    fn can_wait(&self) -> bool {
        self.field.is_some() && (self.witness.is_some() || self.before.is_some())
            && matches!(self.capture.reason, Reason::Ready | Reason::Compatibility)
    }
    fn confirms(&self, text: &str) -> bool {
        if !same_focus(self.focus) {
            return false;
        }
        let Some(field) = self
            .field
            .as_ref()
            .filter(|f| f.is_focused() && f.guarded().is_ok())
        else {
            return false;
        };
        if let Some(before) = &self.witness {
            let radius = text.encode_utf16().count().saturating_add(256);
            return field
                .witness(radius)
                .is_some_and(|now| before.confirms(&now, text));
        }
        self.before
            .as_ref()
            .zip(field.read().as_ref())
            .is_some_and(|(before, after)| {
                crate::correction_monitor::insertion_confirmed(before, after, text)
                    || crate::correction_monitor::insertion_confirmed(
                        &policy::comparable_lines(before),
                        &policy::comparable_lines(after),
                        &policy::comparable_lines(text),
                    )
            })
    }
}

struct Pending {
    text: String,
    id: String,
    target: Option<Target>,
    flag: Arc<AtomicBool>,
    app: tauri::AppHandle,
    learn: bool,
    expires: Instant,
    clipboard_before: Option<ClipboardSnapshot>,
}
impl Pending {
    fn publish(&self, result: Delivery) {
        use tauri::Emitter;
        let _ = self.app.emit_to("main", "input-delivery-result",
            serde_json::json!({ "sessionId": self.id, "delivery": result }));
    }
    fn finish(&self, reason: Reason) {
        let still_copied = self.target.as_ref().is_some_and(|t| unsafe { GetClipboardSequenceNumber() } == t.clipboard_seq);
        let mut result = if still_copied { copied_for(reason) } else { retained_for(reason) };
        if reason == Reason::ClipboardChanged {
            result.message = "剪贴板已更新，已取消自动填入；正文保留在历史记录中".into();
        }
        if reason == Reason::DeliveryTimeout && still_copied {
            result.message = "等待输入已超时，正文已复制，可以粘贴".into();
        }
        record(&self.id, "resume", reason, 0, 0);
        self.publish(result);
    }
}
fn cancel_pending(pending: &mut Option<Pending>) {
    if let Some(old) = pending.take() { old.finish(Reason::Cancelled); }
}
fn poll_pending(slot: &mut Option<Pending>) {
    let Some(pending) = slot.as_mut() else { return; };
    let cancelled = pending.flag.load(Ordering::SeqCst);
    let expired = Instant::now() >= pending.expires;
    let clipboard = pending.target.as_ref().is_some_and(|t| unsafe { GetClipboardSequenceNumber() } == t.clipboard_seq);
    let validation = if cancelled || expired || !clipboard { Ok(()) }
        else if pending.target.as_ref().and_then(|t| t.focus).is_none_or(|f| unsafe { IsWindow(f.window as _) } == 0) {
            Err(Reason::CaptureMissing)
        } else if !same_focus(pending.target.as_ref().and_then(|t| t.focus)) {
            Err(Reason::FocusChanged)
        } else { pending.target.as_mut().ok_or(Reason::CaptureMissing).and_then(Target::validate) };
    match policy::pending_action(cancelled, expired, clipboard, validation, modifiers_pressed()) {
        policy::PendingAction::Wait => {},
        policy::PendingAction::Finish(reason) => { slot.take().unwrap().finish(reason); },
        policy::PendingAction::Deliver => {
            // Remove before the side effect; an unverified send is never retried.
            let mut pending = slot.take().unwrap();
            let copied = AtomicBool::new(true);
            match perform(pending.text.clone(), &pending.id, &mut pending.target, true,
                &pending.flag, &copied, pending.app.clone(), pending.learn, &mut pending.clipboard_before) {
                Ok(result) if result.status == "pending" => { *slot = Some(pending); },
                Ok(result) => pending.publish(result),
                Err(_) => pending.finish(Reason::Cancelled),
            }
        }
    }
}

enum Request {
    Capture {
        id: String,
        flag: Arc<AtomicBool>,
        expires: Instant,
        clipboard_seq: u32,
        start: Option<Focus>,
        created: Instant,
        include_selection: bool,
        allow_terminal: bool,
        response: Option<Sender<Result<CaptureInfo, String>>>,
    },
    Adopt {
        id: String,
        input_token: String,
        flag: Arc<AtomicBool>,
        include_selection: bool,
        response: Sender<Result<CaptureInfo, String>>,
    },
    Deliver {
        text: String,
        id: String,
        paste: bool,
        flag: Arc<AtomicBool>,
        copied: Arc<AtomicBool>,
        app: tauri::AppHandle,
        learn: bool,
        response: Sender<Result<Delivery, String>>,
    },
    Caret {
        response: Sender<Option<Rect>>,
    },
}

fn take_primed(targets: &mut HashMap<String, Target>, input_token: &str) -> Target {
    targets
        .remove(input_token)
        .filter(|target| target.created.elapsed() <= Duration::from_secs(5))
        .unwrap_or_else(Target::missing)
}

#[cfg(test)]
mod selection_capture_tests {
    use super::super::selection::SelectionStatus;
    use super::*;

    #[test]
    fn primed_reference_is_one_use_and_missing_token_never_recaptures() {
        let mut targets = HashMap::new();
        let mut target = Target::missing();
        target.capture.selection = Some(SelectionContext::selected("exact reference".into()));
        targets.insert("native-token".into(), target);
        let receipt = take_primed(&mut targets, "native-token")
            .capture.for_selection(true);
        assert_eq!(
            receipt.selection.unwrap().text.as_deref(),
            Some("exact reference")
        );
        assert!(targets.is_empty());
        let missing = take_primed(&mut targets, "native-token");
        assert_eq!(missing.capture.reason, Reason::CaptureMissing);
        assert_eq!(
            missing.capture.for_selection(true).selection.unwrap().status,
            SelectionStatus::Unavailable
        );
        assert!(missing.field.is_none());
    }

    #[test]
    fn expired_token_discards_its_reference_and_cannot_be_adopted_again() {
        let mut targets = HashMap::new();
        let mut target = Target::missing();
        target.created = Instant::now() - Duration::from_secs(6);
        target.capture.selection = Some(SelectionContext::selected("expired".into()));
        targets.insert("expired-token".into(), target);
        let target = take_primed(&mut targets, "expired-token");
        assert_eq!(target.capture.reason, Reason::CaptureMissing);
        assert!(target.capture.selection.is_none());
        assert!(targets.is_empty());
    }

    #[test]
    fn ordinary_capture_does_not_expose_a_reference() {
        let mut info = CaptureInfo::new(Reason::Ready, 0);
        info.selection = Some(SelectionContext::selected("ask-only".into()));
        assert!(info.for_selection(false).selection.is_none());
    }
}
fn worker() -> Result<&'static SyncSender<Request>, String> {
    static WORKER: OnceLock<Result<SyncSender<Request>, String>> = OnceLock::new();
    WORKER
        .get_or_init(|| {
            let (tx, rx) = mpsc::sync_channel(8);
            thread::Builder::new()
                .name("input-delivery".into())
                .spawn(move || {
                    // Native caret coordinates and monitor work areas use physical pixels.
                    unsafe {
                        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
                    }
                    let mut targets = HashMap::<String, Target>::new();
                    let mut order = VecDeque::new();
                    let mut pending = None;
                    loop {
                        let wait = if pending.is_some() { Duration::from_millis(150) } else { Duration::from_secs(60) };
                        let request = match rx.recv_timeout(wait) {
                            Ok(request) => request,
                            Err(mpsc::RecvTimeoutError::Timeout) => { poll_pending(&mut pending); continue; },
                            Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        };
                        if !matches!(&request, Request::Caret { .. }) { cancel_pending(&mut pending); }
                        match request {
                            Request::Capture {
                                id,
                                flag,
                                expires,
                                clipboard_seq,
                                start,
                                response,
                                created,
                                include_selection,
                                allow_terminal,
                            } => {
                                let target = Target::capture(
                                    clipboard_seq, start, created, expires, include_selection, allow_terminal,
                                );
                                crate::debug_log(&format!(
                                    "input capture: native_focus={} uia={} readable={} selection={} reason={:?}",
                                    target.focus.is_some(), target.field.is_some(),
                                    target.before.is_some() || target.witness.is_some(),
                                    target.selection.is_some(), target.capture.reason,
                                ));
                                if let Some(reference) = &target.capture.selection {
                                    crate::debug_log(&format!(
                                        "reference capture: status={:?} utf16_units={}",
                                        reference.status,
                                        reference.text.as_ref().map_or(0, |text| text.encode_utf16().count()),
                                    ));
                                }
                                if !flag.load(Ordering::SeqCst) {
                                    let receipt = target.capture.clone();
                                    record_target(
                                        &id,
                                        "capture",
                                        receipt.reason,
                                        receipt.elapsed_ms + receipt.queue_ms,
                                        Some(0),
                                        receipt.target.clone(),
                                    );
                                    if !include_selection || response.is_none() {
                                        targets.insert(id.clone(), target);
                                        order.push_back(id);
                                    }
                                    while order.len() > 64 {
                                        if let Some(old) = order.pop_front() {
                                            targets.remove(&old);
                                        }
                                    }
                                    if let Some(response) = response {
                                        let _ = response.send(Ok(receipt));
                                    }
                                } else if let Some(response) = response {
                                    let _ = response.send(Err("输入已取消".into()));
                                }
                            }
                            Request::Adopt {
                                id,
                                input_token,
                                flag,
                                include_selection,
                                response,
                            } => {
                                let target = take_primed(&mut targets, &input_token);
                                if flag.load(Ordering::SeqCst) {
                                    let _ = response.send(Err("输入已取消".into()));
                                    continue;
                                }
                                let receipt = target.capture.clone()
                                    .for_selection(include_selection);
                                if !include_selection {
                                    targets.insert(id.clone(), target);
                                    order.push_back(id.clone());
                                }
                                while order.len() > 64 {
                                    if let Some(old) = order.pop_front() {
                                        targets.remove(&old);
                                    }
                                }
                                record_target(
                                    &id,
                                    "adopt",
                                    receipt.reason,
                                    receipt.elapsed_ms + receipt.queue_ms,
                                    Some(0),
                                    receipt.target.clone(),
                                );
                                let _ = response.send(Ok(receipt));
                            }
                            Request::Caret { response } => {
                                let caret = FocusedField::capture()
                                    .and_then(|f| f.caret())
                                    .or_else(system_caret);
                                let _ = response.send(caret);
                            }
                            Request::Deliver {
                                text,
                                id,
                                paste,
                                flag,
                                copied,
                                app,
                                learn,
                                response,
                            } => {
                                let mut target = targets.remove(&id);
                                let mut clipboard_before = None;
                                let result = perform(
                                    text.clone(),
                                    &id,
                                    &mut target,
                                    paste,
                                    &flag,
                                    &copied,
                                    app.clone(),
                                    learn,
                                    &mut clipboard_before,
                                );
                                if result.as_ref().is_ok_and(|r| r.status == "pending") {
                                    pending = Some(Pending { text, id, target, flag, app, learn, clipboard_before,
                                        expires: Instant::now() + RESUME_WAIT });
                                }
                                let _ = response.send(result);
                            }
                        }
                        poll_pending(&mut pending);
                    }
                })
                .map_err(|e| e.to_string())?;
            Ok(tx)
        })
        .as_ref()
        .map_err(Clone::clone)
}
pub(super) fn prime(
    id: String,
    flag: Arc<AtomicBool>,
    include_selection: bool,
) -> Option<(f64, f64)> {
    let created = Instant::now();
    let start = focus();
    let monitor = start.and_then(|focus| monitor_point_for_window(focus.window as _));
    let request = Request::Capture {
        id: id.clone(),
        flag,
        expires: created + CAPTURE_BUDGET,
        clipboard_seq: unsafe { GetClipboardSequenceNumber() },
        start,
        created,
        include_selection,
        allow_terminal: false,
        response: None,
    };
    if worker()
        .and_then(|worker| {
            worker
                .try_send(request)
                .map_err(|_| "输入位置检查繁忙".into())
        })
        .is_err()
    {
        record(&id, "prime", Reason::CaptureBusy, 0, 0);
    }
    monitor
}

pub(super) fn capture(
    id: String,
    flag: Arc<AtomicBool>,
    input_token: Option<String>,
    include_selection: bool,
    allow_terminal: bool,
) -> Result<CaptureInfo, String> {
    let (tx, rx) = mpsc::channel();
    let created = Instant::now();
    let diagnostic_id = id.clone();
    let request = if let Some(input_token) = input_token {
        Request::Adopt {
            id,
            input_token,
            flag,
            include_selection,
            response: tx,
        }
    } else {
        Request::Capture {
            id,
            flag,
            expires: created + CAPTURE_BUDGET,
            clipboard_seq: unsafe { GetClipboardSequenceNumber() },
            start: focus(),
            created,
            include_selection,
            allow_terminal,
            response: Some(tx),
        }
    };
    if worker()?.try_send(request).is_err() {
        record(&diagnostic_id, "capture", Reason::CaptureBusy, 0, 0);
        return Ok(CaptureInfo::new(Reason::CaptureBusy, 0).for_selection(include_selection));
    }
    match rx.recv_timeout(TARGET_WAIT) {
        Ok(result) => result,
        Err(_) => {
            record(
                &diagnostic_id,
                "capture",
                Reason::CaptureTimeout,
                TARGET_WAIT.as_millis() as u64,
                0,
            );
            Ok(CaptureInfo::new(Reason::CaptureTimeout, TARGET_WAIT.as_millis() as u64)
                .for_selection(include_selection))
        }
    }
}
pub(super) fn deliver(
    text: String,
    id: String,
    paste: bool,
    flag: Arc<AtomicBool>,
    app: tauri::AppHandle,
    learn: bool,
) -> Result<Delivery, String> {
    let (tx, rx) = mpsc::channel();
    let copied = Arc::new(AtomicBool::new(false));
    let diagnostic_id = id.clone();
    worker()?
        .try_send(Request::Deliver {
            text,
            id,
            paste,
            flag: flag.clone(),
            copied: copied.clone(),
            app,
            learn,
            response: tx,
        })
        .map_err(|_| "输入投递繁忙，结果已保留")?;
    match rx.recv_timeout(Duration::from_secs(4)) {
        Ok(result) => result,
        Err(_) => {
            flag.store(true, Ordering::SeqCst);
            // A blocked provider may be after SendInput; its event count is
            // unavailable here, rather than evidence that nothing was sent.
            record_target(
                &diagnostic_id,
                "delivery",
                Reason::DeliveryTimeout,
                4000,
                None,
                None,
            );
            let mut result = Delivery::retained("输入尚未确认，结果已保留，请手动复制");
            // Preserve an already committed result even if cancellation makes
            // the frontend stale while an accessibility provider is blocked.
            result.copied = copied.load(Ordering::SeqCst);
            result.reason = Reason::DeliveryTimeout;
            Ok(result)
        }
    }
}
pub(crate) fn foreground_monitor_point() -> Option<(f64, f64)> {
    monitor_point_for_window(unsafe { GetForegroundWindow() })
}

fn monitor_point_for_window(hwnd: windows_sys::Win32::Foundation::HWND) -> Option<(f64, f64)> {
    use windows_sys::Win32::{
        Graphics::Gdi::{
            GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
        },
        UI::WindowsAndMessaging::{GetDesktopWindow, GetShellWindow, IsIconic, IsWindowVisible},
    };
    unsafe {
        if hwnd.is_null()
            || hwnd == GetDesktopWindow()
            || hwnd == GetShellWindow()
            || IsWindowVisible(hwnd) == 0
            || IsIconic(hwnd) != 0
        {
            return None;
        }
        let mut class = [0u16; 64];
        let len = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
        if [
            "Progman",
            "WorkerW",
            "Shell_TrayWnd",
            "Shell_SecondaryTrayWnd",
        ]
        .iter()
        .any(|name| {
            class[..len.max(0) as usize]
                .iter()
                .copied()
                .eq(name.encode_utf16())
        }) {
            return None;
        }
        // The native caret is already in per-monitor physical coordinates. Avoid
        // blocking a shortcut on a cross-process UI Automation request.
        if GetForegroundWindow() == hwnd {
            if let Some(caret) = system_caret().filter(|_| GetForegroundWindow() == hwnd) {
                return Some((f64::from(caret.x), f64::from(caret.y)));
            }
        }
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if monitor.is_null() || GetMonitorInfoW(monitor, &mut info) == 0 {
            return None;
        }
        let rect = info.rcMonitor;
        Some((
            (f64::from(rect.left) + f64::from(rect.right)) / 2.0,
            (f64::from(rect.top) + f64::from(rect.bottom)) / 2.0,
        ))
    }
}

pub(super) fn caret() -> Option<Rect> {
    let fallback = system_caret();
    let (tx, rx) = mpsc::channel();
    if worker()
        .ok()
        .is_none_or(|w| w.try_send(Request::Caret { response: tx }).is_err())
    {
        return fallback;
    }
    rx.recv_timeout(Duration::from_millis(250))
        .ok()
        .flatten()
        .or(fallback)
}

fn copied_for(reason: Reason) -> Delivery {
    let mut result = Delivery::copied(if reason == Reason::CopyRequested {
        reason.message().into()
    } else {
        format!("{}，正文已复制，可以粘贴", reason.message())
    });
    result.reason = reason;
    result
}
fn retained_for(reason: Reason) -> Delivery {
    let mut result = Delivery::retained(format!(
        "{}；正文已保留，可从历史记录复制",
        reason.message()
    ));
    result.reason = reason;
    result
}

fn may_resume(reason: Reason, target: &Option<Target>) -> bool {
    reason == Reason::FocusChanged && target.as_ref().is_some_and(Target::can_wait)
}
fn waiting_for_target() -> Delivery {
    Delivery { status: "pending".into(), copied: true, pasted: false,
        message: "切回原输入框后自动填入（2 分钟内）；正文已复制".into(),
        reason: Reason::FocusChanged, diagnostics: None }
}

fn perform(
    text: String,
    id: &str,
    target: &mut Option<Target>,
    paste: bool,
    flag: &AtomicBool,
    copied: &AtomicBool,
    app: tauri::AppHandle,
    learn: bool,
    clipboard_before: &mut Option<ClipboardSnapshot>,
) -> Result<Delivery, String> {
    let started = Instant::now();
    let mut diagnostics = DeliveryDiagnostics {
        capture_ms: target.as_ref().map_or(0, |t| t.capture.elapsed_ms),
        capture_queue_ms: target.as_ref().map_or(0, |t| t.capture.queue_ms),
        target: target.as_ref().and_then(|t| t.capture.target.clone()),
        ..Default::default()
    };
    let result = (|| {
        if flag.load(Ordering::SeqCst) {
            return Err("输入已取消".into());
        }
        if paste
            && target
                .as_ref()
                .is_none_or(|t| t.capture.reason == Reason::CaptureMissing)
        {
            return Ok(retained_for(Reason::CaptureMissing));
        }
        let mut reason = if paste {
            target
                .as_mut()
                .map_or(Err(Reason::CaptureMissing), Target::validate)
                .err()
        } else {
            Some(Reason::CopyRequested)
        };
        let until = Instant::now() + Duration::from_millis(500);
        while paste && reason.is_none() && modifiers_pressed() {
            if flag.load(Ordering::SeqCst) {
                return Err("输入已取消".into());
            }
            if Instant::now() >= until {
                reason = Some(Reason::ModifiersHeld);
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        if flag.load(Ordering::SeqCst) {
            return Err("输入已取消".into());
        }
        use tauri::Manager;
        let owner = app
            .get_webview_window("main")
            .and_then(|w| w.hwnd().ok())
            .map(|h| h.0 as windows_sys::Win32::Foundation::HWND)
            .unwrap_or(std::ptr::null_mut());
        // Check the original sequence while OpenClipboard excludes other writers.
        let sequence =
            match write_clipboard(&text, owner, target.as_ref().map(|t| t.clipboard_seq), flag, paste.then_some(&mut *clipboard_before)) {
                Ok(sequence) => sequence,
                Err(error) => return Ok(retained_for(error)),
            };
        copied.store(true, Ordering::SeqCst);
        if let Some(target) = target.as_mut() { target.clipboard_seq = sequence; }
        if let Some(reason) = reason {
            if may_resume(reason, target) {
                return Ok(waiting_for_target());
            }
            return Ok(copied_for(reason));
        }
        if flag.load(Ordering::SeqCst) {
            return Ok(copied_for(Reason::Cancelled));
        }
        crate::correction_monitor::stop_learning_monitor();
        let monitor = if learn && crate::correction_monitor::is_enabled() {
            crate::correction_monitor::prepare(app, text.clone(), id.to_owned())
        } else {
            None
        };
        // Learning setup may wait on another provider. This is the final complete
        // target check, followed by cheap OS checks immediately before injection.
        let check = target
            .as_mut()
            .map_or(Err(Reason::CaptureMissing), Target::validate);
        let same_clipboard = unsafe { GetClipboardSequenceNumber() } == sequence;
        let reason = if !same_clipboard {
            Some(Reason::ClipboardChanged)
        } else if flag.load(Ordering::SeqCst) {
            Some(Reason::Cancelled)
        } else if !same_focus(target.as_ref().and_then(|t| t.focus)) {
            Some(Reason::FocusChanged)
        } else if modifiers_pressed() {
            Some(Reason::ModifiersHeld)
        } else {
            check.err()
        };
        if reason.is_none() {
            diagnostics.sent_events = send_paste(target.as_ref().and_then(|t| t.terminal).unwrap_or(policy::PasteKeys::CtrlV));
        }
        let sent = diagnostics.sent_events == if target.as_ref().and_then(|t| t.terminal) == Some(policy::PasteKeys::CtrlShiftV) { 6 } else { 4 };
        if let Some(monitor) = monitor {
            let _ = monitor.send(sent);
        }
        if let Some(reason) = reason {
            if reason == Reason::ClipboardChanged {
                let mut result = retained_for(reason);
                result.copied = true;
                return Ok(result);
            }
            if may_resume(reason, target) {
                return Ok(waiting_for_target());
            }
            return Ok(copied_for(reason));
        }
        if !sent {
            return Ok(copied_for(Reason::SendFailed));
        }
        let restoring = clipboard_before.take().is_some_and(|snapshot| {
            let owner = owner as isize;
            thread::Builder::new()
                .name("withtype-clipboard-restore".into())
                .spawn(move || {
                    thread::sleep(Duration::from_millis(160));
                    let _ = restore_clipboard(snapshot, owner as _, sequence);
                })
                .is_ok()
        });
        let verify = Instant::now();
        let mut verified = false;
        // Retry observation only. Never repeat Ctrl+V after an unconfirmed send.
        for wait in [60, 100, 180, 260] {
            if flag.load(Ordering::SeqCst) || verify.elapsed() >= Duration::from_millis(900) {
                break;
            }
            thread::sleep(Duration::from_millis(wait));
            if flag.load(Ordering::SeqCst) || verify.elapsed() >= Duration::from_millis(900) {
                break;
            }
            if target.as_ref().is_some_and(|t| t.confirms(&text)) {
                verified = true;
                break;
            }
            if !same_focus(target.as_ref().and_then(|t| t.focus)) {
                break;
            }
        }
        diagnostics.verify_ms = verify.elapsed().as_millis() as u64;
        let clipboard_unchanged = unsafe { GetClipboardSequenceNumber() } == sequence;
        Ok(Delivery {
            status: if verified { "inserted" } else { "sent" }.into(),
            copied: true,
            pasted: verified,
            reason: if verified {
                Reason::Inserted
            } else {
                Reason::SentUnverified
            },
            diagnostics: None,
            message: match (verified, clipboard_unchanged, restoring) {
                (true, _, true) => "已输入，正文可从历史记录复制",
                (false, _, true) => "已发送粘贴，未确认输入；正文可从历史记录复制",
                (true, true, false) => "已输入，正文保留在剪贴板",
                (true, false, false) => "已输入；剪贴板已更新，正文可从历史取回",
                (false, true, false) => "已发送粘贴，未确认输入；正文保留在剪贴板",
                (false, false, false) => "已发送粘贴，未确认输入；剪贴板已更新，正文已保留",
            }
            .into(),
        })
    })();
    match result {
        Ok(mut result) => {
            crate::debug_log(&format!(
                "input delivery: status={} reason={:?} sent_events={}",
                result.status, result.reason, diagnostics.sent_events,
            ));
            record_target(
                id,
                "delivery",
                result.reason,
                started.elapsed().as_millis() as u64,
                Some(diagnostics.sent_events),
                diagnostics.target.clone(),
            );
            result.diagnostics = Some(diagnostics);
            Ok(result)
        }
        Err(error) => {
            record_target(
                id,
                "delivery",
                Reason::Cancelled,
                started.elapsed().as_millis() as u64,
                Some(diagnostics.sent_events),
                diagnostics.target.clone(),
            );
            Err(error)
        }
    }
}

#[derive(Debug, PartialEq)]
struct ClipboardSnapshot(Vec<(u32, Vec<u8>)>);

struct ClipboardMemory(windows_sys::Win32::Foundation::HGLOBAL);
impl ClipboardMemory {
    unsafe fn new(bytes: &[u8]) -> Result<Self, Reason> {
        use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
        let memory = Self(GlobalAlloc(GMEM_MOVEABLE, bytes.len()));
        if memory.0.is_null() {
            return Err(Reason::ClipboardFailed);
        }
        let pointer = GlobalLock(memory.0);
        if pointer.is_null() {
            return Err(Reason::ClipboardFailed);
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), pointer.cast::<u8>(), bytes.len());
        GlobalUnlock(memory.0);
        Ok(memory)
    }

    unsafe fn publish(&mut self, format: u32) -> Result<(), Reason> {
        if windows_sys::Win32::System::DataExchange::SetClipboardData(format, self.0).is_null() {
            return Err(Reason::ClipboardFailed);
        }
        self.0 = std::ptr::null_mut(); // Ownership passed to Windows.
        Ok(())
    }
}
impl Drop for ClipboardMemory {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { windows_sys::Win32::Foundation::GlobalFree(self.0); }
        }
    }
}

struct ClipboardLock;
impl ClipboardLock {
    unsafe fn open(owner: windows_sys::Win32::Foundation::HWND) -> Result<Self, Reason> {
        if owner.is_null() || windows_sys::Win32::System::DataExchange::OpenClipboard(owner) == 0 {
            return Err(Reason::ClipboardFailed);
        }
        Ok(Self)
    }
}
impl Drop for ClipboardLock {
    fn drop(&mut self) {
        unsafe { windows_sys::Win32::System::DataExchange::CloseClipboard(); }
    }
}

fn clipboard_byte_format(format: u32, registered_name: &str) -> bool {
    // CF_TEXT, CF_OEMTEXT, CF_UNICODETEXT, CF_LOCALE, CF_DIB, CF_DIBV5, CF_HDROP.
    matches!(format, 1 | 7 | 13 | 16 | 8 | 17 | 15)
        || (format >= 0xc000 && matches!(registered_name,
            "HTML Format" | "Rich Text Format" | "Rich Text Format Without Objects" | "PNG" | "JFIF"))
}

// Caller holds OpenClipboard. Opaque handles must never be treated as HGLOBAL.
unsafe fn snapshot_clipboard() -> Result<ClipboardSnapshot, Reason> {
    use windows_sys::Win32::{
        Foundation::{GetLastError, SetLastError},
        System::{
            DataExchange::{EnumClipboardFormats, GetClipboardData, GetClipboardFormatNameW, IsClipboardFormatAvailable},
            Memory::{GlobalLock, GlobalSize, GlobalUnlock},
        },
    };
    const MAX_SNAPSHOT_BYTES: usize = 64 * 1024 * 1024;
    let mut formats = Vec::new();
    let mut total = 0;
    let mut format = 0;
    loop {
        SetLastError(0);
        format = EnumClipboardFormats(format);
        if format == 0 {
            return if GetLastError() == 0 { Ok(ClipboardSnapshot(formats)) } else { Err(Reason::ClipboardPreserved) };
        }
        // Windows can synthesize CF_BITMAP from a stored DIB.
        if format == 2 && (IsClipboardFormatAvailable(8) != 0 || IsClipboardFormatAvailable(17) != 0) {
            continue;
        }
        let mut name = [0u16; 128];
        let len = if format >= 0xc000 { GetClipboardFormatNameW(format, name.as_mut_ptr(), name.len() as i32).max(0) as usize } else { 0 };
        if !clipboard_byte_format(format, &String::from_utf16_lossy(&name[..len])) {
            return Err(Reason::ClipboardPreserved);
        }
        let handle = GetClipboardData(format);
        if handle.is_null() {
            return Err(Reason::ClipboardPreserved);
        }
        let size = GlobalSize(handle);
        if size == 0 || size > MAX_SNAPSHOT_BYTES - total {
            return Err(Reason::ClipboardPreserved);
        }
        let pointer = GlobalLock(handle);
        if pointer.is_null() {
            return Err(Reason::ClipboardPreserved);
        }
        let bytes = std::slice::from_raw_parts(pointer.cast::<u8>(), size).to_vec();
        GlobalUnlock(handle);
        formats.push((format, bytes));
        total += size;
    }
}

fn restore_clipboard(snapshot: ClipboardSnapshot, owner: windows_sys::Win32::Foundation::HWND, sequence: u32) -> Result<(), Reason> {
    use windows_sys::Win32::System::DataExchange::EmptyClipboard;
    if sequence == 0 || unsafe { GetClipboardSequenceNumber() } != sequence {
        return Err(Reason::ClipboardChanged);
    }
    unsafe {
        // Allocate before opening or emptying the current clipboard.
        let pending = snapshot.0.iter().map(|(format, bytes)| Ok((*format, ClipboardMemory::new(bytes)?)))
            .collect::<Result<Vec<_>, Reason>>()?;
        let _clipboard = ClipboardLock::open(owner)?;
        if GetClipboardSequenceNumber() != sequence {
            return Err(Reason::ClipboardChanged);
        }
        if EmptyClipboard() == 0 {
            return Err(Reason::ClipboardFailed);
        }
        for (format, mut memory) in pending {
            memory.publish(format)?;
        }
    }
    Ok(())
}

fn write_clipboard(
    text: &str,
    owner: windows_sys::Win32::Foundation::HWND,
    expected: Option<u32>,
    flag: &AtomicBool,
    snapshot: Option<&mut Option<ClipboardSnapshot>>,
) -> Result<u32, Reason> {
    use windows_sys::Win32::System::DataExchange::{EmptyClipboard, GetClipboardOwner};
    unsafe {
        let data: Vec<u8> = text.encode_utf16().chain(std::iter::once(0)).flat_map(u16::to_le_bytes).collect();
        let mut memory = ClipboardMemory::new(&data)?;
        let clipboard = ClipboardLock::open(owner)?;
        if expected.is_some_and(|old| GetClipboardSequenceNumber() != old) {
            return Err(Reason::ClipboardChanged);
        }
        if flag.load(Ordering::SeqCst) {
            return Err(Reason::Cancelled);
        }
        if let Some(previous) = snapshot {
            if previous.is_none() {
                *previous = Some(snapshot_clipboard()?);
            }
        }
        if EmptyClipboard() == 0 {
            return Err(Reason::ClipboardFailed);
        }
        memory.publish(13)?;
        // CloseClipboard synthesizes CF_TEXT/CF_OEMTEXT/CF_LOCALE and advances
        // the sequence again. A stamp taken while locked rejects our own write.
        drop(clipboard);
        let sequence = GetClipboardSequenceNumber();
        // A different writer may have won immediately after the lock released.
        // Do not adopt its sequence and then paste its content into the target.
        if GetClipboardOwner() != owner {
            return Err(Reason::ClipboardChanged);
        }
        Ok(sequence)
    }
}

#[cfg(test)]
mod clipboard_tests {
    use super::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow};

    #[test]
    fn clipboard_formats_only_copy_known_global_memory_handles() {
        assert!(clipboard_byte_format(8, ""));
        assert!(clipboard_byte_format(13, ""));
        assert!(clipboard_byte_format(0xc012, "HTML Format"));
        assert!(clipboard_byte_format(0xc012, "PNG"));
        assert!(!clipboard_byte_format(2, ""));
        assert!(!clipboard_byte_format(0xc012, "Opaque application format"));
    }

    #[test]
    #[ignore = "uses the desktop clipboard; run only on a disposable Windows test desktop"]
    fn committed_sequence_matches_closed_clipboard_and_stale_writes_are_rejected() {
        unsafe {
            let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
            let owner = CreateWindowExW(
                0,
                class.as_ptr(),
                class.as_ptr(),
                0,
                0,
                0,
                1,
                1,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            );
            assert!(!owner.is_null());
            struct Window(windows_sys::Win32::Foundation::HWND);
            impl Drop for Window {
                fn drop(&mut self) {
                    unsafe { DestroyWindow(self.0); }
                }
            }
            let _window = Window(owner);
            let flag = AtomicBool::new(false);
            let before = GetClipboardSequenceNumber();
            let receipt =
                write_clipboard("WithType clipboard regression", owner, Some(before), &flag, None)
                    .unwrap();
            assert_eq!(
                receipt,
                GetClipboardSequenceNumber(),
                "receipt must describe the committed clipboard after Windows synthesizes text formats"
            );
            let mut clipboard = arboard::Clipboard::new().unwrap();
            assert_eq!(
                clipboard.get_text().unwrap(),
                "WithType clipboard regression"
            );

            let mut snapshot = None;
            let paste_sequence = write_clipboard("Temporary paste", owner, Some(receipt), &flag, Some(&mut snapshot)).unwrap();
            assert!(snapshot.as_ref().unwrap().0.iter().any(|(format, _)| *format == 13));
            restore_clipboard(snapshot.unwrap(), owner, paste_sequence).unwrap();
            assert_eq!(clipboard.get_text().unwrap(), "WithType clipboard regression");

            clipboard.set_text("Newer user copy").unwrap();
            assert_eq!(
                write_clipboard("Stale dictation", owner, Some(receipt), &flag, None),
                Err(Reason::ClipboardChanged)
            );
            assert_eq!(restore_clipboard(ClipboardSnapshot(Vec::new()), owner, paste_sequence), Err(Reason::ClipboardChanged));
            assert_eq!(clipboard.get_text().unwrap(), "Newer user copy");
        }
    }
}

fn modifiers_pressed() -> bool {
    [VK_CONTROL, VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN]
        .iter()
        .any(|key| unsafe { GetAsyncKeyState(*key as i32) } < 0)
}
fn send_paste(keys: policy::PasteKeys) -> u32 {
    fn key(vk: u16, flags: u32) -> INPUT {
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0x57545950,
                },
            },
        }
    }
    let (modifiers, vk): (&[u16], u16) = match keys {
        policy::PasteKeys::CtrlV => (&[VK_CONTROL], 0x56),
        policy::PasteKeys::CtrlShiftV => (&[VK_CONTROL, VK_SHIFT], 0x56),
    };
    let mut inputs: Vec<_> = modifiers.iter().map(|vk| key(*vk, 0)).collect();
    inputs.extend([key(vk, 0), key(vk, KEYEVENTF_KEYUP)]);
    inputs.extend(modifiers.iter().rev().map(|vk| key(*vk, KEYEVENTF_KEYUP)));
    unsafe {
        let sent = SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        );
        if sent > 0 && sent < inputs.len() as u32 {
            let mut releases = vec![key(vk, KEYEVENTF_KEYUP)];
            releases.extend(modifiers.iter().rev().map(|vk| key(*vk, KEYEVENTF_KEYUP)));
            SendInput(
                releases.len() as u32,
                releases.as_ptr(),
                std::mem::size_of::<INPUT>() as i32,
            );
        }
        sent
    }
}
