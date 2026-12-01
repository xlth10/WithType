//! WithType's local MCP client for the WithPin create_task tool.
use serde_json::Value;

#[cfg(any(target_os = "macos", windows))]
mod local {
    use serde_json::{json, Value};
    use std::io::{BufRead, BufReader, Read, Write};
    #[cfg(windows)]
    use std::net::{Ipv4Addr, SocketAddr, TcpStream};
    #[cfg(target_os = "macos")]
    use std::os::unix::{fs::MetadataExt, net::UnixStream};

    #[cfg(target_os = "macos")]
    type Stream = UnixStream;
    #[cfg(windows)]
    type Stream = TcpStream;
    use std::time::Duration;
    use tauri::{AppHandle, Manager};

    const VERSION: &str = "2025-11-25";
    const DISCONNECTED: &str = "请先打开 WithPin，在设置中允许 WithType 创建待办。";
    const UNKNOWN: &str = "未确认是否保存。请用原草稿重试。";

    #[cfg(target_os = "macos")]
    extern "C" {
        fn getuid() -> u32;
    }

    fn preference(app: &AppHandle) -> Result<std::path::PathBuf, String> {
        app.path()
            .app_data_dir()
            .map(|root| root.join("withpin-connected"))
            .map_err(|error| error.to_string())
    }

    pub fn enabled(app: &AppHandle) -> bool {
        preference(app).is_ok_and(|path| path.is_file())
    }

