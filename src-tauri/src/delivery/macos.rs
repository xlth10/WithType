//! macOS AX focus ownership and one Cmd+V. Unsupported targets retain the result.
use super::*;
use crate::delivery::selection::SelectionStatus;
use objc2::{class, msg_send, runtime::AnyObject};
use std::{
    ffi::c_void,
    ptr, thread,
    time::{Duration, Instant},
};

type CF = *const c_void;
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
struct Range {
    location: isize,
    length: isize,
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    static kCFBooleanTrue: CF;
    static kCFRunLoopDefaultMode: CF;
    fn CFRunLoopGetCurrent() -> CF;
    fn CFRunLoopAddSource(run_loop: CF, source: CF, mode: CF);
    fn CFRunLoopRemoveSource(run_loop: CF, source: CF, mode: CF);
    fn CFRunLoopRunInMode(mode: CF, seconds: f64, return_after_source: u8) -> i32;
    static kCFTypeDictionaryKeyCallBacks: c_void;
    static kCFTypeDictionaryValueCallBacks: c_void;
    fn CFDictionaryCreate(
        allocator: CF,
        keys: *const CF,
        values: *const CF,
        num_values: isize,
        key_callbacks: *const c_void,
        value_callbacks: *const c_void,
    ) -> CF;
    fn CFRelease(value: CF);
    fn CFArrayGetCount(array: CF) -> isize;
    fn CFArrayGetValueAtIndex(array: CF, index: isize) -> CF;
    fn CFDictionaryGetValue(dictionary: CF, key: CF) -> CF;
    fn CFNumberGetValue(number: CF, kind: isize, value: *mut i32) -> u8;
    fn CFEqual(a: CF, b: CF) -> u8;
    fn CFGetTypeID(value: CF) -> usize;
    fn CFStringGetTypeID() -> usize;
    fn CFStringCreateWithBytes(
        allocator: CF,
        bytes: *const u8,
        length: isize,
        encoding: u32,
        external: u8,
    ) -> CF;
    fn CFStringGetLength(value: CF) -> isize;
    fn CFStringGetCString(value: CF, bytes: *mut u8, capacity: isize, encoding: u32) -> u8;
    fn CFBooleanGetValue(value: CF) -> u8;
}
#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    static kAXTrustedCheckOptionPrompt: CF;
    fn AXIsProcessTrusted() -> u8;
    fn AXIsProcessTrustedWithOptions(options: CF) -> u8;
    fn AXUIElementCreateSystemWide() -> CF;
    fn AXUIElementCreateApplication(pid: i32) -> CF;
    static kCGWindowOwnerPID: CF;
    static kCGWindowLayer: CF;
    static kCGWindowBounds: CF;
    fn CGWindowListCopyWindowInfo(options: u32, relative_to: u32) -> CF;
    fn CGRectMakeWithDictionaryRepresentation(dictionary: CF, rect: *mut WindowFrame) -> bool;
    fn AXUIElementCopyAttributeValue(element: CF, name: CF, value: *mut CF) -> i32;
    fn AXUIElementIsAttributeSettable(element: CF, name: CF, settable: *mut u8) -> i32;
    fn AXUIElementSetMessagingTimeout(element: CF, timeout: f32) -> i32;
    fn AXUIElementGetPid(element: CF, pid: *mut i32) -> i32;
    fn AXObserverCreate(pid: i32, callback: extern "C" fn(CF, CF, CF, *mut c_void), observer: *mut CF) -> i32;
    fn AXObserverAddNotification(observer: CF, element: CF, name: CF, context: *mut c_void) -> i32;
    fn AXObserverGetRunLoopSource(observer: CF) -> CF;
    fn AXValueGetValue(value: CF, kind: u32, out: *mut c_void) -> u8;
    fn CGEventSourceFlagsState(state: i32) -> u64;
    fn CGEventCreateKeyboardEvent(source: CF, key: u16, down: bool) -> CF;
    fn CGEventSetFlags(event: CF, flags: u64);
    fn CGEventPost(tap: u32, event: CF);
}
#[link(name = "AppKit", kind = "framework")]
extern "C" {}

