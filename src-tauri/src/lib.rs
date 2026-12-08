mod apple_speech;
mod audio;
mod local_asr;
mod background;
#[cfg(feature = "benchmark")]
pub mod benchmark;
mod card_position;
mod correction_monitor;
mod delivery;
mod floating;
mod history;
mod withpin;
#[cfg(target_os = "macos")]
mod macos_crypto;
#[cfg(target_os = "macos")]
mod macos_hotkey;
#[cfg(windows)]
mod overlay_windows;
mod quick_phrase;
mod skills;
mod startup;
mod text_api;
mod text_stream;
#[cfg(windows)]
mod uia;
mod vocabulary;
#[cfg(any(windows, test))]
mod windows_hotkey;

use std::{
    fs,
    future::Future,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, OnceLock,
    },
    time::{Duration, Instant},
};

use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use tauri::{
    menu::{MenuBuilder, MenuItemBuilder},
    tray::TrayIconBuilder,
    AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize,
};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

// Keep the legacy credential service through the WithType rename.
const SERVICE_NAME: &str = "app.typefree.windows.unofficial";
const ACCOUNT_NAME: &str = "qwen-asr-api-key";

static APP_ICON: &[u8] = include_bytes!("../icons/ink-v3/icon.ico");

fn app_icon() -> tauri::Result<tauri::image::Image<'static>> {
    tauri::image::Image::from_bytes(APP_ICON)
}

// A transparent, monochrome version of the three ink dots. macOS tints
// template images for light and dark menu bars; the full app icon stays intact.
#[cfg(target_os = "macos")]
fn menu_bar_icon() -> tauri::image::Image<'static> {
    const SIZE: u32 = 32;
    let dots = [
        (17.2_f32, 10.0_f32, 5.5_f32),
        (8.5, 20.0, 3.7),
        (24.0, 21.0, 2.4),
    ];
    let mut rgba = vec![0; (SIZE * SIZE * 4) as usize];
    for y in 0..SIZE {
        for x in 0..SIZE {
            let mut coverage = 0;
            for sy in 0..4 {
                for sx in 0..4 {
                    let px = x as f32 + (sx as f32 + 0.5) / 4.0;
                    let py = y as f32 + (sy as f32 + 0.5) / 4.0;
                    if dots
                        .iter()
                        .any(|(cx, cy, r)| (px - cx).powi(2) + (py - cy).powi(2) <= r * r)
                    {
                        coverage += 1;
                    }
                }
            }
            rgba[((y * SIZE + x) * 4 + 3) as usize] = (coverage * 255 / 16) as u8;
        }
    }
    tauri::image::Image::new_owned(rgba, SIZE, SIZE)
}

#[tauri::command]
fn open_accessibility_settings() -> Result<(), String> {
    open_macos_privacy_settings("accessibility".into())
}

#[tauri::command]
fn open_macos_privacy_settings(permission: String) -> Result<(), String> {
    let pane = match permission.as_str() {
        "accessibility" => "Privacy_Accessibility",
        "microphone" => "Privacy_Microphone",
        "speech" => "Privacy_SpeechRecognition",
        _ => return Err("未知的权限设置".into()),
    };
    #[cfg(target_os = "macos")]
    {
        if permission == "accessibility" && delivery::request_accessibility_permission() {
            return Ok(());
        }
        std::process::Command::new("open")
            .arg(format!(
                "x-apple.systempreferences:com.apple.preference.security?{pane}"
            ))
            .spawn()
            .map(|_| ())
            .map_err(|error| format!("无法打开系统设置：{error}"))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = pane;
        Err("当前系统不支持此设置入口".into())
    }
}

/// 双 bug 排查用的临时诊断日志，写到系统临时目录的 typefree-debug.log。
/// 定位完成后会移除，不是正式日志设施：不记正文内容，只记定位需要的窗口与按键事实。
fn debug_log(message: &str) {
    use std::io::Write;
    let path = std::env::temp_dir().join("typefree-debug.log");
    let _ = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .and_then(|mut file| {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default();
            writeln!(
                file,
                "[{:?}+{:03}ms] {}",
                now.as_secs(),
                now.subsec_millis(),
                message
            )
        });
}

/// Capture the foreground before asynchronous voice work begins.
#[cfg(target_os = "windows")]
fn foreground_window() -> windows_sys::Win32::Foundation::HWND {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    unsafe { GetForegroundWindow() }
}

/// 与前端 src/text/settingsMigration.js 的默认值一致。
const DEFAULT_DICTATION_SHORTCUT: &str = "Ctrl+Alt+Space";
const DEFAULT_ASK_SHORTCUT: &str = "Ctrl+Alt+Shift+Space";
const DEFAULT_ACTION_SHORTCUT: &str = "Ctrl+Alt+Shift+T";
const DEFAULT_COPY_SHORTCUT: &str = "Ctrl+Alt+V";

/// 当前实际注册成功的四个组合。
///
/// 记着「注册成功的值」而不是「配置里的值」很重要：注册失败（被别的程序占用）时
/// 两者会不一致，如果按配置去 unregister，就会去注销一个从未注册过的快捷键而报错，
/// 连带把其他好用的键也搞坏。
///
/// 名字不能叫 ShortcutState：插件里已经有一个同名的枚举（按键的按下/抬起状态）。
#[derive(Default)]
struct ShortcutRegistry(Mutex<RegisteredShortcuts>);

#[derive(Default)]
struct ShortcutCaptureState(AtomicBool);
#[derive(Default)]
struct InteractionActiveState {
    capturing: AtomicBool,
    waiting: AtomicBool,
}
impl InteractionActiveState {
    fn can_cancel(&self) -> bool {
        self.capturing.load(Ordering::SeqCst) || self.waiting.load(Ordering::SeqCst)
    }
}

#[cfg(test)]
mod interaction_tests {
    use super::*;
    #[test]
    fn pending_can_be_cancelled_without_becoming_an_active_recording() {
        let state = InteractionActiveState::default();
        assert!(!state.can_cancel());
        state.waiting.store(true, Ordering::SeqCst);
        assert!(state.can_cancel());
        assert!(!state.capturing.load(Ordering::SeqCst));
        state.waiting.store(false, Ordering::SeqCst);
        assert!(!state.can_cancel());
    }
}

#[derive(Default, Clone)]
struct RegisteredShortcuts {
    dictation: String,
    ask: String,
    action: String,
    copy: String,
    phrase: String,
}

#[derive(Default)]
struct AnswerCardState(Mutex<AnswerCardSession>);
#[derive(Default)]
struct AnswerCardSession {
    card: Option<AnswerCardData>,
    closed_request_id: Option<String>,
}
#[derive(Default)]
struct CardAnchorState(Mutex<Option<(String, card_position::Anchor)>>);

#[derive(Default)]
struct QuickPhraseState {
    config: Mutex<quick_phrase::QuickPhrase>,
    busy: AtomicBool,
    shortcut_error: Mutex<Option<String>>,
}

#[derive(Default)]
struct FloatingContext {
    monitor: Option<tauri::Monitor>,
    overlay_state: Option<OverlayState>,
    primed_monitor: Option<(String, (f64, f64))>,
}
impl FloatingContext {
    fn can_show_learning(&self) -> bool {
        self.overlay_state.as_ref().is_none_or(|current| matches!(current.state.as_str(), "idle" | "done" | "learned"))
    }

    fn dismiss_overlay(&mut self, revision: u64) -> Option<OverlayState> {
        let current = self.overlay_state.as_ref()?;
        if current.revision == revision && current.state == "idle" {
            return Some(current.clone());
        }
        if current.revision != revision || !matches!(current.state.as_str(), "done" | "error" | "learned") {
            return None;
        }
        let idle = OverlayState {
            state: "idle".into(),
            revision: revision + 1,
            ..Default::default()
        };
        self.overlay_state = Some(idle.clone());
        Some(idle)
    }
}
#[derive(Default)]
struct FloatingContextState(Mutex<FloatingContext>);

fn cursor_monitor(window: &tauri::WebviewWindow) -> Option<tauri::Monitor> {
    window
        .cursor_position()
        .ok()
        .and_then(|point| {
            #[cfg(target_os = "macos")]
            let point =
                point.to_logical::<f64>(window.primary_monitor().ok().flatten()?.scale_factor());
            window.monitor_from_point(point.x, point.y).ok().flatten()
        })
        .or_else(|| window.primary_monitor().ok().flatten())
        .or_else(|| window.current_monitor().ok().flatten())
}

fn same_monitor(left: &tauri::Monitor, right: &tauri::Monitor) -> bool {
    left.position() == right.position() && left.name() == right.name()
}

fn foreground_monitor(
    window: &tauri::WebviewWindow,
    monitors: &[tauri::Monitor],
) -> Option<tauri::Monitor> {
    #[cfg(windows)]
    {
        let _ = monitors;
        let (x, y) = delivery::foreground_monitor_point()?;
        return window.monitor_from_point(x, y).ok().flatten();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = window;
        let frame = delivery::foreground_frame()?;
        let index = floating::most_overlapping(
            frame,
            monitors.iter().map(|monitor| {
                // Quartz desktop frames and monitor origins must share logical points.
                let scale = monitor.scale_factor();
                let position = monitor.position().to_logical::<f64>(scale);
                let size = monitor.size().to_logical::<f64>(scale);
                floating::DesktopRect {
                    x: position.x,
                    y: position.y,
                    width: size.width,
                    height: size.height,
                }
            }),
        )?;
        return monitors.get(index).cloned();
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (window, monitors);
        None
    }
}