    pub fn status(app: &AppHandle) -> &'static str {
        if !enabled(app) {
            return "disconnected";
        }
        match Client::connect().and_then(|client| client.discover()) {
            Ok(()) => "connected",
            Err(_) => "offline",
        }
    }

    pub fn probe(app: &AppHandle) -> Result<(), String> {
        Client::connect()?.discover()?;
        let path = preference(app)?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(path, b"1").map_err(|e| e.to_string())
    }

    pub fn disconnect(app: &AppHandle) -> Result<(), String> {
        let path = preference(app)?;
        if !path.is_file() {
            return Ok(());
        }
        // Best-effort notify WithPin; always allow disconnecting locally even if
        // WithPin has been closed or uninstalled.
        if let Ok(mut client) = Client::connect() {
            let _ = client.call(3, "withpin/disconnect", json!({}), "");
        }
        std::fs::remove_file(path).map_err(|e| e.to_string())
    }

    pub fn create(app: &AppHandle, draft: Value) -> Result<Value, String> {
        if !enabled(app) {
            return Err("请先在 WithType 设置中连接 WithPin。".into());
        }
        let response = Client::connect()?.call(
            3,
            "tools/call",
            json!({"name": "create_task", "arguments": draft}),
            UNKNOWN,
        )?;
        if response.get("isError").and_then(Value::as_bool) == Some(true) {
            return Err(response
                .pointer("/content/0/text")
                .and_then(Value::as_str)
                .unwrap_or("WithPin 拒绝了这条待办。")
                .into());
        }
        let receipt = response
            .get("structuredContent")
            .filter(|receipt| {
                receipt
                    .get("task_id")
                    .and_then(Value::as_str)
                    .is_some_and(super::is_task_id)
                    && matches!(
                        receipt.get("reminder_status").and_then(Value::as_str),
                        Some("scheduled" | "not_requested" | "failed")
                    )
            })
            .ok_or(UNKNOWN)?;
        Ok(receipt.clone())
    }

    #[cfg(windows)]
    fn decode_hex(text: &str) -> Option<[u8; 32]> {
        if text.len() != 64 || !text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        let mut bytes = [0; 32];
        for (index, byte) in bytes.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).ok()?;
        }
        Some(bytes)
    }

    struct Client(BufReader<Stream>);

    impl Client {
        #[cfg(target_os = "macos")]
        fn transport() -> Result<(Stream, Option<String>), String> {
            let uid = unsafe { getuid() };
            let directory = format!("/tmp/withpin-{uid}");
            let metadata = std::fs::symlink_metadata(&directory).map_err(|_| DISCONNECTED)?;
            if !metadata.is_dir() || metadata.uid() != uid || metadata.mode() & 0o077 != 0 {
                return Err("WithPin 连接目录权限不正确。".into());
            }
            let stream =
                UnixStream::connect(format!("{directory}/mcp.sock")).map_err(|_| DISCONNECTED)?;
            Ok((stream, None))
        }

        #[cfg(windows)]
        fn transport() -> Result<(Stream, Option<String>), String> {
            #[derive(serde::Deserialize)]
            struct Endpoint {
                port: u16,
                token: String,
            }
            let path = std::env::var_os("LOCALAPPDATA").ok_or(DISCONNECTED)?;
            let path = std::path::PathBuf::from(path)
                .join("WithPin")
                .join("bridge.json");
            let mut bytes = Vec::new();
            std::fs::File::open(path)
                .map_err(|_| DISCONNECTED)?
                .take(1024)
                .read_to_end(&mut bytes)
                .map_err(|_| DISCONNECTED)?;
            let endpoint: Endpoint = serde_json::from_slice(&bytes).map_err(|_| DISCONNECTED)?;
            if endpoint.port == 0 || decode_hex(&endpoint.token).is_none() {
                return Err(DISCONNECTED.into());
            }
            let address = SocketAddr::from((Ipv4Addr::LOCALHOST, endpoint.port));
            let stream = TcpStream::connect_timeout(&address, Duration::from_secs(2))
                .map_err(|_| DISCONNECTED)?;
            Ok((stream, Some(endpoint.token)))
        }

        fn connect() -> Result<Self, String> {
            let (stream, token) = Self::transport()?;
            stream
                .set_read_timeout(Some(Duration::from_secs(8)))
                .map_err(|_| DISCONNECTED)?;
            stream
                .set_write_timeout(Some(Duration::from_secs(3)))
                .map_err(|_| DISCONNECTED)?;
            let mut client = Self(BufReader::new(stream));
            let initialize = json!({"protocolVersion": VERSION, "capabilities": {}, "clientInfo": {"name": "WithType", "version": env!("CARGO_PKG_VERSION")}});
            #[cfg(windows)]
            let nonce = {
                use ring::rand::{SecureRandom, SystemRandom};
                let mut nonce = [0u8; 32];
                SystemRandom::new()
                    .fill(&mut nonce)
                    .map_err(|_| DISCONNECTED)?;
                nonce
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect::<String>()
            };
            #[cfg(windows)]
            let initialize = {
                let mut fields = initialize;
                fields["nonce"] = json!(nonce);
                fields
            };
            let result = client.call(1, "initialize", initialize, DISCONNECTED)?;
            if result["protocolVersion"] != VERSION || result["serverInfo"]["name"] != "WithPin" {
                return Err("当前 WithPin 版本与 WithType 不兼容。".into());
            }
            #[cfg(windows)]
            {
                use ring::hmac;
                let secret = token.as_deref().ok_or(DISCONNECTED)?;
                let proof = result["proof"]
                    .as_str()
                    .and_then(decode_hex)
                    .ok_or(DISCONNECTED)?;
                let key = hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes());
                hmac::verify(&key, format!("WithPin:{nonce}").as_bytes(), &proof)
                    .map_err(|_| DISCONNECTED)?;
            }
            let mut ready = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
            if let Some(token) = token {
                ready["params"] = json!({"token": token});
            }
            client.send(ready).map_err(|_| DISCONNECTED)?;
            Ok(client)
        }

        fn discover(mut self) -> Result<(), String> {
            let result = self.call(2, "tools/list", json!({}), DISCONNECTED)?;
            let compatible = result["tools"].as_array().is_some_and(|tools| {
                tools.iter().any(|tool| {
                    tool["name"] == "create_task"
                        && tool["inputSchema"]["required"]
                            .as_array()
                            .is_some_and(|required| {
                                required.len() == 2
                                    && required.contains(&json!("title"))
                                    && required.contains(&json!("request_id"))
                            })
                })
            });
            if compatible {
                Ok(())
            } else {
                Err("当前 WithPin 缺少兼容的待办接口。".into())
            }
        }

        fn send(&mut self, message: Value) -> std::io::Result<()> {
            let mut payload = serde_json::to_vec(&message)?;
            payload.push(b'\n');
            self.0.get_mut().write_all(&payload)
        }

        fn call(
            &mut self,
            id: u32,
            method: &str,
            params: Value,
            uncertain: &str,
        ) -> Result<Value, String> {
            self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
                .map_err(|_| uncertain)?;
            let mut response = Vec::new();
            self.0
                .by_ref()
                .take(32_768)
                .read_until(b'\n', &mut response)
                .map_err(|_| uncertain)?;
            if response.last() != Some(&b'\n') {
                return Err(uncertain.into());
            }
            let rpc: Value = serde_json::from_slice(&response).map_err(|_| uncertain)?;
            if rpc["jsonrpc"] != "2.0" || rpc["id"] != id {
                return Err(uncertain.into());
            }
            if let Some(error) = rpc.pointer("/error/message").and_then(Value::as_str) {
                return Err(error.into());
            }
            rpc.get("result").cloned().ok_or_else(|| uncertain.into())
        }
    }
}