// CF/AX references are retained and used only under the serialized delivery mutex.
struct Object(CF);
unsafe impl Send for Object {}
impl Drop for Object {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                CFRelease(self.0);
            }
        }
    }
}
impl Object {
    fn own(raw: CF) -> Option<Self> {
        (!raw.is_null()).then(|| Self(raw))
    }
    fn string(text: &str) -> Self {
        Self(unsafe {
            CFStringCreateWithBytes(
                ptr::null(),
                text.as_ptr(),
                text.len() as isize,
                0x08000100,
                0,
            )
        })
    }
    fn attr(&self, name: &str) -> Option<Self> {
        let name = Self::string(name);
        let mut value = ptr::null();
        (unsafe { AXUIElementCopyAttributeValue(self.0, name.0, &mut value) } == 0)
            .then(|| Self::own(value))
            .flatten()
    }
    fn text(&self) -> Option<String> {
        unsafe {
            if CFGetTypeID(self.0) != CFStringGetTypeID() {
                return None;
            }
            let length = CFStringGetLength(self.0);
            if length > 200_000 {
                return None;
            }
            let mut buffer = vec![0; length as usize * 4 + 1];
            if CFStringGetCString(
                self.0,
                buffer.as_mut_ptr(),
                buffer.len() as isize,
                0x08000100,
            ) == 0
            {
                return None;
            }
            let end = buffer.iter().position(|b| *b == 0).unwrap_or(buffer.len());
            String::from_utf8(buffer[..end].to_vec()).ok()
        }
    }
}

fn clipboard_sequence() -> isize {
    unsafe {
        let board: *mut AnyObject = msg_send![class!(NSPasteboard), generalPasteboard];
        msg_send![board, changeCount]
    }
}
fn focused() -> Option<Object> {
    let system = Object::own(unsafe { AXUIElementCreateSystemWide() })?;
    unsafe {
        AXUIElementSetMessagingTimeout(system.0, 0.15);
    }
    let field = system.attr("AXFocusedUIElement")?;
    unsafe {
        AXUIElementSetMessagingTimeout(field.0, 0.15);
    }
    Some(field)
}

pub(crate) fn learning_permission_granted() -> bool {
    unsafe { AXIsProcessTrusted() != 0 }
}

pub(crate) fn request_accessibility_permission() -> bool {
    unsafe {
        let keys = [kAXTrustedCheckOptionPrompt];
        let values = [kCFBooleanTrue];
        let Some(options) = Object::own(CFDictionaryCreate(
            ptr::null(),
            keys.as_ptr(),
            values.as_ptr(),
            1,
            &kCFTypeDictionaryKeyCallBacks,
            &kCFTypeDictionaryValueCallBacks,
        )) else {
            return AXIsProcessTrusted() != 0;
        };
        AXIsProcessTrustedWithOptions(options.0) != 0
    }
}

/// Retains exactly the verified target. It is moved to one observation worker,
/// never shared with delivery and never used to modify the external field.
pub(crate) struct FocusedCorrectionField {
    element: Object,
}
impl FocusedCorrectionField {
    pub(crate) fn is_focused(&self) -> bool {
        if !learning_permission_granted() {
            return false;
        }
        let Some(now) = focused() else {
            return false;
        };
        (unsafe { CFEqual(self.element.0, now.0) != 0 }) && field_reason(&now) == Reason::Ready
    }
    pub(crate) fn read(&self) -> Option<String> {
        if !learning_permission_granted() {
            return None;
        }
        self.element.attr("AXValue")?.text()
    }
}