fn floating_monitor(
    app: &AppHandle,
    window: &tauri::WebviewWindow,
    new_session: bool,
    preferred_point: Option<(f64, f64)>,
) -> Option<tauri::Monitor> {
    let state = app.state::<FloatingContextState>();
    let monitors = window.available_monitors().ok().unwrap_or_default();
    let previous = state.0.lock().ok()?.monitor.clone();
    // Resolve on entry, retain throughout recording and processing. A display
    // removed during a session is the only reason to choose another screen.
    let retained = previous.as_ref().and_then(|old| {
        if monitors.is_empty() {
            Some(old.clone())
        } else {
            monitors
                .iter()
                .find(|item| same_monitor(item, old))
                .cloned()
        }
    });
    let monitor = if new_session { None } else { retained }
        .or_else(|| {
            preferred_point.and_then(|(x, y)| window.monitor_from_point(x, y).ok().flatten())
        })
        .or_else(|| foreground_monitor(window, &monitors))
        .or_else(|| cursor_monitor(window));
    state.0.lock().ok()?.monitor = monitor.clone();
    monitor
}

fn restore_overlay_geometry(app: &AppHandle, window: &tauri::WebviewWindow) -> Result<(), String> {
    let context = app.state::<FloatingContextState>();
    let active = context
        .0
        .lock()
        .map_err(|error| error.to_string())?
        .overlay_state
        .as_ref()
        .is_some_and(|state| state.state != "idle");
    if active {
        if let Some(monitor) = floating_monitor(app, window, false, None) {
            place_floating(window, &monitor, floating::Surface::Hud)?;
        }
    }
    Ok(())
}

fn move_floating(
    window: &tauri::WebviewWindow,
    geometry: floating::Geometry,
    scale: f64,
) -> tauri::Result<()> {
    let physical = PhysicalPosition::new(geometry.x, geometry.y);
    // AppKit converts physical positions using the window's current backing
    // scale. Pass the destination's points explicitly when crossing screens.
    #[cfg(target_os = "macos")]
    return window.set_position(physical.to_logical::<f64>(scale));
    #[cfg(not(target_os = "macos"))]
    {
        let _ = scale;
        window.set_position(physical)
    }
}

