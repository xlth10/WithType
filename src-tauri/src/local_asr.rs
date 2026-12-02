use crate::TranscribeResponse;
use serde::Serialize;
use sherpa_onnx::{OfflineRecognizer, OfflineRecognizerConfig, OfflineSenseVoiceModelConfig};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};

pub(crate) const MODEL_ID: &str = "sensevoice-small-int8";
const MODEL_FILE: &str = "model.int8.onnx";
const TOKENS_FILE: &str = "tokens.txt";
const MIN_MODEL_BYTES: u64 = 150_000_000;
const MIN_TOKENS_BYTES: u64 = 100_000;
const EXPECTED_TOTAL_BYTES: u64 = 239_549_735;
const IDLE_UNLOAD_SECS: u64 = 600;

const MIRRORS: &[&str] = &[
    "https://modelscope.cn/models/mariolux/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17/resolve/master",
    "https://hf-mirror.com/csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17/resolve/main",
    "https://huggingface.co/csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17/resolve/main",
];

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LocalAsrStatus {
    pub model_id: String,
    pub installed: bool,
    pub loaded: bool,
    pub downloading: bool,
    pub progress: f32,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub stage: String,
    pub model_dir: String,
    pub size_bytes: u64,
    pub error: Option<String>,
}

struct CachedRecognizer {
    recognizer: Arc<OfflineRecognizer>,
    language: String,
    last_used: Instant,
}

#[derive(Default)]
struct DownloadState {
    downloading: bool,
    downloaded_bytes: u64,
    total_bytes: u64,
    error: Option<String>,
    cancel_flag: Option<Arc<AtomicBool>>,
}

static MODELS_ROOT: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();
static RECOGNIZER_CACHE: OnceLock<Mutex<Option<CachedRecognizer>>> = OnceLock::new();
static DOWNLOAD_STATE: OnceLock<Mutex<DownloadState>> = OnceLock::new();
static SWEEPER_STARTED: AtomicBool = AtomicBool::new(false);

fn models_root_cell() -> &'static Mutex<Option<PathBuf>> {
    MODELS_ROOT.get_or_init(|| Mutex::new(None))
}

fn recognizer_cache() -> &'static Mutex<Option<CachedRecognizer>> {
    RECOGNIZER_CACHE.get_or_init(|| Mutex::new(None))
}

fn download_state() -> &'static Mutex<DownloadState> {
    DOWNLOAD_STATE.get_or_init(|| Mutex::new(DownloadState::default()))
}

pub(crate) fn init_models_root(path: PathBuf) {
    if let Ok(mut guard) = models_root_cell().lock() {
        *guard = Some(path);
    }
}

fn default_models_root() -> PathBuf {
    if let Ok(custom) = std::env::var("WITHTYPE_MODELS_DIR") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    #[cfg(target_os = "macos")]
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("app.withtype.desktop")
            .join("models");
    }
    #[cfg(target_os = "windows")]
    if let Ok(appdata) = std::env::var("APPDATA") {
        return PathBuf::from(appdata)
            .join("app.withtype.desktop")
            .join("models");
    }
    std::env::temp_dir().join("withtype-models")
}

pub(crate) fn model_dir() -> PathBuf {
    let root = models_root_cell()
        .lock()
        .ok()
        .and_then(|guard| guard.clone())
        .unwrap_or_else(default_models_root);
    root.join(MODEL_ID)
}

fn model_paths() -> (PathBuf, PathBuf) {
    let dir = model_dir();
    (dir.join(MODEL_FILE), dir.join(TOKENS_FILE))
}

fn installed_size_bytes() -> Option<u64> {
    let (model_path, tokens_path) = model_paths();
    let model_meta = fs::metadata(&model_path).ok()?;
    let tokens_meta = fs::metadata(&tokens_path).ok()?;
    if model_meta.len() >= MIN_MODEL_BYTES && tokens_meta.len() >= MIN_TOKENS_BYTES {
        Some(model_meta.len() + tokens_meta.len())
    } else {
        None
    }
}