/// The AX notification only wakes the worker. It contains no field text.
/// Some applications do not publish it, so the worker also polls every 250 ms.
pub(crate) struct ValueNotifications {
    _observer: Object,
    source: CF,
    run_loop: CF,
}
impl ValueNotifications {
    pub(crate) fn wait_for_change(&self, timeout: Duration) -> bool {
        const HANDLED_SOURCE: i32 = 4;
        unsafe { CFRunLoopRunInMode(kCFRunLoopDefaultMode, timeout.as_secs_f64(), 1) == HANDLED_SOURCE }
    }
}
impl Drop for ValueNotifications {
    fn drop(&mut self) {
        unsafe { CFRunLoopRemoveSource(self.run_loop, self.source, kCFRunLoopDefaultMode); }
    }
}
impl FocusedCorrectionField {
    pub(crate) fn value_notifications(&self) -> Option<ValueNotifications> {
        extern "C" fn wake(_: CF, _: CF, _: CF, _: *mut c_void) {}
        let mut pid = 0;
        let mut observer = ptr::null();
        unsafe {
            if AXUIElementGetPid(self.element.0, &mut pid) != 0
                || AXObserverCreate(pid, wake, &mut observer) != 0
            {
                return None;
            }
            let observer = Object::own(observer)?;
            let changed = Object::string("AXValueChanged");
            if AXObserverAddNotification(observer.0, self.element.0, changed.0, ptr::null_mut()) != 0 {
                return None;
            }
            let source = AXObserverGetRunLoopSource(observer.0);
            if source.is_null() {
                return None;
            }
            let run_loop = CFRunLoopGetCurrent();
            CFRunLoopAddSource(run_loop, source, kCFRunLoopDefaultMode);
            Some(ValueNotifications { _observer: observer, source, run_loop })
        }
    }
}

fn selection(field: &Object) -> Option<Range> {
    let value = field.attr("AXSelectedTextRange")?;
    let mut range = Range {
        location: 0,
        length: 0,
    };
    (unsafe { AXValueGetValue(value.0, 4, (&mut range as *mut Range).cast()) } != 0)
        .then_some(range)
}
fn field_reason(field: &Object) -> Reason {
    let role = field
        .attr("AXRole")
        .and_then(|v| v.text())
        .unwrap_or_default();
    let subtype = field
        .attr("AXSubrole")
        .and_then(|v| v.text())
        .unwrap_or_default();
    if role == "AXSecureTextField" || subtype == "AXSecureTextField" {
        return Reason::Password;
    }
    if let Some(enabled) = field.attr("AXEnabled") {
        if unsafe { CFBooleanGetValue(enabled.0) } == 0 {
            return Reason::TargetDisabled;
        }
    }
    let name = Object::string("AXValue");
    let mut writable = 0;
    let settable = unsafe { AXUIElementIsAttributeSettable(field.0, name.0, &mut writable) } == 0
        && writable != 0;
    if settable && matches!(role.as_str(), "AXTextField" | "AXTextArea" | "AXComboBox") {
        Reason::Ready
    } else {
        Reason::ProviderUnsupported
    }
}

struct Target {
    field: Option<Object>,
    before: Option<String>,
    selection: Option<Range>,
    sequence: isize,
    capture: CaptureInfo,
    created: Instant,
}
impl Target {
    fn missing() -> Self {
        Self {
            field: None,
            before: None,
            selection: None,
            sequence: clipboard_sequence(),
            capture: CaptureInfo::new(Reason::CaptureMissing, 0),
            created: Instant::now(),
        }
    }
}
fn targets() -> &'static Mutex<HashMap<String, Target>> {
    static VALUES: OnceLock<Mutex<HashMap<String, Target>>> = OnceLock::new();
    VALUES.get_or_init(Default::default)
}
fn extract_utf16_slice(text: &str, range: Range) -> Option<String> {
    if range.length <= 0 {
        return Some(String::new());
    }
    let start = usize::try_from(range.location).ok()?;
    let len = usize::try_from(range.length).ok()?;
    let end = start.checked_add(len)?;
    let utf16: Vec<u16> = text.encode_utf16().collect();
    if end > utf16.len() {
        return None;
    }
    String::from_utf16(&utf16[start..end]).ok()
}