fn place_floating(
    window: &tauri::WebviewWindow,
    monitor: &tauri::Monitor,
    surface: floating::Surface,
) -> Result<(), String> {
    let to_area = |monitor: &tauri::Monitor| {
        let work = monitor.work_area();
        floating::WorkArea {
            x: work.position.x,
            y: work.position.y,
            width: work.size.width,
            height: work.size.height,
            scale: monitor.scale_factor(),
        }
    };
    let initial = to_area(monitor);
    move_floating(window, floating::geometry(initial, surface), initial.scale)
        .map_err(|error| error.to_string())?;
    // The OS can change the backing scale after the move. Use the fresh work
    // area when it confirms the destination. Hidden or asynchronously moved
    // windows can still report the previous screen, so retain the target then.
    let current = window.current_monitor().ok().flatten();
    let monitor = current
        .as_ref()
        .filter(|current| same_monitor(current, monitor))
        .unwrap_or(monitor);
    let area = to_area(monitor);
    let mut geometry = floating::geometry(area, surface);
    // Preserve the 1060×720 logical WebView content area when it fits. Native
    // borders are additional space; only shrink content when the total window
    // would exceed the target work area (e.g. a high-DPI laptop).
    let (width, height) = if matches!(surface, floating::Surface::Main) {
        let outer = window.outer_size().map_err(|e| e.to_string())?;
        let inner = window.inner_size().map_err(|e| e.to_string())?;
        let frame_width = outer.width.saturating_sub(inner.width);
        let frame_height = outer.height.saturating_sub(inner.height);
        geometry = floating::main_geometry(area, frame_width, frame_height);
        (
            geometry.width.saturating_sub(frame_width).max(1),
            geometry.height.saturating_sub(frame_height).max(1),
        )
    } else {
        (geometry.width, geometry.height)
    };
    let minimum = match surface {
        floating::Surface::Main => Some((640.0, 480.0)),
        floating::Surface::Card => Some((360.0, 320.0)),
        floating::Surface::Hud => None,
    };
    if let Some((min_width, min_height)) = minimum {
        let size = PhysicalSize::new(
            ((min_width * area.scale).round() as u32).min(width),
            ((min_height * area.scale).round() as u32).min(height),
        );
        #[cfg(target_os = "macos")]
        let size = size.to_logical::<f64>(area.scale);
        window
            .set_min_size(Some(size))
            .map_err(|error| error.to_string())?;
    }
    let size = PhysicalSize::new(width, height);
    #[cfg(target_os = "macos")]
    let size = size.to_logical::<f64>(area.scale);
    window.set_size(size).map_err(|error| error.to_string())?;
    move_floating(window, geometry, area.scale).map_err(|error| error.to_string())?;
    debug_log(&format!("floating: work={area:?} -> {geometry:?}"));
    Ok(())
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct AnswerCardData {
    question: String,
    answer: String,
    request_id: Option<String>,
    source_ref: Option<String>,
    kind: String,
    title: String,
    error: Option<String>,
    status: Option<String>,
    message: Option<String>,
    streaming: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    reference: Option<delivery::SelectionContext>,
}

/// 把配置里的字符串和插件回调拿到的 Shortcut 对比。
/// 直接比字符串不可靠：插件回传的格式未必与用户填写的大小写、顺序完全一致。
fn matches_shortcut(shortcut: &Shortcut, value: &str) -> bool {
    value
        .parse::<Shortcut>()
        .map(|parsed| &parsed == shortcut)
        .unwrap_or(false)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TranscribeRequest {
    audio_base64: String,
    filename: String,
    #[serde(default)]
    endpoint: String,
    #[serde(default)]
    model: String,
    provider: Option<String>,
    locale: Option<String>,
    #[serde(default)]
    hot_words: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TranscribeResponse {
    text: String,
    duration_ms: u128,
}

/// A task keeps the recognizer selection it started with, including during retries.
#[derive(Clone, Debug)]
pub(crate) struct AsrConfig {
    provider: AsrProvider,
    endpoint: String,
    model: String,
    locale: String,
    hot_words: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum AsrProvider {
    OpenAi,
    Apple,
    Local,
}

impl AsrConfig {
    pub(crate) fn new(
        endpoint: String,
        model: String,
        provider: Option<String>,
        locale: Option<String>,
    ) -> Result<Self, String> {
        let provider = match provider.as_deref().unwrap_or("openai") {
            "" | "openai" => AsrProvider::OpenAi,
            "local" => AsrProvider::Local,
            "apple" if cfg!(target_os = "macos") => AsrProvider::Apple,
            "apple" => return Err("Apple 系统语音识别仅支持 macOS 客户端".into()),
            _ => return Err("未知的语音识别服务，请重新选择".into()),
        };
        if provider == AsrProvider::OpenAi
            && (endpoint.trim().is_empty() || model.trim().is_empty())
        {
            return Err("请先填写语音服务地址与模型名称".into());
        }
        Ok(Self {
            provider,
            endpoint,
            model,
            locale: locale
                .filter(|value| !value.trim().is_empty())
                .unwrap_or_else(|| "zh-CN".into()),
            hot_words: Vec::new(),
        })
    }

    pub(crate) fn with_hot_words(mut self, words: Vec<String>) -> Self {
        let mut seen = std::collections::HashSet::new();
        self.hot_words = words
            .into_iter()
            .take(1000)
            .filter_map(|word| {
                let word = word.trim();
                if word.is_empty()
                    || word.chars().count() > 40
                    || word.chars().any(char::is_control)
                    || !seen.insert(word.to_lowercase())
                {
                    None
                } else {
                    Some(word.to_owned())
                }
            })
            .take(100)
            .collect();
        self
    }

    pub(crate) fn is_apple(&self) -> bool {
        self.provider == AsrProvider::Apple
    }

    pub(crate) fn is_local(&self) -> bool {
        self.provider == AsrProvider::Local
    }

    pub(crate) async fn prepare(&self) -> Result<(), String> {
        if self.is_apple() {
            require_apple_speech_ready(&apple_speech::status(self.locale.clone(), true).await?)?;
        } else if self.is_local() {
            local_asr::prepare(&self.model, &self.locale, &self.hot_words).await?;
        }
        Ok(())
    }
}

/// 只保存在本机历史中；不随音频或文字请求发送到模型服务。
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ActiveWindowContext {
    app: String,
    title: String,
}

#[cfg(target_os = "windows")]
fn active_window_context() -> Option<ActiveWindowContext> {
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        System::Threading::{
            OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
        },
        UI::WindowsAndMessaging::{
            GetForegroundWindow, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId,
        },
    };

    unsafe {
        let window = GetForegroundWindow();
        if window.is_null() {
            return None;
        }
        let title_len = GetWindowTextLengthW(window).max(0).min(160) as usize;
        let mut title_buf = vec![0u16; title_len + 1];
        let copied = GetWindowTextW(window, title_buf.as_mut_ptr(), title_buf.len() as i32);
        let title = String::from_utf16_lossy(&title_buf[..copied.max(0) as usize]);

        let mut pid = 0u32;
        GetWindowThreadProcessId(window, &mut pid);
        let mut app = String::new();
        if pid != 0 {
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if !process.is_null() {
                let mut path_buf = vec![0u16; 1024];
                let mut path_len = path_buf.len() as u32;
                if QueryFullProcessImageNameW(process, 0, path_buf.as_mut_ptr(), &mut path_len) != 0
                {
                    let path = String::from_utf16_lossy(&path_buf[..path_len as usize]);
                    let file = path.rsplit(['\\', '/']).next().unwrap_or("");
                    app = file.strip_suffix(".exe").unwrap_or(file).to_string();
                }
                CloseHandle(process);
            }
        }
        if app.is_empty() && title.is_empty() {
            None
        } else {
            Some(ActiveWindowContext { app, title })
        }
    }
}

#[cfg(target_os = "macos")]
fn active_window_context() -> Option<ActiveWindowContext> {
    use objc2::{class, msg_send, runtime::AnyObject};
    use std::ffi::{c_char, CStr};
    // Synchronous Tauri commands run on the UI thread. NSWorkspace supplies the
    // frontmost app without reading an accessibility field or a window title.
    unsafe {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        let frontmost: *mut AnyObject = msg_send![workspace, frontmostApplication];
        let bundle: *mut AnyObject = msg_send![frontmost, bundleIdentifier];
        let name: *mut AnyObject = msg_send![frontmost, localizedName];
        let label = if bundle.is_null() { name } else { bundle };
        if label.is_null() {
            return None;
        }
        let text: *const c_char = msg_send![label, UTF8String];
        if text.is_null() {
            return None;
        }
        Some(ActiveWindowContext {
            app: CStr::from_ptr(text).to_str().ok()?.to_owned(),
            title: String::new(),
        })
    }
}

#[tauri::command]
fn get_active_window_context() -> Option<ActiveWindowContext> {
    #[cfg(any(windows, target_os = "macos"))]
    {
        active_window_context()
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        None
    }
}

#[tauri::command]
fn get_answer_card(app: AppHandle) -> Option<AnswerCardData> {
    app.state::<AnswerCardState>().0.lock().ok()?.card.clone()
}

#[tauri::command]
fn show_answer_card(
    app: AppHandle,
    question: String,
    answer: String,
    request_id: Option<String>,
    source_ref: Option<String>,
    streaming: Option<bool>,
    kind: Option<String>,
    title: Option<String>,
    error: Option<String>,
    reference: Option<delivery::SelectionContext>,
) -> Result<(), String> {
    let card = AnswerCardData {
        question,
        answer,
        request_id,
        source_ref,
        kind: kind.unwrap_or_else(|| "ask".into()),
        title: title.unwrap_or_else(|| "提问".into()),
        error,
        status: None,
        message: None,
        streaming: streaming.unwrap_or(false),
        reference: reference.map(delivery::SelectionContext::normalized),
    };
    present_card(app, card)
}

#[tauri::command]
fn show_delivery_card(
    app: AppHandle,
    text: String,
    status: String,
    message: String,
    request_id: Option<String>,
    source_ref: Option<String>,
) -> Result<(), String> {
    present_card(
        app,
        AnswerCardData {
            question: String::new(),
            answer: text,
            request_id,
            source_ref,
            kind: "delivery".into(),
            title: "语音结果".into(),
            error: None,
            status: Some(status),
            message: Some(message),
            streaming: false,
            reference: None,
        },
    )
}

fn present_card(app: AppHandle, card: AnswerCardData) -> Result<(), String> {
    {
        let state = app.state::<AnswerCardState>();
        let mut current = state.0.lock().map_err(|error| error.to_string())?;
        if card.request_id.is_some() && current.closed_request_id == card.request_id {
            return Ok(());
        }
        current.card = Some(card.clone());
    }
    if let Some(window) = app.get_webview_window("answer") {
        let id = card
            .request_id
            .clone()
            .unwrap_or_else(|| card.question.clone());
        let state = app.state::<CardAnchorState>();
        let mut saved = state.0.lock().map_err(|e| e.to_string())?;
        if saved.as_ref().is_none_or(|(existing, _)| existing != &id) {
            let caret = delivery::caret();
            let mouse = window.cursor_position().ok();
            let point = caret
                .map(|r| (r.x as f64, r.y as f64))
                .or_else(|| mouse.map(|p| (p.x, p.y)));
            let monitor = point
                .and_then(|(x, y)| window.monitor_from_point(x, y).ok().flatten())
                .or_else(|| window.primary_monitor().ok().flatten());
            if let Some(monitor) = monitor {
                let work = monitor.work_area();
                *saved = Some((
                    id,
                    card_position::Anchor {
                        caret,
                        work: card_position::Rect {
                            x: work.position.x,
                            y: work.position.y,
                            width: work.size.width as i32,
                            height: work.size.height as i32,
                        },
                        scale: monitor.scale_factor(),
                    },
                ));
            }
        }
        if let Some((_, anchor)) = saved.as_ref() {
            let bounds = card_position::place(
                anchor,
                (floating::CARD_WIDTH * anchor.scale).round() as i32,
                (floating::CARD_HEIGHT * anchor.scale).round() as i32,
            );
            window
                .set_position(PhysicalPosition::new(bounds.x, bounds.y))
                .map_err(|error| error.to_string())?;
            window
                .set_size(tauri::PhysicalSize::new(
                    bounds.width as u32,
                    bounds.height as u32,
                ))
                .map_err(|e| e.to_string())?;
        }
        drop(saved);
        window.show().map_err(|error| error.to_string())?;
        window
            .emit("ask-answer", card)
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

#[tauri::command]
fn hide_answer_card(app: AppHandle, request_id: Option<String>) -> Result<(), String> {
    {
        let state = app.state::<AnswerCardState>();
        let mut current = state.0.lock().map_err(|error| error.to_string())?;
        if request_id.is_some()
            && current
                .card
                .as_ref()
                .and_then(|card| card.request_id.as_ref())
                != request_id.as_ref()
        {
            return Ok(());
        }
        current.closed_request_id = current.card.take().and_then(|card| card.request_id);
    }
    *app.state::<CardAnchorState>()
        .0
        .lock()
        .map_err(|e| e.to_string())? = None;
    if let Some(window) = app.get_webview_window("answer") {
        window.hide().map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn api_key() -> Result<String, String> {
    keyring::Entry::new(SERVICE_NAME, ACCOUNT_NAME)
        .map_err(|error| format!("无法打开系统凭据库：{error}"))?
        .get_password()
        .map_err(|_| "尚未保存 ASR API Key".to_string())
}

fn api_url(endpoint: &str, path: &str) -> String {
    let base = endpoint.trim().trim_end_matches('/');
    let suffix = path.trim_start_matches('/');
    if base.ends_with(&format!("/{suffix}")) {
        base.to_string()
    } else {
        format!("{base}/{suffix}")
    }
}

#[tauri::command]
fn save_api_key(key: String) -> Result<(), String> {
    if key.trim().is_empty() {
        return Ok(());
    }
    keyring::Entry::new(SERVICE_NAME, ACCOUNT_NAME)
        .map_err(|error| format!("无法打开系统凭据库：{error}"))?
        .set_password(key.trim())
        .map_err(|error| format!("保存 API Key 失败：{error}"))
}

const PROBE_RATE: u32 = 16_000;
const PROBE_SAMPLES: usize = PROBE_RATE as usize;
const PROBE_AMPLITUDE: f32 = 0.1;
const PROBE_TONE_HZ: f32 = 440.0;

/// 合成探针 WAV。复用 audio::wav_bytes，避免两套 RIFF 头各自漂移。
fn probe_wav() -> Result<Vec<u8>, String> {
    let samples: Vec<f32> = (0..PROBE_SAMPLES)
        .map(|index| {
            let phase =
                2.0 * std::f32::consts::PI * PROBE_TONE_HZ * index as f32 / PROBE_RATE as f32;
            PROBE_AMPLITUDE * phase.sin()
        })
        .collect();
    audio::wav_bytes(&samples)
}

#[tauri::command]
fn native_platform() -> &'static str {
    std::env::consts::OS
}

#[tauri::command]
async fn apple_speech_status(
    locale: String,
    request_authorization: Option<bool>,
) -> Result<apple_speech::AppleSpeechStatus, String> {
    apple_speech::status(locale, request_authorization.unwrap_or(false)).await
}

#[tauri::command]
async fn microphone_permission_status(
    request_authorization: Option<bool>,
) -> Result<&'static str, String> {
    apple_speech::microphone_authorization(request_authorization.unwrap_or(false)).await
}

fn require_apple_speech_ready(status: &apple_speech::AppleSpeechStatus) -> Result<(), String> {
    if !status.platform_supported {
        return Err("Apple 系统语音识别仅支持 macOS 客户端".into());
    }
    match status.authorization.as_str() {
        "authorized" => {}
        "denied" => {
            return Err(
                "语音识别权限已被拒绝，请在系统设置 → 隐私与安全性 → 语音识别中允许 WithType"
                    .into(),
            )
        }
        "restricted" => return Err("系统限制了语音识别权限，请检查设备管理或家长控制设置".into()),
        _ => return Err("尚未获得语音识别权限，请在系统授权窗口中允许 WithType".into()),
    }
    if !status.supports_on_device_recognition {
        return Err(format!(
            "当前设备或语言（{}）不支持本机语音识别，请更换语言或使用在线语音服务",
            status.locale
        ));
    }
    if !status.available {
        return Err("Apple 系统语音识别暂不可用，请检查系统听写语言资源后重试".into());
    }
    Ok(())
}

#[tauri::command]
async fn test_connection(
    endpoint: String,
    model: String,
    provider: Option<String>,
    locale: Option<String>,
) -> Result<(), String> {
    let config = AsrConfig::new(endpoint, model, provider, locale)?;
    if config.is_apple() {
        return config.prepare().await;
    }
    if config.is_local() {
        return local_asr::verify_ready(&config.model, &config.locale).await;
    }
    let AsrConfig {
        endpoint, model, ..
    } = config;
    // 通用转录服务不一定暴露 GET /models，所以用一次真实的 audio/transcriptions
    // 调用验证协议。载荷必须是有内容的音频：整段数字静音在该上游会被判成
    // 「没有解码出文字」而稳定返回 HTTP 500。
    let part = reqwest::multipart::Part::bytes(probe_wav()?)
        .file_name("connection-test.wav")
        .mime_str("audio/wav")
        .map_err(|error| format!("无法准备测试 WAV：{error}"))?;
    let form = reqwest::multipart::Form::new()
        .text("model", model)
        .part("file", part);
    let response = text_api::client()
        .post(api_url(&endpoint, "audio/transcriptions"))
        .bearer_auth(api_key()?)
        .multipart(form)
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .map_err(|error| format!("无法连接 语音服务：{error}"))?;

    let status = response.status();
    // 先把 body 读出来再判状态——response.json() 会消耗掉响应，
    // 出错时就再也拿不到服务端的说明了。
    let raw = response
        .text()
        .await
        .map_err(|_| "读取 语音服务响应失败".to_string())?;
    if !status.is_success() {
        return Err(format!(
            "语音服务返回 HTTP {status}：{}",
            text_api::excerpt(&raw)
        ));
    }
    let body: serde_json::Value =
        serde_json::from_str(&raw).map_err(|_| "语音服务响应不是有效 JSON".to_string())?;
    // 通过判定刻意保持宽松：空文字也算连接成功——上游对合法但无语音的音频
    // 就是返回 ""，收紧成「text 非空」会造成确定性假失败。
    if body.get("text").and_then(|value| value.as_str()).is_none()
        && body
            .pointer("/choices/0/message/content")
            .and_then(|value| value.as_str())
            .is_none()
    {
        return Err("语音服务响应缺少 text 字段".into());
    }
    Ok(())
}

#[tauri::command]
async fn transcribe_audio(request: TranscribeRequest) -> Result<TranscribeResponse, String> {
    let config = AsrConfig::new(
        request.endpoint,
        request.model,
        request.provider,
        request.locale,
    )?
    .with_hot_words(request.hot_words);
    let audio = STANDARD
        .decode(request.audio_base64)
        .map_err(|error| format!("录音数据无效：{error}"))?;
    transcribe_with_config(audio, request.filename, "audio/wav", config, None).await
}

pub(crate) async fn transcribe_with_config(
    audio: Vec<u8>,
    filename: String,
    mime: &str,
    config: AsrConfig,
    cancelled: Option<Arc<AtomicBool>>,
) -> Result<TranscribeResponse, String> {
    if cancelled
        .as_ref()
        .is_some_and(|flag| flag.load(Ordering::Relaxed))
    {
        return Err("录音已取消".into());
    }
    match config.provider {
        AsrProvider::Apple => {
            apple_speech::transcribe(audio, config.locale, &config.hot_words, cancelled).await
        }
        AsrProvider::Local => {
            local_asr::transcribe(audio, config.model, config.locale, &config.hot_words, cancelled)
                .await
        }
        AsrProvider::OpenAi => {
            transcribe_bytes_with_cancel(
                audio,
                filename,
                mime,
                config.endpoint,
                config.model,
                &config.hot_words,
                cancelled,
            )
            .await
        }
    }
}

async fn cancellable_request<T, F>(
    future: F,
    cancelled: Option<&Arc<AtomicBool>>,
    context: &str,
) -> Result<T, String>
where
    F: Future<Output = Result<T, reqwest::Error>>,
{
    let result = if let Some(flag) = cancelled {
        tokio::select! {
            value = future => value,
            _ = async {
                while !flag.load(Ordering::Relaxed) { tokio::time::sleep(Duration::from_millis(40)).await; }
            } => return Err("录音已取消".into()),
        }
    } else {
        future.await
    };
    result.map_err(|error| format!("{context}：{error}"))
}

fn asr_client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new())
    })
}

pub(crate) fn asr_hotwords_prompt(words: &[String]) -> Option<String> {
    let mut seen = std::collections::HashSet::new();
    let mut terms = Vec::new();
    let mut total_chars = 0usize;
    for raw in words {
        let word = raw.trim();
        if word.is_empty() {
            continue;
        }
        let lower = word.to_lowercase();
        if !seen.insert(lower) {
            continue;
        }
        let added = word.chars().count();
        let sep = if terms.is_empty() { 0 } else { 2 };
        if terms.len() >= 50 || total_chars + sep + added > 500 {
            break;
        }
        total_chars += sep + added;
        terms.push(word.to_string());
    }
    if terms.is_empty() {
        None
    } else {
        Some(terms.join(", "))
    }
}

pub(crate) async fn transcribe_bytes_with_cancel(
    audio: Vec<u8>,
    filename: String,
    mime: &str,
    endpoint: String,
    model: String,
    hot_words: &[String],
    cancelled: Option<Arc<AtomicBool>>,
) -> Result<TranscribeResponse, String> {
    let started = Instant::now();
    // Windows 采集线程和浏览器预览都交付真实的 PCM16 WAV。
    // 文件名、MIME 与字节格式必须一致。
    let part = reqwest::multipart::Part::bytes(audio)
        .file_name(filename)
        .mime_str(mime)
        .map_err(|error| format!("录音格式无效：{error}"))?;
    let mut form = reqwest::multipart::Form::new()
        .text("model", model)
        .part("file", part);
    if let Some(prompt) = asr_hotwords_prompt(hot_words) {
        form = form.text("prompt", prompt);
    }

    let response = cancellable_request(
        asr_client()
            .post(api_url(&endpoint, "audio/transcriptions"))
            .bearer_auth(api_key()?)
            .multipart(form)
            .timeout(Duration::from_secs(120))
            .send(),
        cancelled.as_ref(),
        "语音识别请求失败",
    )
    .await?;

    let status = response.status();
    if !status.is_success() {
        return Err(format!("ASR 服务返回 HTTP {status}"));
    }
    let body = cancellable_request(response.text(), cancelled.as_ref(), "读取识别结果失败").await?;
    let json: serde_json::Value =
        serde_json::from_str(&body).map_err(|error| format!("无法解析识别结果：{error}"))?;
    let text = json
        .get("text")
        .and_then(|value| value.as_str())
        .or_else(|| {
            json.pointer("/choices/0/message/content")
                .and_then(|value| value.as_str())
        })
        .unwrap_or_default()
        .trim()
        .to_string();
    if text.is_empty() {
        return Err("ASR 服务没有返回文字".into());
    }
    Ok(TranscribeResponse {
        text,
        duration_ms: started.elapsed().as_millis(),
    })
}

fn settings_path(app: &AppHandle) -> Result<PathBuf, String> {
    let directory = app
        .path()
        .app_config_dir()
        .map_err(|error| error.to_string())?;
    fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    Ok(directory.join("settings.json"))
}

#[tauri::command]
fn save_settings(app: AppHandle, settings: serde_json::Value) -> Result<(), String> {
    let phrase = quick_phrase_from_settings(&settings)?;
    correction_monitor::set_enabled(
        settings
            .get("autoLearn")
            .and_then(|v| v.as_bool())
            .unwrap_or(true),
    );
    let data = serde_json::to_vec_pretty(&settings).map_err(|error| error.to_string())?;
    skills::write_atomic(&settings_path(&app)?, &data)
        .map_err(|error| format!("保存设置失败：{error}"))?;
    *app.state::<QuickPhraseState>()
        .config
        .lock()
        .map_err(|error| error.to_string())? = phrase;
    Ok(())
}

#[tauri::command]
fn load_settings(app: AppHandle) -> Result<serde_json::Value, String> {
    let path = settings_path(&app)?;
    if !path.exists() {
        return Ok(serde_json::json!({}));
    }
    let data = fs::read(path).map_err(|error| error.to_string())?;
    serde_json::from_slice(&data).map_err(|error| error.to_string())
}

fn quick_phrase_from_settings(
    settings: &serde_json::Value,
) -> Result<quick_phrase::QuickPhrase, String> {
    quick_phrase::QuickPhrase::new(
        settings
            .get("phraseName")
            .and_then(|value| value.as_str())
            .unwrap_or(""),
        settings
            .get("phraseText")
            .and_then(|value| value.as_str())
            .unwrap_or(""),
    )
}

#[tauri::command]
fn get_phrase_shortcut_status(app: AppHandle) -> Result<serde_json::Value, String> {
    let shortcut = app
        .state::<ShortcutRegistry>()
        .0
        .lock()
        .map_err(|error| error.to_string())?
        .phrase
        .clone();
    let error = app
        .state::<QuickPhraseState>()
        .shortcut_error
        .lock()
        .map_err(|error| error.to_string())?
        .clone();
    Ok(serde_json::json!({ "shortcut": shortcut, "error": error }))
}

#[cfg(windows)]
fn wait_for_phrase_keys(target: isize) -> Result<(), String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
    };
    let started = Instant::now();
    loop {
        if foreground_window() as isize != target {
            return Err("输入焦点已改变，请在目标输入框重新按快捷键".into());
        }
        let held = [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN]
            .iter()
            .any(|key| unsafe { GetAsyncKeyState(*key as i32) < 0 });
        if !held {
            return Ok(());
        }
        if started.elapsed() > Duration::from_secs(3) {
            return Err("请松开组合键后重试".into());
        }
        std::thread::sleep(Duration::from_millis(15));
    }
}