pub(crate) fn is_installed() -> bool {
    installed_size_bytes().is_some()
}

pub(crate) fn normalize_language(locale: &str) -> String {
    let lower = locale.trim().to_ascii_lowercase();
    if lower.is_empty() || lower == "auto" {
        return "auto".into();
    }
    if lower == "yue" || lower == "zh-hk" || lower == "zh_hk" {
        return "yue".into();
    }
    if lower == "zh" || lower.starts_with("zh-") || lower.starts_with("zh_") {
        return "zh".into();
    }
    if lower == "en" || lower.starts_with("en-") || lower.starts_with("en_") {
        return "en".into();
    }
    if lower == "ja" || lower.starts_with("ja-") || lower.starts_with("ja_") {
        return "ja".into();
    }
    if lower == "ko" || lower.starts_with("ko-") || lower.starts_with("ko_") {
        return "ko".into();
    }
    "auto".into()
}

pub(crate) fn status_snapshot() -> LocalAsrStatus {
    let size = installed_size_bytes();
    let installed = size.is_some();
    let loaded = recognizer_cache()
        .lock()
        .map(|guard| guard.is_some())
        .unwrap_or(false);
    let (downloading, downloaded_bytes, total_bytes, error) = download_state()
        .lock()
        .map(|guard| {
            (
                guard.downloading,
                guard.downloaded_bytes,
                guard.total_bytes,
                guard.error.clone(),
            )
        })
        .unwrap_or((false, 0, 0, None));

    let progress = if installed {
        1.0
    } else if downloading && total_bytes > 0 {
        (downloaded_bytes as f64 / total_bytes as f64).clamp(0.0, 0.999) as f32
    } else {
        0.0
    };

    let stage = if downloading {
        "downloading"
    } else if installed {
        "ready"
    } else if error.is_some() {
        "error"
    } else {
        "idle"
    };

    LocalAsrStatus {
        model_id: MODEL_ID.into(),
        installed,
        loaded,
        downloading,
        progress,
        downloaded_bytes: if installed {
            size.unwrap_or(0)
        } else {
            downloaded_bytes
        },
        total_bytes: if installed {
            size.unwrap_or(0)
        } else if total_bytes > 0 {
            total_bytes
        } else {
            EXPECTED_TOTAL_BYTES
        },
        stage: stage.into(),
        model_dir: model_dir().to_string_lossy().into_owned(),
        size_bytes: size.unwrap_or(0),
        error,
    }
}

fn ensure_idle_sweeper() {
    if SWEEPER_STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(|| loop {
        std::thread::sleep(Duration::from_secs(120));
        if let Ok(mut guard) = recognizer_cache().lock() {
            if let Some(cached) = guard.as_ref() {
                if cached.last_used.elapsed() >= Duration::from_secs(IDLE_UNLOAD_SECS) {
                    *guard = None;
                }
            }
        }
    });
}

fn build_recognizer(language: &str) -> Result<OfflineRecognizer, String> {
    let (model_path, tokens_path) = model_paths();
    if !model_path.exists() || !tokens_path.exists() {
        return Err("本地 SenseVoice 模型尚未下载，请先在「语音与模型」中下载".into());
    }
    let threads = std::thread::available_parallelism()
        .map(|n| n.get().clamp(2, 4) as i32)
        .unwrap_or(4);

    let mut config = OfflineRecognizerConfig::default();
    config.model_config.sense_voice = OfflineSenseVoiceModelConfig {
        model: Some(model_path.to_string_lossy().into_owned()),
        language: Some(language.to_string()),
        use_itn: true,
    };
    config.model_config.tokens = Some(tokens_path.to_string_lossy().into_owned());
    config.model_config.num_threads = threads;
    config.model_config.provider = Some("cpu".into());
    config.model_config.debug = false;

    OfflineRecognizer::create(&config)
        .ok_or_else(|| "无法加载本地 SenseVoice 模型，文件可能已损坏，请重新下载".into())
}