fn read_selection_context(
    field: Option<&Object>,
    reason: Reason,
    range: Option<Range>,
) -> SelectionContext {
    if reason == Reason::OwnProcess {
        return SelectionContext::status(SelectionStatus::Empty);
    }
    if reason == Reason::Password {
        return SelectionContext::status(SelectionStatus::Protected);
    }
    let Some(field) = field else {
        return SelectionContext::status(SelectionStatus::Unavailable);
    };
    if let Some(selected) = field.attr("AXSelectedText").and_then(|v| v.text()) {
        return SelectionContext::selected(selected);
    }
    if let Some(r) = range {
        if r.length <= 0 {
            return SelectionContext::status(SelectionStatus::Empty);
        }
        if let Some(value) = field.attr("AXValue").and_then(|v| v.text()) {
            if let Some(slice) = extract_utf16_slice(&value, r) {
                return SelectionContext::selected(slice);
            }
        }
    }
    SelectionContext::status(SelectionStatus::Unavailable)
}

static SERIAL: Mutex<()> = Mutex::new(());
fn snapshot(include_selection: bool) -> Target {
    let started = Instant::now();
    let sequence = clipboard_sequence();
    let trusted = unsafe { AXIsProcessTrusted() } != 0;
    let field = if trusted { focused() } else { None };
    let mut reason = if field.is_some() {
        Reason::Ready
    } else {
        Reason::NoFocus
    };
    let mut identity = None;
    if let Some(field) = &field {
        let mut pid = 0;
        unsafe {
            AXUIElementGetPid(field.0, &mut pid);
        }
        reason = if pid as u32 == std::process::id() {
            Reason::OwnProcess
        } else {
            field_reason(field)
        };
        identity = Some(TargetIdentity {
            window: pid as isize,
            child: 0,
            process_id: pid as u32,
            focus_source: Some("macos_accessibility"),
            text_source: Some(if include_selection {
                "ax_selected_text"
            } else {
                "ax_value"
            }),
            hresult: None,
        });
    }
    let range = field.as_ref().and_then(selection);
    let before = if !include_selection && reason == Reason::Ready {
        field
            .as_ref()
            .and_then(|f| f.attr("AXValue"))
            .and_then(|v| v.text())
    } else {
        None
    };
    let mut capture = CaptureInfo::new(reason, started.elapsed().as_millis() as u64);
    capture.target = identity;
    if include_selection {
        capture.selection = Some(if trusted {
            read_selection_context(field.as_ref(), reason, range)
        } else {
            SelectionContext::status(SelectionStatus::Unavailable)
        });
    }
    if !trusted {
        capture.message =
            "请在系统设置 → 隐私与安全性 → 辅助功能中允许 WithType；当前结果可手动复制".into();
    }
    Target {
        field,
        before,
        selection: range,
        sequence,
        capture,
        created: started,
    }
}
pub(super) fn prime(id: String, flag: Arc<AtomicBool>, include_selection: bool) {
    if flag.load(Ordering::SeqCst) {
        return;
    }
    let Ok(_serial) = SERIAL.lock() else {
        return;
    };
    let target = snapshot(include_selection);
    if let Ok(mut values) = targets().lock() {
        if values.len() >= 256 {
            values.clear();
        }
        values.insert(id, target);
    }
}
pub(super) fn capture(
    id: String,
    flag: Arc<AtomicBool>,
    input_token: Option<String>,
    include_selection: bool,
) -> Result<CaptureInfo, String> {
    let _serial = SERIAL.lock().map_err(|e| e.to_string())?;
    if flag.load(Ordering::SeqCst) {
        return Err("输入已取消".into());
    }
    let mut values = targets().lock().map_err(|e| e.to_string())?;
    let target = match input_token {
        Some(key) => values
            .remove(&key)
            .filter(|target| target.created.elapsed() <= Duration::from_secs(5))
            .unwrap_or_else(Target::missing),
        None => values
            .remove(&id)
            .unwrap_or_else(|| snapshot(include_selection)),
    };
    let info = target.capture.clone().for_selection(include_selection);
    if values.len() >= 256 {
        values.clear();
    }
    if !include_selection {
        values.insert(id, target);
    }
    Ok(info)
}
fn unchanged(target: &Target) -> Result<(), Reason> {
    let now = focused().ok_or(Reason::NoFocus)?;
    let before = target.field.as_ref().ok_or(Reason::CaptureMissing)?;
    if unsafe { CFEqual(before.0, now.0) } == 0 {
        return Err(Reason::FocusChanged);
    }
    if field_reason(&now) != Reason::Ready {
        return Err(Reason::ReadOnly);
    }
    if target.selection != selection(&now) {
        return Err(Reason::SelectionChanged);
    }
    if let Some(before) = &target.before {
        if now.attr("AXValue").and_then(|v| v.text()).as_ref() != Some(before) {
            return Err(Reason::ContentChanged);
        }
    }
    Ok(())
}
fn expected_value(before: &str, range: Range, text: &str) -> Option<String> {
    let utf16: Vec<_> = before.encode_utf16().collect();
    let start = usize::try_from(range.location).ok()?;
    let end = start.checked_add(usize::try_from(range.length).ok()?)?;
    if end > utf16.len() {
        return None;
    }
    let mut result = utf16[..start].to_vec();
    result.extend(text.encode_utf16());
    result.extend_from_slice(&utf16[end..]);
    String::from_utf16(&result).ok()
}
fn mark_paste_sent(result: &mut Delivery) {
    result.status = "sent".into();
    result.reason = Reason::SentUnverified;
}
pub(super) fn deliver(
    text: String,
    id: String,
    auto: bool,
    flag: Arc<AtomicBool>,
    app: tauri::AppHandle,
    learn: bool,
) -> Result<Delivery, String> {
    crate::correction_monitor::stop_learning_monitor();
    let _serial = SERIAL.lock().map_err(|e| e.to_string())?;
    let target = targets().lock().map_err(|e| e.to_string())?.remove(&id);
    if flag.load(Ordering::SeqCst) {
        return Err("输入已取消".into());
    }
    if let Some(target) = &target {
        if clipboard_sequence() != target.sequence {
            let mut result = Delivery::retained(Reason::ClipboardChanged.message());
            result.reason = Reason::ClipboardChanged;
            return Ok(result);
        }
    }
    let previous_clipboard = if auto {
        arboard::Clipboard::new()
            .and_then(|mut c| c.get_text())
            .ok()
            .filter(|prev| prev.len() <= 256 * 1024 && prev != &text)
    } else {
        None
    };
    let mut result = match arboard::Clipboard::new().and_then(|mut c| c.set_text(&text)) {
        Ok(_) => Delivery::copied("已复制，可以粘贴"),
        Err(e) => return Ok(Delivery::retained(format!("复制失败，结果已保留：{e}"))),
    };
    if !auto {
        return Ok(result);
    }
    let Some(target) = target else {
        result.reason = Reason::CaptureMissing;
        result.message = result.reason.message().into();
        return Ok(result);
    };
    if target.capture.reason != Reason::Ready {
        result.reason = target.capture.reason;
        result.message = format!("{}；结果已复制", target.capture.message);
        return Ok(result);
    }
    let sequence = clipboard_sequence();
    let wait = Instant::now();
    const MODIFIERS: u64 = (1 << 17) | (1 << 18) | (1 << 19) | (1 << 20);
    while unsafe { CGEventSourceFlagsState(0) } & MODIFIERS != 0
        && wait.elapsed() < Duration::from_millis(1500)
    {
        if flag.load(Ordering::SeqCst) {
            return Err("输入已取消".into());
        }
        thread::sleep(Duration::from_millis(15));
    }
    let reason = if unsafe { CGEventSourceFlagsState(0) } & MODIFIERS != 0 {
        Some(Reason::ModifiersHeld)
    } else if clipboard_sequence() != sequence {
        Some(Reason::ClipboardChanged)
    } else {
        unchanged(&target).err()
    };
    if let Some(reason) = reason {
        result.reason = reason;
        result.message = format!("{}；结果已保留", reason.message());
        return Ok(result);
    }
    let events: Option<Vec<Object>> = [
        (55, true, 1 << 20),
        (9, true, 1 << 20),
        (9, false, 1 << 20),
        (55, false, 0),
    ]
    .into_iter()
    .map(|(key, down, flags)| {
        let event = Object::own(unsafe { CGEventCreateKeyboardEvent(ptr::null(), key, down) })?;
        unsafe {
            CGEventSetFlags(event.0, flags);
        }
        Some(event)
    })
    .collect();
    let Some(events) = events else {
        result.reason = Reason::SendFailed;
        result.message = result.reason.message().into();
        return Ok(result);
    };
    if flag.load(Ordering::SeqCst) {
        return Err("输入已取消".into());
    }
    if clipboard_sequence() != sequence || unchanged(&target).is_err() {
        result.reason = Reason::FocusChanged;
        result.message = result.reason.message().into();
        return Ok(result);
    }
    for event in &events {
        unsafe {
            CGEventPost(0, event.0);
        }
    }
    mark_paste_sent(&mut result);
    let expected = target
        .before
        .as_ref()
        .zip(target.selection)
        .and_then(|(before, range)| expected_value(before, range, &text));
    if let Some(expected) = expected {
        let started = Instant::now();
        while started.elapsed() < Duration::from_millis(280) {
            let step = if started.elapsed() < Duration::from_millis(90) {
                15
            } else {
                25
            };
            thread::sleep(Duration::from_millis(step));
            let Some(field) = focused() else {
                break;
            };
            if unsafe { CFEqual(target.field.as_ref().unwrap().0, field.0) } == 0 {
                break;
            }
            if field.attr("AXValue").and_then(|v| v.text()).as_ref() == Some(&expected) {
                result.pasted = true;
                result.status = "inserted".into();
                result.reason = Reason::Inserted;
                break;
            }
        }
    }
    if (result.pasted || result.status == "sent")
        && learn
        && crate::correction_monitor::is_enabled()
    {
        let anchors = target
            .before
            .as_ref()
            .zip(target.selection)
            .and_then(|(before, range)| {
                crate::correction_monitor::Anchors::from_utf16_range(
                    before,
                    usize::try_from(range.location).ok()?,
                    usize::try_from(range.length).ok()?,
                )
            });
        if let Some(field) = target
            .field
            .filter(|field| field_reason(field) == Reason::Ready)
        {
            crate::correction_monitor::start_confirmed(
                app,
                text,
                id,
                FocusedCorrectionField { element: field },
                anchors,
                target.before,
                result.pasted,
                flag,
            );
        }
    }
    if matches!(result.status.as_str(), "inserted" | "sent") {
        if let Some(prev) = previous_clipboard {
            let expected_seq = sequence;
            let _ = thread::Builder::new()
                .name("withtype-clipboard-restore".into())
                .spawn(move || {
                    thread::sleep(Duration::from_millis(160));
                    if clipboard_sequence() == expected_seq {
                        if let Ok(mut clipboard) = arboard::Clipboard::new() {
                            let _ = clipboard.set_text(prev);
                        }
                    }
                });
        }
    }
    result.message = result.reason.message().into();
    result.diagnostics = Some(DeliveryDiagnostics {
        sent_events: 4,
        target: target.capture.target,
        ..Default::default()
    });
    Ok(result)
}
#[repr(C)]
#[derive(Default)]
struct WindowFrame {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

impl WindowFrame {
    fn rect(self) -> Option<crate::floating::DesktopRect> {
        (self.x.is_finite()
            && self.y.is_finite()
            && self.width.is_finite()
            && self.height.is_finite()
            && self.width > 0.0
            && self.height > 0.0)
            .then_some(crate::floating::DesktopRect {
                x: self.x,
                y: self.y,
                width: self.width,
                height: self.height,
            })
    }
}

fn ax_focused_window(pid: i32) -> Option<crate::floating::DesktopRect> {
    let app = Object::own(unsafe { AXUIElementCreateApplication(pid) })?;
    unsafe { AXUIElementSetMessagingTimeout(app.0, 0.08) };
    let window = app.attr("AXFocusedWindow")?;
    unsafe { AXUIElementSetMessagingTimeout(window.0, 0.08) };
    let position = window.attr("AXPosition")?;
    let size = window.attr("AXSize")?;
    let mut origin = [0.0f64; 2];
    let mut extent = [0.0f64; 2];
    if unsafe { AXValueGetValue(position.0, 1, origin.as_mut_ptr().cast()) } == 0
        || unsafe { AXValueGetValue(size.0, 2, extent.as_mut_ptr().cast()) } == 0
    {
        return None;
    }
    WindowFrame {
        x: origin[0],
        y: origin[1],
        width: extent[0],
        height: extent[1],
    }
    .rect()
}

/// AX and Quartz window bounds are in top-left desktop points. Only geometry is read.
pub(crate) fn foreground_frame() -> Option<crate::floating::DesktopRect> {
    let pid: i32 = unsafe {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        let app: *mut AnyObject = msg_send![workspace, frontmostApplication];
        if app.is_null() {
            return None;
        }
        msg_send![app, processIdentifier]
    };
    if pid <= 0 {
        return None;
    }
    if pid as u32 != std::process::id() && learning_permission_granted() {
        if let Some(frame) = ax_focused_window(pid) {
            return Some(frame);
        }
    }
    // On-screen windows in front-to-back order, excluding desktop elements.
    let list = Object::own(unsafe { CGWindowListCopyWindowInfo(1 | 16, 0) })?;
    let number = |entry, key| {
        let raw = unsafe { CFDictionaryGetValue(entry, key) };
        let mut value: i32 = 0;
        (!raw.is_null() && unsafe { CFNumberGetValue(raw, 3, &mut value) } != 0).then_some(value)
    };
    (0..unsafe { CFArrayGetCount(list.0) }).find_map(|index| {
        let entry = unsafe { CFArrayGetValueAtIndex(list.0, index) };
        if number(entry, unsafe { kCGWindowOwnerPID }) != Some(pid)
            || number(entry, unsafe { kCGWindowLayer }) != Some(0)
        {
            return None;
        }
        let bounds = unsafe { CFDictionaryGetValue(entry, kCGWindowBounds) };
        let mut frame = WindowFrame::default();
        if bounds.is_null()
            || !unsafe { CGRectMakeWithDictionaryRepresentation(bounds, &mut frame) }
        {
            return None;
        }
        frame.rect()
    })
}

pub(super) fn caret() -> Option<crate::card_position::Rect> {
    None
}

#[cfg(test)]
mod tests {
    #[test]
    fn sent_paste_is_not_misreported_as_copy_only() {
        let mut result = super::Delivery::copied("copied");
        super::mark_paste_sent(&mut result);
        assert_eq!(result.status, "sent");
        assert!(result.copied);
        assert!(!result.pasted);
        assert_eq!(result.reason, super::Reason::SentUnverified);
    }

    use super::*;
    #[test]
    fn insertion_uses_accessibility_utf16_ranges() {
        assert_eq!(
            expected_value(
                "前🙂旧后",
                Range {
                    location: 3,
                    length: 1
                },
                "新文字"
            ),
            Some("前🙂新文字后".into())
        );
        assert_eq!(
            expected_value(
                "abc",
                Range {
                    location: 9,
                    length: 0
                },
                "x"
            ),
            None
        );
        assert_eq!(
            expected_value(
                "🙂",
                Range {
                    location: 1,
                    length: 0
                },
                "x"
            ),
            None
        );
    }

    #[test]
    fn extract_utf16_slice_reads_selection_accurately() {
        assert_eq!(
            extract_utf16_slice(
                "前🙂选中文后",
                Range {
                    location: 3,
                    length: 3
                }
            ),
            Some("选中文".into())
        );
        assert_eq!(
            extract_utf16_slice(
                "abc",
                Range {
                    location: 1,
                    length: 0
                }
            ),
            Some(String::new())
        );
        assert_eq!(
            extract_utf16_slice(
                "abc",
                Range {
                    location: 2,
                    length: 5
                }
            ),
            None
        );
    }
}