fn is_task_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, byte)| {
            if [8, 13, 18, 23].contains(&i) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
}

#[tauri::command]
pub fn withpin_enabled(app: tauri::AppHandle) -> bool {
    #[cfg(any(target_os = "macos", windows))]
    {
        return local::enabled(&app);
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = app;
        false
    }
}

#[tauri::command]
pub async fn withpin_status(app: tauri::AppHandle) -> String {
    #[cfg(any(target_os = "macos", windows))]
    {
        return tauri::async_runtime::spawn_blocking(move || local::status(&app).to_string())
            .await
            .unwrap_or_else(|_| "offline".into());
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = app;
        "disconnected".into()
    }
}

#[tauri::command]
pub async fn withpin_connection(app: tauri::AppHandle, connect: bool) -> Result<(), String> {
    #[cfg(any(target_os = "macos", windows))]
    {
        return tauri::async_runtime::spawn_blocking(move || {
            use tauri::Emitter;
            if connect {
                local::probe(&app)?;
            } else {
                local::disconnect(&app)?;
            }
            let _ = app.emit("withpin-connection-changed", connect);
            Ok(())
        })
        .await
        .map_err(|e| e.to_string())?;
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = (app, connect);
        Err("WithPin 联动支持 Windows 和 macOS。".into())
    }
}

#[tauri::command]
pub async fn withpin_create(app: tauri::AppHandle, draft: Value) -> Result<Value, String> {
    #[cfg(any(target_os = "macos", windows))]
    {
        return tauri::async_runtime::spawn_blocking(move || local::create(&app, draft))
            .await
            .map_err(|e| e.to_string())?;
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = (app, draft);
        Err("WithPin 联动支持 Windows 和 macOS。".into())
    }
}

#[tauri::command]
pub fn withpin_open(task_id: Option<String>) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let url = match task_id {
            Some(id) if is_task_id(&id) => format!("withpin://task/{id}"),
            Some(_) => return Err("这条待办的打开地址无效。".into()),
            None => "withpin://connect".into(),
        };
        let status = std::process::Command::new("/usr/bin/open")
            .args(["-b", "app.andthen.withpin", &url])
            .status()
            .map_err(|e| e.to_string())?;
        if status.success() {
            Ok(())
        } else {
            Err("无法打开 WithPin，请先启动 WithPin.app。".into())
        }
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        let url = match task_id {
            Some(id) if is_task_id(&id) => format!("withpin://task/{id}"),
            Some(_) => return Err("这条待办的打开地址无效。".into()),
            None => "withpin://connect".into(),
        };
        let url: Vec<u16> = url.encode_utf16().chain(Some(0)).collect();
        let result = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                std::ptr::null(),
                url.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                1,
            )
        };
        (result as isize > 32)
            .then_some(())
            .ok_or_else(|| "请先运行一次 Windows 版 WithPin。".into())
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = task_id;
        Err("WithPin 联动支持 Windows 和 macOS。".into())
    }
}