fn get_or_load_recognizer(language: &str) -> Result<Arc<OfflineRecognizer>, String> {
    let normalized = normalize_language(language);
    if let Ok(mut guard) = recognizer_cache().lock() {
        if let Some(cached) = guard.as_mut() {
            if cached.language == normalized {
                cached.last_used = Instant::now();
                return Ok(cached.recognizer.clone());
            }
        }
    }

    let recognizer = Arc::new(build_recognizer(&normalized)?);
    ensure_idle_sweeper();
    if let Ok(mut guard) = recognizer_cache().lock() {
        *guard = Some(CachedRecognizer {
            recognizer: recognizer.clone(),
            language: normalized,
            last_used: Instant::now(),
        });
    }
    Ok(recognizer)
}

pub(crate) fn unload_recognizer() {
    if let Ok(mut guard) = recognizer_cache().lock() {
        *guard = None;
    }
}

pub(crate) async fn prepare(locale: &str) -> Result<(), String> {
    if !is_installed() {
        return Err("本地 SenseVoice 模型尚未下载，请先在「设置 → 语音与模型」中下载（约 228 MB）".into());
    }
    let lang = normalize_language(locale);
    let already_loaded = recognizer_cache()
        .lock()
        .map(|guard| guard.as_ref().is_some_and(|c| c.language == lang))
        .unwrap_or(false);
    if !already_loaded {
        tokio::task::spawn_blocking(move || {
            let _ = get_or_load_recognizer(&lang);
        });
    }
    Ok(())
}

pub(crate) async fn verify_ready(locale: &str) -> Result<(), String> {
    if !is_installed() {
        return Err("本地 SenseVoice 模型尚未下载，请先点击「下载模型」".into());
    }
    let lang = normalize_language(locale);
    tokio::task::spawn_blocking(move || {
        let recognizer = get_or_load_recognizer(&lang)?;
        let stream = recognizer.create_stream();
        let silence = vec![0.0f32; 8000];
        stream.accept_waveform(16_000, &silence);
        recognizer.decode(&stream);
        let _ = stream.get_result();
        Ok::<(), String>(())
    })
    .await
    .map_err(|error| format!("本地识别校验失败：{error}"))??;
    Ok(())
}

pub(crate) fn decode_wav_pcm_f32(wav: &[u8]) -> Result<(i32, Vec<f32>), String> {
    if wav.len() < 44 || &wav[0..4] != b"RIFF" || &wav[8..12] != b"WAVE" {
        return Err("音频不是有效的 WAV 格式".into());
    }
    let mut offset = 12usize;
    let mut audio_format: Option<u16> = None;
    let mut channels: u16 = 1;
    let mut sample_rate: u32 = 16_000;
    let mut bits_per_sample: u16 = 16;
    let mut data_slice: Option<&[u8]> = None;

    while offset + 8 <= wav.len() {
        let chunk_id = &wav[offset..offset + 4];
        let chunk_size = u32::from_le_bytes([
            wav[offset + 4],
            wav[offset + 5],
            wav[offset + 6],
            wav[offset + 7],
        ]) as usize;
        offset += 8;
        let end = offset.saturating_add(chunk_size).min(wav.len());
        if chunk_id == b"fmt " && end >= offset + 16 {
            audio_format = Some(u16::from_le_bytes([wav[offset], wav[offset + 1]]));
            channels = u16::from_le_bytes([wav[offset + 2], wav[offset + 3]]).max(1);
            sample_rate = u32::from_le_bytes([
                wav[offset + 4],
                wav[offset + 5],
                wav[offset + 6],
                wav[offset + 7],
            ]);
            bits_per_sample = u16::from_le_bytes([wav[offset + 14], wav[offset + 15]]);
        } else if chunk_id == b"data" {
            data_slice = Some(&wav[offset..end]);
            break;
        }
        offset = end + (chunk_size % 2);
    }

    let format = audio_format.ok_or_else(|| "WAV 缺少 fmt 头信息".to_string())?;
    let data = data_slice.ok_or_else(|| "WAV 缺少音频数据块".to_string())?;
    if sample_rate == 0 {
        return Err("WAV 采样率无效".into());
    }
    let ch = channels as usize;

    let samples = match (format, bits_per_sample) {
        (1, 16) => {
            let frame_bytes = 2 * ch;
            let frames = data.len() / frame_bytes;
            let mut out = Vec::with_capacity(frames);
            for frame in data.chunks_exact(frame_bytes) {
                let mut sum = 0.0f32;
                for c in 0..ch {
                    let s = i16::from_le_bytes([frame[c * 2], frame[c * 2 + 1]]);
                    sum += s as f32 / 32768.0;
                }
                out.push(sum / ch as f32);
            }
            out
        }
        (3, 32) => {
            let frame_bytes = 4 * ch;
            let frames = data.len() / frame_bytes;
            let mut out = Vec::with_capacity(frames);
            for frame in data.chunks_exact(frame_bytes) {
                let mut sum = 0.0f32;
                for c in 0..ch {
                    let b = &frame[c * 4..c * 4 + 4];
                    sum += f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
                }
                out.push(sum / ch as f32);
            }
            out
        }
        _ => {
            return Err(format!(
                "不支持的 WAV 编码格式（format={format}, bits={bits_per_sample}）"
            ));
        }
    };

    Ok((sample_rate as i32, samples))
}