fn insert_quick_phrase(app: &AppHandle) {
    let state = app.state::<QuickPhraseState>();
    if state.busy.swap(true, Ordering::SeqCst) {
        return;
    }
    let phrase = state
        .config
        .lock()
        .map(|value| value.clone())
        .map_err(|error| error.to_string());
    #[cfg(windows)]
    let target = foreground_window() as isize;
    let app = app.clone();
    std::thread::spawn(move || {
        let result = (|| -> Result<String, String> {
            let phrase = phrase?;
            phrase.ready()?;
            #[cfg(any(windows, target_os = "macos"))]
            {
                let id = format!("phrase-{:?}", Instant::now());
                delivery::capture_phrase(&id)?;
                #[cfg(windows)]
                wait_for_phrase_keys(target)?;
                correction_monitor::stop_learning_monitor();
                let result = delivery::deliver(phrase.text, id, true, app.clone(), false)?;
                if !matches!(result.status.as_str(), "inserted" | "sent") {
                    return Err(result.message);
                }
                if result.status == "sent" {
                    return Ok("已发送短语，请确认输入".into());
                }
                Ok(format!(
                    "已填入{}",
                    if phrase.name.is_empty() {
                        "快捷短语"
                    } else {
                        &phrase.name
                    }
                ))
            }
            #[cfg(not(any(windows, target_os = "macos")))]
            Err("快捷短语的全局输入需要 Windows 桌面版".into())
        })();
        let payload = match result {
            Ok(message) => serde_json::json!({ "ok": true, "message": message }),
            Err(message) => serde_json::json!({ "ok": false, "message": message }),
        };
        let _ = app.emit_to("main", "quick-phrase-result", payload);
        app.state::<QuickPhraseState>()
            .busy
            .store(false, Ordering::SeqCst);
    });
}