#[derive(Default)]
pub struct HistoryTarget(std::sync::Mutex<Option<String>>);

#[tauri::command]
pub fn withpin_take_history_target(
    window: tauri::WebviewWindow,
    target: tauri::State<'_, HistoryTarget>,
) -> Option<String> {
    if window.label() != "main" {
        return None;
    }
    target.0.lock().ok()?.take()
}

#[cfg(any(target_os = "macos", windows))]
fn history_id(url: &tauri::Url) -> Option<&str> {
    let id = url.path().strip_prefix('/')?;
    if url.scheme() == "withtype"
        && url.host_str() == Some("history")
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && (1..=100).contains(&id.len())
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
    {
        Some(id)
    } else {
        None
    }
}

#[cfg(any(target_os = "macos", windows))]
pub fn receive_history_target(app: &tauri::AppHandle, urls: &[tauri::Url]) -> bool {
    use tauri::{Emitter, Manager};
    let Some(id) = urls.iter().rev().find_map(history_id) else {
        return false;
    };
    let target = app.state::<HistoryTarget>();
    let Ok(mut queued) = target.0.lock() else {
        return false;
    };
    *queued = Some(id.to_owned());
    drop(queued);
    // Keep the target until the main webview pulls it, including on cold start.
    let _ = app.emit_to("main", "withpin-history-target", ());
    true
}

#[cfg(windows)]
pub fn receive_history_args(app: &tauri::AppHandle, args: &[String]) -> bool {
    let urls = args
        .iter()
        .filter(|arg| arg.starts_with("withtype://history/"))
        .filter_map(|arg| tauri::Url::parse(arg).ok())
        .collect::<Vec<_>>();
    receive_history_target(app, &urls)
}

#[cfg(windows)]
pub fn register_history_protocol() -> Result<(), String> {
    use std::ptr::null;
    use windows_sys::Win32::System::Registry::{RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ};

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(Some(0)).collect()
    }
    let exe = std::env::current_exe().map_err(|error| error.to_string())?;
    let command = format!("\"{}\" \"%1\"", exe.to_string_lossy());
    for (path, name, data) in [
        (r"Software\Classes\withtype", None, "URL:WithType History"),
        (r"Software\Classes\withtype", Some("URL Protocol"), ""),
        (
            r"Software\Classes\withtype\shell\open\command",
            None,
            &command,
        ),
    ] {
        let key = wide(path);
        let name = name.map(wide);
        let data = wide(data);
        let status = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ref().map_or(null(), |name| name.as_ptr()),
                REG_SZ,
                data.as_ptr().cast(),
                (data.len() * 2) as u32,
            )
        };
        if status != 0 {
            return Err(format!("无法注册 WithType 原文链接：{status}"));
        }
    }
    Ok(())
}

#[cfg(all(test, any(target_os = "macos", windows)))]
mod history_tests {
    use super::history_id;

    #[test]
    fn history_url_only_accepts_an_entry_id() {
        let parse = |url: &str| tauri::Url::parse(url).unwrap();
        assert_eq!(
            history_id(&parse("withtype://history/1770000000000-ab12c")),
            Some("1770000000000-ab12c")
        );
        for invalid in [
            "https://history/123",
            "withtype://settings/123",
            "withtype://history/",
            "withtype://history/123/456",
            "withtype://history/%2Fetc",
            "withtype://history/123?q=4",
        ] {
            assert_eq!(history_id(&parse(invalid)), None);
        }
    }
}