pub(crate) fn strip_sensevoice_tags(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(start) = rest.find("<|") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        if let Some(end) = after.find("|>") {
            rest = &after[end + 2..];
        } else {
            out.push_str(&rest[start..]);
            rest = "";
            break;
        }
    }
    out.push_str(rest);
    out.trim().to_string()
}

pub(crate) async fn transcribe(
    audio: Vec<u8>,
    locale: String,
    cancelled: Option<Arc<AtomicBool>>,
) -> Result<TranscribeResponse, String> {
    if cancelled
        .as_ref()
        .is_some_and(|flag| flag.load(Ordering::Relaxed))
    {
        return Err("录音已取消".into());
    }
    if !is_installed() {
        return Err("本地 SenseVoice 模型尚未下载，请先在「设置 → 语音与模型」中下载".into());
    }

    let started = Instant::now();
    let lang = normalize_language(&locale);
    let cancel_for_worker = cancelled.clone();
    let text = tokio::task::spawn_blocking(move || -> Result<String, String> {
        if cancel_for_worker
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Relaxed))
        {
            return Err("录音已取消".into());
        }
        let (sample_rate, samples) = decode_wav_pcm_f32(&audio)?;
        if samples.is_empty() {
            return Ok(String::new());
        }
        let recognizer = get_or_load_recognizer(&lang)?;
        if cancel_for_worker
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Relaxed))
        {
            return Err("录音已取消".into());
        }
        let stream = recognizer.create_stream();
        stream.accept_waveform(sample_rate, &samples);
        recognizer.decode(&stream);
        let result = stream
            .get_result()
            .ok_or_else(|| "本地 SenseVoice 识别未返回结果".to_string())?;
        Ok(strip_sensevoice_tags(&result.text))
    })
    .await
    .map_err(|error| format!("本地识别线程异常：{error}"))??;

    if cancelled
        .as_ref()
        .is_some_and(|flag| flag.load(Ordering::Relaxed))
    {
        return Err("录音已取消".into());
    }

    Ok(TranscribeResponse {
        text,
        duration_ms: started.elapsed().as_millis(),
    })
}

fn emit_progress(app: &AppHandle) {
    let _ = app.emit("local-asr-progress", status_snapshot());
}