#[tauri::command]
async fn capture_input_target(
    app: AppHandle,
    session_id: String,
    input_token: Option<String>,
    include_selection: Option<bool>,
) -> Result<delivery::CaptureInfo, String> {
    background::require_task(&app, &session_id)?;
    tauri::async_runtime::spawn_blocking(move || {
        delivery::capture_target(&session_id, input_token, include_selection.unwrap_or(false))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn get_input_diagnostics(
    window: tauri::WebviewWindow,
) -> Result<Vec<delivery::Diagnostic>, String> {
    if window.label() != "main" {
        return Err("此窗口不能读取输入诊断".into());
    }
    Ok(delivery::diagnostics())
}

#[tauri::command]
async fn paste_text(
    app: AppHandle,
    text: String,
    learn: Option<bool>,
    session_id: Option<String>,
) -> Result<delivery::Delivery, String> {
    let id = session_id.unwrap_or_else(|| format!("manual-{:?}", Instant::now()));
    background::require_task(&app, &id)?;
    tauri::async_runtime::spawn_blocking(move || {
        delivery::deliver(text, id, true, app, learn == Some(true))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn copy_text(
    app: AppHandle,
    text: String,
    session_id: Option<String>,
) -> Result<delivery::Delivery, String> {
    let id = session_id.unwrap_or_else(|| format!("copy-{:?}", Instant::now()));
    tauri::async_runtime::spawn_blocking(move || delivery::deliver(text, id, false, app, false))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
fn cancel_paste(session_id: String) {
    delivery::cancel(&session_id);
}

fn is_single_modifier_value(value: &str) -> bool {
    canonical_single_modifier(value).is_some()
}

fn canonical_single_modifier(value: &str) -> Option<&'static str> {
    #[cfg(target_os = "macos")]
    {
        macos_hotkey::canonical_name(value)
    }
    #[cfg(windows)]
    {
        windows_hotkey::canonical_name(value)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = value;
        None
    }
}

fn shortcuts_equivalent(a: &str, b: &str) -> bool {
    if let (Some(ca), Some(cb)) = (canonical_single_modifier(a), canonical_single_modifier(b)) {
        return ca == cb;
    }
    a.parse::<Shortcut>()
        .ok()
        .zip(b.parse::<Shortcut>().ok())
        .map(|(pa, pb)| pa == pb)
        .unwrap_or_else(|| a.eq_ignore_ascii_case(b))
}

fn unregister_shortcut_binding(app: &AppHandle, kind: &str, value: &str) {
    if value.is_empty() {
        return;
    }
    if is_single_modifier_value(value) {
        #[cfg(target_os = "macos")]
        let _ = macos_hotkey::set_binding(app, kind, None);
        #[cfg(windows)]
        let _ = windows_hotkey::set_binding(app, kind, None);
        let _ = (app, kind);
    } else {
        let _ = app.global_shortcut().unregister(value);
    }
}

pub(crate) fn dispatch_shortcut_kind(app: &AppHandle, kind: &str) {
    match kind {
        "phrase" => insert_quick_phrase(app),
        "copy" => background::trigger(app, "copy-last-result"),
        "dictation" | "ask" | "action" => {
            background::trigger(app, format!("toggle-{kind}").as_str());
        }
        _ => {}
    }
}

/// 只替换目标键：
/// 先把新键注册成功，再注销旧键；新键注册失败时保持旧键不动并报错。
/// 这样用户改一个键失败，另一个键不会连带失效。
fn replace_shortcut(app: &AppHandle, kind: &str, value: &str) -> Result<(), String> {
    let trimmed = value.trim();
    if trimmed.is_empty() && kind != "phrase" {
        return Err("快捷键不能为空".into());
    }
    if trimmed.parse::<Shortcut>().ok() == "Escape".parse::<Shortcut>().ok() {
        return Err("Esc 用于取消当前任务，请选择其他快捷键".into());
    }
    let stored = canonical_single_modifier(trimmed)
        .map(str::to_string)
        .unwrap_or_else(|| trimmed.to_string());
    let manager = app.global_shortcut();
    let state = app.state::<ShortcutRegistry>();
    let mut registered = state.inner().0.lock().map_err(|error| error.to_string())?;

    let bindings = [
        ("dictation", registered.dictation.clone()),
        ("ask", registered.ask.clone()),
        ("action", registered.action.clone()),
        ("copy", registered.copy.clone()),
        ("phrase", registered.phrase.clone()),
    ];
    let old = bindings
        .iter()
        .find(|(entry, _)| *entry == kind)
        .ok_or("未知的快捷键类型")?
        .1
        .clone();
    let others = bindings
        .into_iter()
        .filter(|(entry, _)| *entry != kind)
        .map(|(_, key)| key);

    // 四个入口的组合键必须互不相同。
    for other in others.filter(|value| !value.is_empty()) {
        if shortcuts_equivalent(&other, &stored) {
            return Err("不同操作不能使用同一个快捷键".into());
        }
    }

    if old == stored {
        return Ok(());
    }

    if stored.is_empty() {
        unregister_shortcut_binding(app, kind, &old);
        registered.phrase.clear();
        *app.state::<QuickPhraseState>()
            .shortcut_error
            .lock()
            .map_err(|e| e.to_string())? = None;
        return Ok(());
    }

    if let Some(canonical) = canonical_single_modifier(&stored) {
        #[cfg(target_os = "macos")]
        macos_hotkey::set_binding(app, kind, Some(canonical))?;
        #[cfg(windows)]
        windows_hotkey::set_binding(app, kind, Some(canonical))?;
        #[cfg(not(any(windows, target_os = "macos")))]
        let _ = canonical;
    } else {
        manager
            .register(stored.as_str())
            .map_err(|error| format!("快捷键「{stored}」不可用：{error}"))?;
    }

    // 新键已经生效，这时才动旧键；旧键注销失败不影响结果，只是留下一个多余绑定。
    if !old.is_empty() && !shortcuts_equivalent(&old, &stored) {
        if is_single_modifier_value(&old) && !is_single_modifier_value(&stored) {
            unregister_shortcut_binding(app, kind, &old);
        } else if !is_single_modifier_value(&old) {
            let _ = manager.unregister(old.as_str());
        }
    }

    match kind {
        "dictation" => registered.dictation = stored,
        "ask" => registered.ask = stored,
        "action" => registered.action = stored,
        "copy" => registered.copy = stored,
        "phrase" => {
            registered.phrase = stored;
            *app.state::<QuickPhraseState>()
                .shortcut_error
                .lock()
                .map_err(|e| e.to_string())? = None;
        }
        _ => unreachable!(),
    }
    Ok(())
}

#[tauri::command]
fn set_shortcut(app: AppHandle, key: String, value: String) -> Result<(), String> {
    replace_shortcut(&app, &key, &value)
}

#[tauri::command]
fn set_shortcut_capture_active(app: AppHandle, active: bool) {
    app.state::<ShortcutCaptureState>()
        .0
        .store(active, Ordering::SeqCst);
}

#[tauri::command]
fn set_interaction_active(app: AppHandle, active: bool, waiting: Option<bool>) -> Result<(), String> {
    let state = app.state::<InteractionActiveState>();
    let previous = state.can_cancel();
    let was_capturing = state.capturing.swap(active, Ordering::SeqCst);
    if active && !was_capturing {
        audio::interrupt_mic_test(&app);
    }
    state.waiting.store(waiting.unwrap_or(false), Ordering::SeqCst);
    let can_cancel = state.can_cancel();
    if previous == can_cancel {
        return Ok(());
    }
    if can_cancel {
        if let Err(error) = app.global_shortcut().register("Escape") {
            state.capturing.store(false, Ordering::SeqCst);
            state.waiting.store(false, Ordering::SeqCst);
            return Err(error.to_string());
        }
        Ok(())
    } else {
        app.global_shortcut()
            .unregister("Escape")
            .map_err(|e| e.to_string())
    }
}

/// 启动时按保存的配置一次性注册四个键。
///
/// 刻意不再用 unregister_all()：它会连「上一个键」之后用户手工加的其它绑定一起抹掉，
/// 而且失败时无法区分是哪一个键的问题。
fn available_copy_shortcut(configured: &str, occupied: &[&str]) -> String {
    let available = |candidate: &str| {
        !occupied
            .iter()
            .filter(|other| !other.is_empty())
            .any(|other| {
                other
                    .parse::<Shortcut>()
                    .ok()
                    .zip(candidate.parse::<Shortcut>().ok())
                    .is_some_and(|(a, b)| a == b)
            })
    };
    if available(configured) {
        return configured.to_string();
    }
    [
        DEFAULT_COPY_SHORTCUT,
        "Ctrl+Alt+Shift+V",
        "Ctrl+Alt+Shift+C",
        "Ctrl+Alt+Shift+F12",
    ]
    .into_iter()
    .find(|candidate| available(candidate))
    .unwrap_or(DEFAULT_COPY_SHORTCUT)
    .to_string()
}

fn register_shortcuts(
    app: &AppHandle,
    dictation: &str,
    ask: &str,
    action: &str,
    copy: &str,
) -> Vec<String> {
    let mut notices = Vec::new();
    let saved = load_settings(app.clone()).unwrap_or_default();
    let phrase = settings_field(&saved, "phraseShortcut", "");
    let copy = available_copy_shortcut(copy, &[dictation, ask, action, &phrase]);
    for (kind, configured, default) in [
        ("dictation", dictation, DEFAULT_DICTATION_SHORTCUT),
        ("ask", ask, DEFAULT_ASK_SHORTCUT),
        ("action", action, DEFAULT_ACTION_SHORTCUT),
        ("copy", copy.as_str(), copy.as_str()),
    ] {
        if let Err(error) = replace_shortcut(app, kind, configured) {
            notices.push(error);
            let _ = replace_shortcut(app, kind, default);
        }
    }
    if let Err(error) = replace_shortcut(app, "phrase", &phrase) {
        let message = format!("快捷短语未能绑定：{error}。请在快捷键页重新设置，内容已保留。");
        if let Ok(mut status) = app.state::<QuickPhraseState>().shortcut_error.lock() {
            *status = Some(message.clone());
        }
        notices.push(message);
    }
    notices
}

fn refresh_shortcuts(app: &AppHandle) -> Vec<String> {
    let old = app
        .state::<ShortcutRegistry>()
        .0
        .lock()
        .map(|mut registered| {
            let old = registered.clone();
            *registered = RegisteredShortcuts::default();
            old
        })
        .unwrap_or_default();
    for (kind, value) in [
        ("dictation", &old.dictation),
        ("ask", &old.ask),
        ("action", &old.action),
        ("copy", &old.copy),
        ("phrase", &old.phrase),
    ] {
        unregister_shortcut_binding(app, kind, value);
    }
    let saved = load_settings(app.clone()).unwrap_or_default();
    let notices = register_shortcuts(
        app,
        &settings_field(&saved, "shortcut", DEFAULT_DICTATION_SHORTCUT),
        &settings_field(&saved, "askShortcut", DEFAULT_ASK_SHORTCUT),
        &settings_field(&saved, "actionShortcut", DEFAULT_ACTION_SHORTCUT),
        &settings_field(&saved, "copyShortcut", DEFAULT_COPY_SHORTCUT),
    );
    if !notices.is_empty() {
        let _ = app.emit("shortcut-register-failed", &notices);
    }
    notices
}

/// 悬浮窗状态。只发状态串不够用：用户需要一眼分清这次是普通口述还是语音命令，
/// 以及「正在识别」「正在整理文字」「正在生成内容」这三件不同的事。
#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct OverlayState {
    state: String,
    intent: String,
    phase: String,
    countdown: Option<u32>,
    revision: u64,
}

#[tauri::command]
fn get_overlay_state(app: AppHandle) -> Result<OverlayState, String> {
    let context = app.state::<FloatingContextState>();
    let context = context.0.lock().map_err(|e| e.to_string())?;
    Ok(context
        .overlay_state
        .clone()
        .unwrap_or_else(|| OverlayState {
            state: "idle".into(),
            ..Default::default()
        }))
}

#[tauri::command]
fn dismiss_overlay(app: AppHandle, revision: u64) -> Result<(), String> {
    let context = app.state::<FloatingContextState>();
    let mut context = context.0.lock().map_err(|error| error.to_string())?;
    let terminal = context
        .overlay_state
        .as_ref()
        .is_some_and(|state| state.state != "idle");
    if let Some(idle) = context.dismiss_overlay(revision) {
        if let Some(window) = app.get_webview_window("overlay") {
            if terminal {
                window
                    .emit("dictation-state", idle)
                    .map_err(|error| error.to_string())?;
            }
            #[cfg(windows)]
            overlay_windows::hide(window.hwnd().map_err(|error| error.to_string())?.0 as isize)?;
            #[cfg(not(windows))]
            window.hide().map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}

#[tauri::command]
fn set_overlay_state(
    app: AppHandle,
    state: String,
    intent: Option<String>,
    phase: Option<String>,
    countdown: Option<u32>,
    input_token: Option<String>,
) -> Result<(), String> {
    let mut payload = OverlayState {
        state: state.clone(),
        intent: intent.unwrap_or_default(),
        phase: phase.unwrap_or_default(),
        countdown,
        revision: 0,
    };
    let (new_session, preferred_point) = {
        let context = app.state::<FloatingContextState>();
        let mut context = context.0.lock().map_err(|e| e.to_string())?;
        if state == "learned" && !context.can_show_learning() {
            return Ok(());
        }
        if state == "idle" && context.overlay_state.as_ref().is_some_and(|current| current.state == "learned") {
            return Ok(());
        }
        let fresh = context.overlay_state.as_ref().is_none_or(|previous| {
            previous.state == "idle" || (state == "recording" && previous.state != "recording")
        });
        payload.revision = context
            .overlay_state
            .as_ref()
            .map_or(1, |previous| previous.revision + 1);
        context.overlay_state = Some(payload.clone());
        let preferred_point = if fresh && state == "recording"
            && context.primed_monitor.as_ref().is_some_and(|(token, _)| Some(token) == input_token.as_ref())
        {
            context.primed_monitor.take().map(|(_, point)| point)
        } else {
            None
        };
        (fresh, preferred_point)
    };
    if let Some(window) = app.get_webview_window("overlay") {
        if state != "idle" {
            if let Some(monitor) = floating_monitor(&app, &window, new_session, preferred_point) {
                place_floating(&window, &monitor, floating::Surface::Hud)?;
            }
            window
                .set_always_on_top(true)
                .map_err(|error| error.to_string())?;
        }
        let context = app.state::<FloatingContextState>();
        let context = context.0.lock().map_err(|error| error.to_string())?;
        if context
            .overlay_state
            .as_ref()
            .is_none_or(|current| current.revision != payload.revision)
        {
            return Ok(());
        }
        window
            .emit("dictation-state", payload)
            .map_err(|error| error.to_string())?;
        if state == "idle" {
            #[cfg(windows)]
            overlay_windows::hide(window.hwnd().map_err(|error| error.to_string())?.0 as isize)?;
            #[cfg(not(windows))]
            window.hide().map_err(|error| error.to_string())?;
        } else {
            #[cfg(windows)]
            overlay_windows::show(window.hwnd().map_err(|e| e.to_string())?.0 as isize)?;
            #[cfg(not(windows))]
            window.unminimize().map_err(|error| error.to_string())?;
            #[cfg(not(windows))]
            window.show().map_err(|error| error.to_string())?;
        }
    } else if state != "idle" {
        return Err("录音浮窗已关闭，请从托盘恢复语音输入".into());
    }
    Ok(())
}

fn should_play_main_entrance(visible: Option<bool>, minimized: Option<bool>) -> bool {
    !visible.unwrap_or(true) || minimized.unwrap_or(false)
}

fn show_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let entering =
            should_play_main_entrance(window.is_visible().ok(), window.is_minimized().ok());
        let _ = window.show();
        let _ = window.unminimize();
        if entering {
            let _ = window.emit("main-window-opening", ());
        }
        let _ = window.set_focus();
    }
}

/// 读取配置里的一个字符串字段。启动阶段要用它决定注册哪两个快捷键，
/// 所以不经过 load_settings 命令，直接读文件。
fn settings_field(settings: &serde_json::Value, key: &str, fallback: &str) -> String {
    settings
        .get(key)
        .and_then(|value| value.as_str())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(fallback)
        .to_string()
}

pub fn run() {
    tauri::Builder::default()
        .manage(ShortcutRegistry::default())
        .manage(ShortcutCaptureState::default())
        .manage(InteractionActiveState::default())
        .manage(QuickPhraseState::default())
        .manage(FloatingContextState::default())
        .manage(AnswerCardState::default())
        .manage(withpin::HistoryTarget::default())
        .manage(CardAnchorState::default())
        .manage(background::Supervisor::default())
        .plugin(tauri_plugin_single_instance::init(|app, args, _| {
            #[cfg(windows)]
            if withpin::receive_history_args(app, &args) {
                show_main(app);
                return;
            }
            let saved = load_settings(app.clone()).unwrap_or_default();
            if !startup::should_launch_silently(&args, &saved) {
                show_main(app);
            }
        }))
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, shortcut, event| {
                    // 必须按「按下的到底是哪个键」分流：三个入口共用一条
                    // toggle-recording 会让用户分不清这次是输入还是命令。
                    if matches_shortcut(shortcut, "Escape") {
                        if event.state() == ShortcutState::Pressed
                            && app
                                .state::<InteractionActiveState>()
                                .can_cancel()
                            && !app.state::<ShortcutCaptureState>().0.load(Ordering::SeqCst)
                        {
                            background::trigger(app, "cancel-recording");
                        }
                        return;
                    }
                    let registered = app.state::<ShortcutRegistry>();
                    let (dictation, ask, action, copy, phrase) = match registered.inner().0.lock() {
                        Ok(state) => (
                            state.dictation.clone(),
                            state.ask.clone(),
                            state.action.clone(),
                            state.copy.clone(),
                            state.phrase.clone(),
                        ),
                        Err(_) => (
                            String::new(),
                            String::new(),
                            String::new(),
                            String::new(),
                            String::new(),
                        ),
                    };
                    if app.state::<ShortcutCaptureState>().0.load(Ordering::SeqCst) {
                        if event.state() != ShortcutState::Pressed {
                            return;
                        }
                        let kind = if matches_shortcut(shortcut, &dictation) {
                            "dictation"
                        } else if matches_shortcut(shortcut, &ask) {
                            "ask"
                        } else if matches_shortcut(shortcut, &copy) {
                            "copy"
                        } else if matches_shortcut(shortcut, &phrase) {
                            "phrase"
                        } else {
                            "action"
                        };
                        let _ = app.emit("shortcut-capture-pressed", kind);
                        return;
                    }
                    if !phrase.is_empty() && matches_shortcut(shortcut, &phrase) {
                        if event.state() == ShortcutState::Pressed {
                            dispatch_shortcut_kind(app, "phrase");
                        }
                        return;
                    }
                    if !copy.is_empty() && matches_shortcut(shortcut, &copy) {
                        if event.state() == ShortcutState::Pressed {
                            dispatch_shortcut_kind(app, "copy");
                        }
                        return;
                    }
                    let kind = if !ask.is_empty() && matches_shortcut(shortcut, &ask) {
                        Some("ask")
                    } else if !action.is_empty() && matches_shortcut(shortcut, &action) {
                        Some("action")
                    } else if !dictation.is_empty() && matches_shortcut(shortcut, &dictation) {
                        Some("dictation")
                    } else {
                        None
                    };
                    if let Some(kind) = kind {
                        if event.state() == ShortcutState::Pressed {
                            dispatch_shortcut_kind(app, kind);
                        }
                    }
                })
                .build(),
        )
        .on_page_load(|webview, payload| {
            if webview.label() == "main"
                && payload.event() == tauri::webview::PageLoadEvent::Started
            {
                background::page_loading(webview.app_handle());
            }
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                match window.label() {
                    "main" => {
                        api.prevent_close();
                        audio::interrupt_mic_test(window.app_handle());
                        let _ = window.hide();
                    }
                    "answer" => {
                        api.prevent_close();
                        let _ = window.emit("answer-window-close", ());
                        let _ = hide_answer_card(window.app_handle().clone(), None);
                    }
                    "overlay" => {
                        api.prevent_close();
                        background::trigger(window.app_handle(), "cancel-recording");
                    }
                    _ => {}
                }
            }
        })
        .setup(|app| {
            let handle = app.handle().clone();
            let saved = load_settings(handle.clone()).unwrap_or(serde_json::json!({}));
            #[cfg(windows)]
            if let Err(error) = startup::migrate_existing() {
                eprintln!("WithType startup: {error}");
            }
            let args = std::env::args().collect::<Vec<_>>();
            #[cfg(windows)]
            if let Err(error) = withpin::register_history_protocol() {
                eprintln!("WithType history protocol: {error}");
            }
            #[cfg(windows)]
            let history_launch = withpin::receive_history_args(&handle, &args);
            #[cfg(not(windows))]
            let history_launch = false;
            if history_launch || !startup::should_launch_silently(&args, &saved) {
                show_main(&handle);
            }
            correction_monitor::set_enabled(
                saved
                    .get("autoLearn")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true),
            );
            if let Ok(phrase) = quick_phrase_from_settings(&saved) {
                *handle
                    .state::<QuickPhraseState>()
                    .config
                    .lock()
                    .map_err(|e| std::io::Error::other(e.to_string()))? = phrase;
            }
            let dictation = settings_field(&saved, "shortcut", DEFAULT_DICTATION_SHORTCUT);
            let ask = settings_field(&saved, "askShortcut", DEFAULT_ASK_SHORTCUT);
            let legacy_command = settings_field(&saved, "commandShortcut", DEFAULT_ACTION_SHORTCUT);
            let mut action = settings_field(&saved, "actionShortcut", &legacy_command);
            if saved.get("actionShortcut").is_none() && (action == ask || action == dictation) {
                action = DEFAULT_ACTION_SHORTCUT.to_string();
            }
            let copy = settings_field(&saved, "copyShortcut", DEFAULT_COPY_SHORTCUT);
            let notices = register_shortcuts(&handle, &dictation, &ask, &action, &copy);
            if !notices.is_empty() {
                background::note(&handle, notices.join("；"));
                // 交给前端在启动后提示；这里不能直接弹窗，启动阶段还没有界面。
                let _ = handle.emit("shortcut-register-failed", notices);
            }

            if let Some(main) = app.get_webview_window("main") {
                main.set_zoom(1.0)?;
                if let Some(monitor) = main.current_monitor()? {
                    place_floating(&main, &monitor, floating::Surface::Main)?;
                }
            }
            if let Some(overlay) = app.get_webview_window("overlay") {
                overlay.set_focusable(false)?;
                #[cfg(windows)]
                overlay_windows::configure(overlay.hwnd()?.0 as isize)?;
                overlay.set_zoom(1.0)?;
            }
            if let Some(answer) = app.get_webview_window("answer") {
                answer.set_zoom(1.0)?;
            }
            if let Ok(icon) = app_icon() {
                for (_, window) in app.webview_windows() {
                    let _ = window.set_icon(icon.clone());
                }
            }

            let record = MenuItemBuilder::with_id("record", "开始 / 结束语音输入").build(app)?;
            let ask_item = MenuItemBuilder::with_id("ask", "随便问").build(app)?;
            let action_item = MenuItemBuilder::with_id("action", "第三个快捷操作").build(app)?;
            let settings = MenuItemBuilder::with_id("settings", "打开设置").build(app)?;
            let copy_last = MenuItemBuilder::with_id("copy-last", "复制上次完成结果").build(app)?;
            let cancel = MenuItemBuilder::with_id("cancel", "取消当前录音 / 处理").build(app)?;
            let recover = MenuItemBuilder::with_id("recover", "恢复语音输入").build(app)?;
            let quit = MenuItemBuilder::with_id("quit", "退出 WithType").build(app)?;
            let menu = MenuBuilder::new(app)
                .item(&record)
                .item(&ask_item)
                .item(&action_item)
                .item(&copy_last)
                .separator()
                .item(&settings)
                .item(&cancel)
                .item(&recover)
                .separator()
                .item(&quit)
                .build()?;

            let mut tray = TrayIconBuilder::with_id("withtype")
                .tooltip("WithType")
                .menu(&menu)
                .show_menu_on_left_click(true)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "record" => {
                        background::trigger(app, "toggle-dictation");
                    }
                    "ask" => {
                        background::trigger(app, "toggle-ask");
                    }
                    "action" => {
                        background::trigger(app, "toggle-action");
                    }
                    "settings" => show_main(app),
                    "copy-last" => {
                        background::trigger(app, "copy-last-result");
                    }
                    "cancel" => {
                        background::trigger(app, "cancel-recording");
                    }
                    "recover" => background::recover(app, true),
                    "quit" => {
                        background::stop(app);
                        app.exit(0);
                    }
                    _ => {}
                });
            #[cfg(target_os = "macos")]
            {
                tray = tray.icon(menu_bar_icon()).icon_as_template(true);
            }
            #[cfg(not(target_os = "macos"))]
            if let Ok(icon) = app_icon() {
                tray = tray.icon(icon.clone());
            }
            tray.build(app)?;
            if let Ok(data_dir) = handle.path().app_data_dir() {
                local_asr::init_models_root(data_dir.join("models"));
            }
            background::start(&handle);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            withpin::withpin_enabled,
            withpin::withpin_status,
            withpin::withpin_connection,
            withpin::withpin_create,
            withpin::withpin_open,
            withpin::withpin_take_history_target,
            background::get_voice_controller,
            background::voice_controller_ready,
            background::voice_controller_pong,
            background::voice_controller_unavailable,
            background::voice_controller_dialog,
            background::claim_voice_action,
            background::track_voice_task,
            background::finish_voice_task,
            background::request_voice_action,
            background::recover_voice_controller,
            audio::list_audio_devices,
            audio::start_mic_test,
            audio::stop_mic_test,
            audio::cancel_mic_test,
            audio::list_recoverable_audio,
            audio::start_audio_session,
            audio::stop_audio_session,
            audio::cancel_audio_session,
            audio::release_native_audio,
            audio::retain_native_audio,
            audio::cleanup_history_audio,
            history::load_history,
            history::save_history,
            history::export_history,
            audio::transcribe_native_audio,
            startup::get_launch_at_login,
            startup::set_launch_at_login,
            correction_monitor::stop_learning_monitor,
            correction_monitor::get_vocabulary_learning_capability,
            open_accessibility_settings,
            open_macos_privacy_settings,
            microphone_permission_status,
            vocabulary::load_vocabulary,
            vocabulary::save_vocabulary,
            vocabulary::export_vocabulary_csv,
            save_api_key,
            native_platform,
            apple_speech_status,
            local_asr::local_asr_status,
            local_asr::download_local_asr_model,
            local_asr::cancel_local_asr_download,
            local_asr::delete_local_asr_model,
            test_connection,
            transcribe_audio,
            save_settings,
            load_settings,
            get_active_window_context,
            get_answer_card,
            show_answer_card,
            show_delivery_card,
            hide_answer_card,
            paste_text,
            copy_text,
            capture_input_target,
            get_input_diagnostics,
            cancel_paste,
            set_shortcut,
            set_shortcut_capture_active,
            set_interaction_active,
            get_phrase_shortcut_status,
            set_overlay_state,
            get_overlay_state,
            dismiss_overlay,
            text_api::save_text_api_key,
            text_api::test_text_connection,
            text_api::process_text,
            text_api::stream_answer,
            text_api::stream_text,
            text_api::cancel_text_request,
            skills::load_custom_skills,
            skills::save_custom_skills,
        ])
        .build(tauri::generate_context!())
        .expect("failed to build WithType")
        .run(|app, event| {
            match event {
                #[cfg(target_os = "macos")]
                tauri::RunEvent::Reopen {
                    has_visible_windows: false,
                    ..
                } => show_main(app),
                #[cfg(target_os = "macos")]
                tauri::RunEvent::Opened { urls } => {
                    if withpin::receive_history_target(app, &urls) {
                        show_main(app);
                    }
                }
                // Recovery temporarily destroys every webview. Keep native tray ownership alive.
                tauri::RunEvent::ExitRequested {
                    code: None, api, ..
                } if background::is_running(app) => api.prevent_exit(),
                tauri::RunEvent::ExitRequested { .. } | tauri::RunEvent::Exit => {
                    background::stop(app)
                }
                _ => {}
            }
        });
}