async fn download_file_with_fallback(
    client: &reqwest::Client,
    filename: &str,
    dest: &Path,
    min_bytes: u64,
    base_downloaded: u64,
    cancel: &Arc<AtomicBool>,
    app: &AppHandle,
) -> Result<u64, String> {
    let part_path = dest.with_extension("part");
    let mut last_err = String::new();

    for mirror in MIRRORS {
        if cancel.load(Ordering::Relaxed) {
            let _ = fs::remove_file(&part_path);
            return Err("已取消下载".into());
        }
        let url = format!("{mirror}/{filename}");
        let response = match client.get(&url).send().await {
            Ok(resp) if resp.status().is_success() => resp,
            Ok(resp) => {
                last_err = format!("{mirror} 返回 HTTP {}", resp.status());
                continue;
            }
            Err(err) => {
                last_err = format!("连接 {mirror} 失败：{err}");
                continue;
            }
        };

        let content_len = response.content_length().unwrap_or(0);
        if content_len > 0 && filename == MODEL_FILE {
            if let Ok(mut guard) = download_state().lock() {
                guard.total_bytes = base_downloaded + content_len;
            }
        }

        let mut file = match fs::File::create(&part_path) {
            Ok(f) => f,
            Err(err) => return Err(format!("无法写入模型文件：{err}")),
        };

        let mut written: u64 = 0;
        let mut last_emit = Instant::now();
        let mut resp = response;
        let mut failed = false;

        loop {
            if cancel.load(Ordering::Relaxed) {
                drop(file);
                let _ = fs::remove_file(&part_path);
                return Err("已取消下载".into());
            }
            match resp.chunk().await {
                Ok(Some(chunk)) => {
                    if let Err(err) = file.write_all(&chunk) {
                        last_err = format!("写入磁盘失败：{err}");
                        failed = true;
                        break;
                    }
                    written += chunk.len() as u64;
                    if let Ok(mut guard) = download_state().lock() {
                        guard.downloaded_bytes = base_downloaded + written;
                    }
                    if last_emit.elapsed() >= Duration::from_millis(120) {
                        emit_progress(app);
                        last_emit = Instant::now();
                    }
                }
                Ok(None) => break,
                Err(err) => {
                    last_err = format!("下载中断：{err}");
                    failed = true;
                    break;
                }
            }
        }

        drop(file);
        if failed {
            let _ = fs::remove_file(&part_path);
            continue;
        }
        if written < min_bytes {
            let _ = fs::remove_file(&part_path);
            last_err = format!("下载文件 {filename} 不完整（{written} 字节）");
            continue;
        }
        if let Err(err) = fs::rename(&part_path, dest) {
            let _ = fs::remove_file(&part_path);
            return Err(format!("保存模型文件失败：{err}"));
        }
        emit_progress(app);
        return Ok(written);
    }

    Err(if last_err.is_empty() {
        format!("下载 {filename} 失败，所有镜像源均不可用")
    } else {
        last_err
    })
}

#[tauri::command]
pub(crate) fn local_asr_status() -> LocalAsrStatus {
    status_snapshot()
}

#[tauri::command]
pub(crate) fn cancel_local_asr_download() -> Result<(), String> {
    if let Ok(guard) = download_state().lock() {
        if let Some(flag) = guard.cancel_flag.as_ref() {
            flag.store(true, Ordering::Relaxed);
        }
    }
    Ok(())
}

#[tauri::command]
pub(crate) fn delete_local_asr_model() -> Result<LocalAsrStatus, String> {
    if let Ok(guard) = download_state().lock() {
        if guard.downloading {
            return Err("模型正在下载中，请先取消下载".into());
        }
    }
    unload_recognizer();
    let dir = model_dir();
    if dir.exists() {
        fs::remove_dir_all(&dir).map_err(|err| format!("删除本地模型失败：{err}"))?;
    }
    if let Ok(mut guard) = download_state().lock() {
        guard.downloaded_bytes = 0;
        guard.total_bytes = 0;
        guard.error = None;
    }
    Ok(status_snapshot())
}