#[cfg(test)]
mod overlay_tests {
    use super::{FloatingContext, OverlayState};

    #[test]
    fn only_current_terminal_feedback_can_be_dismissed() {
        for state in ["done", "error", "learned"] {
            let mut context = FloatingContext {
                overlay_state: Some(OverlayState {
                    state: state.into(),
                    revision: 2,
                    ..Default::default()
                }),
                ..Default::default()
            };
            assert!(context.dismiss_overlay(1).is_none());
            assert_eq!(context.overlay_state.as_ref().unwrap().state, state);
            let idle = context.dismiss_overlay(2).unwrap();
            assert_eq!(idle.state, "idle");
            assert_eq!(idle.revision, 3);
            assert!(context.dismiss_overlay(2).is_none());
        }
    }

    #[test]
    fn delayed_feedback_cannot_dismiss_active_recording_or_processing() {
        for state in ["recording", "processing", "pending", "error"] {
            let mut context = FloatingContext {
                overlay_state: Some(OverlayState {
                    state: state.into(),
                    revision: 2,
                    ..Default::default()
                }),
                ..Default::default()
            };
            assert!(!context.can_show_learning());
            if state != "error" {
                assert!(context.dismiss_overlay(2).is_none());
            }
            assert_eq!(context.overlay_state.as_ref().unwrap().state, state);
        }
    }

    #[test]
    fn idle_visibility_cleanup_does_not_emit_another_state_revision() {
        let mut context = FloatingContext {
            overlay_state: Some(OverlayState {
                state: "idle".into(),
                revision: 2,
                ..Default::default()
            }),
            ..Default::default()
        };
        assert_eq!(context.dismiss_overlay(2).unwrap().revision, 2);
        assert_eq!(context.dismiss_overlay(2).unwrap().revision, 2);
    }
}

#[cfg(test)]
mod entrance_tests {
    use super::should_play_main_entrance;

    #[test]
    fn only_hidden_or_minimized_main_windows_replay_the_entrance() {
        assert!(should_play_main_entrance(Some(false), Some(false)));
        assert!(should_play_main_entrance(Some(false), Some(true)));
        assert!(should_play_main_entrance(Some(true), Some(true)));
        assert!(!should_play_main_entrance(Some(true), Some(false)));
    }

    #[test]
    fn unknown_window_state_does_not_spuriously_replay() {
        assert!(!should_play_main_entrance(None, None));
        assert!(!should_play_main_entrance(Some(true), None));
        assert!(!should_play_main_entrance(None, Some(false)));
        assert!(should_play_main_entrance(Some(false), None));
        assert!(should_play_main_entrance(None, Some(true)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_asr_requests_keep_the_openai_provider() {
        let request: TranscribeRequest = serde_json::from_value(serde_json::json!({
            "audioBase64": "", "filename": "test.wav", "endpoint": "https://asr.example/v1", "model": "test"
        })).unwrap();
        let config = AsrConfig::new(
            request.endpoint,
            request.model,
            request.provider,
            request.locale,
        )
        .unwrap();
        assert!(!config.is_apple());
        assert_eq!(config.locale, "zh-CN");
        assert!(AsrConfig::new(String::new(), "test".into(), None, None).is_err());
        assert!(
            AsrConfig::new("https://asr.example/v1".into(), String::new(), None, None).is_err()
        );
    }

    #[test]
    fn apple_requests_need_no_remote_credentials_and_unknown_providers_fail_closed() {
        let request: TranscribeRequest = serde_json::from_value(serde_json::json!({
            "audioBase64": "", "filename": "test.wav", "provider": "apple", "locale": "en-US"
        }))
        .unwrap();
        let config = AsrConfig::new(
            request.endpoint,
            request.model,
            request.provider,
            request.locale,
        );
        if cfg!(target_os = "macos") {
            let config = config.unwrap();
            assert!(config.is_apple());
            assert_eq!(config.locale, "en-US");
            assert!(config.endpoint.is_empty() && config.model.is_empty());
        } else {
            assert!(config.unwrap_err().contains("macOS"));
        }
        assert!(AsrConfig::new(
            "https://asr.example/v1".into(),
            "test".into(),
            Some("other".into()),
            None
        )
        .is_err());
    }

    #[test]
    fn asr_hotwords_prompt_dedups_and_caps_terms() {
        assert_eq!(asr_hotwords_prompt(&[]), None);
        assert_eq!(asr_hotwords_prompt(&["  ".into(), "".into()]), None);
        let words = vec![
            " Claude ".into(),
            "claude".into(),
            "ChatGPT".into(),
            "Typeless".into(),
        ];
        assert_eq!(
            asr_hotwords_prompt(&words).as_deref(),
            Some("Claude, ChatGPT, Typeless")
        );
        let many: Vec<String> = (0..60).map(|i| format!("Term{i:02}")).collect();
        let capped = asr_hotwords_prompt(&many).unwrap();
        assert!(capped.chars().count() <= 500);
        assert!(capped.split(", ").count() <= 50);
    }

    #[tokio::test]
    async fn cancelled_transcription_does_not_reach_a_service() {
        let config =
            AsrConfig::new("https://asr.example/v1".into(), "test".into(), None, None).unwrap();
        let result = transcribe_with_config(
            Vec::new(),
            "test.wav".into(),
            "audio/wav",
            config,
            Some(Arc::new(AtomicBool::new(true))),
        )
        .await;
        assert_eq!(result.unwrap_err(), "录音已取消");
    }

    /// 这条断言守着两件事：图标别退化成 16×16（模糊的根因），
    /// 以及本机 DLP 加密 .png 之后，内嵌的 .ico 仍是可解码的真字节。
    #[test]
    fn app_icon_decodes_to_the_largest_frame() {
        let icon = app_icon().expect("内嵌的 icons/ink-v3/icon.ico 应能解码");
        assert_eq!((icon.width(), icon.height()), (256, 256));
        assert_eq!(icon.rgba().len(), 256 * 256 * 4);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn menu_bar_icon_is_a_transparent_three_dot_template() {
        let icon = menu_bar_icon();
        assert_eq!((icon.width(), icon.height()), (32, 32));
        let alpha = |x: usize, y: usize| icon.rgba()[(y * 32 + x) * 4 + 3];
        assert_eq!(alpha(0, 0), 0);
        assert_eq!(alpha(31, 31), 0);
        assert_eq!(alpha(17, 10), 255);
        assert_eq!(alpha(8, 20), 255);
        assert_eq!(alpha(24, 21), 255);
        assert!(icon
            .rgba()
            .chunks_exact(4)
            .all(|pixel| pixel[..3] == [0, 0, 0]));
    }

    /// 探针必须是「有内容但短」的音频：形状对得上（1 秒 16 kHz 单声道 PCM16），
    /// 而且不是整段数字静音——那正是此前稳定打出 500 的输入。
    #[test]
    fn probe_wav_is_a_real_tone_not_digital_silence() {
        let bytes = probe_wav().expect("探针 WAV 应能合成");
        assert_eq!(bytes.len(), 44 + PROBE_SAMPLES * 2);
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(&bytes[22..24], &1u16.to_le_bytes()); // 单声道
        assert_eq!(&bytes[24..28], &PROBE_RATE.to_le_bytes());
        assert_eq!(&bytes[34..36], &16u16.to_le_bytes()); // 位深
        assert!(
            bytes[44..].iter().any(|byte| *byte != 0),
            "探针不能是数字静音"
        );

        let samples: Vec<f32> = bytes[44..]
            .chunks_exact(2)
            .map(|pair| i16::from_le_bytes([pair[0], pair[1]]) as f32 / i16::MAX as f32)
            .collect();
        assert!(!audio::is_silent(&samples), "探针要能通过本地静音判定");
        let peak = samples.iter().fold(0.0f32, |acc, v| acc.max(v.abs()));
        assert!(
            peak > 0.09 && peak < 0.11,
            "峰值应贴近 PROBE_AMPLITUDE，实测 {peak}"
        );
    }
}

#[cfg(test)]
mod recovered_shortcut_tests {
    use super::available_copy_shortcut;
    #[test]
    fn copy_default_does_not_displace_an_existing_phrase_binding() {
        assert_eq!(
            available_copy_shortcut("Ctrl+Alt+V", &["Alt+Control+V"]),
            "Ctrl+Alt+Shift+V"
        );
        assert_eq!(
            available_copy_shortcut("Ctrl+Alt+V", &["Alt+Control+V", "Alt+Control+Shift+V"]),
            "Ctrl+Alt+Shift+C"
        );
        assert_eq!(
            available_copy_shortcut("Ctrl+Alt+K", &["Ctrl+Alt+V"]),
            "Ctrl+Alt+K"
        );
    }
}

#[cfg(all(test, not(debug_assertions)))]
mod production_assets_tests {
    #[test]
    fn release_frontend_is_embedded_and_does_not_require_a_dev_server() {
        assert!(!tauri::is_dev(), "发布包不能使用开发服务器");
        let context: tauri::Context<tauri::Wry> = tauri::generate_context!();
        let html = context
            .assets()
            .get(&"index.html".into())
            .expect("发布包必须内嵌 index.html");
        let html = std::str::from_utf8(&html).expect("内嵌 HTML 必须是 UTF-8");
        assert!(html.contains("<div id=\"root\"></div>"));
        assert!(html.contains("/assets/"));
        assert!(!html.contains("localhost:5173"));
    }
}