#[tauri::command]
pub(crate) async fn download_local_asr_model(app: AppHandle) -> Result<LocalAsrStatus, String> {
    if is_installed() {
        return Ok(status_snapshot());
    }

    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut guard = download_state()
            .lock()
            .map_err(|_| "下载状态锁异常".to_string())?;
        if guard.downloading {
            return Err("本地模型正在下载中".into());
        }
        guard.downloading = true;
        guard.downloaded_bytes = 0;
        guard.total_bytes = EXPECTED_TOTAL_BYTES;
        guard.error = None;
        guard.cancel_flag = Some(cancel.clone());
    }
    emit_progress(&app);

    let dir = model_dir();
    if let Err(err) = fs::create_dir_all(&dir) {
        if let Ok(mut guard) = download_state().lock() {
            guard.downloading = false;
            guard.cancel_flag = None;
            guard.error = Some(format!("无法创建模型目录：{err}"));
        }
        emit_progress(&app);
        return Err(format!("无法创建模型目录：{err}"));
    }

    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .build()
        .map_err(|err| format!("创建下载客户端失败：{err}"))?;

    let (model_path, tokens_path) = model_paths();
    let result = async {
        let tokens_bytes = download_file_with_fallback(
            &client,
            TOKENS_FILE,
            &tokens_path,
            MIN_TOKENS_BYTES,
            0,
            &cancel,
            &app,
        )
        .await?;
        let _model_bytes = download_file_with_fallback(
            &client,
            MODEL_FILE,
            &model_path,
            MIN_MODEL_BYTES,
            tokens_bytes,
            &cancel,
            &app,
        )
        .await?;
        Ok::<(), String>(())
    }
    .await;

    if let Ok(mut guard) = download_state().lock() {
        guard.downloading = false;
        guard.cancel_flag = None;
        match &result {
            Ok(()) => {
                guard.error = None;
            }
            Err(err) => {
                guard.error = if err == "已取消下载" {
                    None
                } else {
                    Some(err.clone())
                };
            }
        }
    }
    emit_progress(&app);

    match result {
        Ok(()) => Ok(status_snapshot()),
        Err(err) => Err(err),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_sensevoice_languages() {
        assert_eq!(normalize_language(""), "auto");
        assert_eq!(normalize_language("auto"), "auto");
        assert_eq!(normalize_language("zh-CN"), "zh");
        assert_eq!(normalize_language("zh-TW"), "zh");
        assert_eq!(normalize_language("zh-HK"), "yue");
        assert_eq!(normalize_language("yue"), "yue");
        assert_eq!(normalize_language("en-US"), "en");
        assert_eq!(normalize_language("ja-JP"), "ja");
        assert_eq!(normalize_language("ko-KR"), "ko");
        assert_eq!(normalize_language("fr-FR"), "auto");
    }

    #[test]
    fn strips_sensevoice_metadata_tags() {
        assert_eq!(
            strip_sensevoice_tags("<|zh|><|NEUTRAL|><|Speech|><|withitn|>你好，测试一下。"),
            "你好，测试一下。"
        );
        assert_eq!(strip_sensevoice_tags("  普通文本  "), "普通文本");
    }

    #[test]
    fn decodes_16bit_mono_wav_to_f32() {
        let samples: [i16; 4] = [0, 16384, -16384, 32767];
        let data_len = (samples.len() * 2) as u32;
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_len).to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&1u16.to_le_bytes()); // mono
        wav.extend_from_slice(&16000u32.to_le_bytes()); // sample rate
        wav.extend_from_slice(&32000u32.to_le_bytes()); // byte rate
        wav.extend_from_slice(&2u16.to_le_bytes()); // block align
        wav.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_len.to_le_bytes());
        for s in samples {
            wav.extend_from_slice(&s.to_le_bytes());
        }

        let (rate, pcm) = decode_wav_pcm_f32(&wav).expect("decode wav");
        assert_eq!(rate, 16000);
        assert_eq!(pcm.len(), 4);
        assert!((pcm[0] - 0.0).abs() < 1e-6);
        assert!((pcm[1] - 0.5).abs() < 1e-4);
        assert!((pcm[2] + 0.5).abs() < 1e-4);
        assert!(pcm[3] > 0.999);
    }
}
