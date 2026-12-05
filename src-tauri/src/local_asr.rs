use crate::TranscribeResponse;
use bzip2::read::BzDecoder;
use serde::Serialize;
use sherpa_onnx::{
    OfflineFunASRNanoModelConfig, OfflineRecognizer, OfflineRecognizerConfig,
    OfflineSenseVoiceModelConfig,
};
use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tar::Archive;
use tauri::{AppHandle, Emitter};

pub(crate) const MODEL_SENSEVOICE: &str = "sensevoice-small-int8";
pub(crate) const MODEL_FUNASR_NANO: &str = "funasr-nano-int8";
const IDLE_UNLOAD_SECS: u64 = 600;

const SENSEVOICE_MODEL_FILE: &str = "model.int8.onnx";
const SENSEVOICE_TOKENS_FILE: &str = "tokens.txt";
const SENSEVOICE_MIN_MODEL_BYTES: u64 = 150_000_000;
const SENSEVOICE_MIN_TOKENS_BYTES: u64 = 100_000;
const SENSEVOICE_EXPECTED_BYTES: u64 = 239_549_735;
const SENSEVOICE_MIRRORS: &[&str] = &[
    "https://modelscope.cn/models/mariolux/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17/resolve/master",
    "https://hf-mirror.com/csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17/resolve/main",
    "https://huggingface.co/csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17/resolve/main",
];

const FUNASR_ARCHIVE_NAME: &str = "sherpa-onnx-funasr-nano-int8-2025-12-30.tar.bz2";
const FUNASR_EXPECTED_BYTES: u64 = 750_000_000;
const FUNASR_MIRRORS: &[&str] = &[
    "https://modelscope.cn/models/csukuangfj/asr-models/resolve/master/sherpa-onnx-funasr-nano-int8-2025-12-30.tar.bz2",
    "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-funasr-nano-int8-2025-12-30.tar.bz2",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum LocalModelKind {
    SenseVoice,
    FunAsrNano,
}

impl LocalModelKind {
    pub(crate) fn from_id(id: Option<&str>) -> Self {
        match id.unwrap_or("").trim() {
            MODEL_FUNASR_NANO => Self::FunAsrNano,
            _ => Self::SenseVoice,
        }
    }

    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::SenseVoice => MODEL_SENSEVOICE,
            Self::FunAsrNano => MODEL_FUNASR_NANO,
        }
    }

    pub(crate) fn expected_bytes(self) -> u64 {
        match self {
            Self::SenseVoice => SENSEVOICE_EXPECTED_BYTES,
            Self::FunAsrNano => FUNASR_EXPECTED_BYTES,
        }
    }
}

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
    model: LocalModelKind,
    language: String,
    hotwords_key: String,
    last_used: Instant,
}

#[derive(Default)]
struct DownloadState {
    downloading: bool,
    extracting: bool,
    downloaded_bytes: u64,
    total_bytes: u64,
    error: Option<String>,
    cancel_flag: Option<Arc<AtomicBool>>,
}

static MODELS_ROOT: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();
static RECOGNIZER_CACHE: OnceLock<Mutex<Option<CachedRecognizer>>> = OnceLock::new();
static DOWNLOAD_STATES: OnceLock<Mutex<HashMap<LocalModelKind, DownloadState>>> = OnceLock::new();
static SWEEPER_STARTED: AtomicBool = AtomicBool::new(false);

fn models_root_cell() -> &'static Mutex<Option<PathBuf>> {
    MODELS_ROOT.get_or_init(|| Mutex::new(None))
}

fn recognizer_cache() -> &'static Mutex<Option<CachedRecognizer>> {
    RECOGNIZER_CACHE.get_or_init(|| Mutex::new(None))
}

fn download_states() -> &'static Mutex<HashMap<LocalModelKind, DownloadState>> {
    DOWNLOAD_STATES.get_or_init(|| Mutex::new(HashMap::new()))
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

pub(crate) fn model_dir_for(kind: LocalModelKind) -> PathBuf {
    let root = models_root_cell()
        .lock()
        .ok()
        .and_then(|guard| guard.clone())
        .unwrap_or_else(default_models_root);
    root.join(kind.id())
}

#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn voice_detector() -> Option<sherpa_onnx::VoiceActivityDetector> {
    // Install a small bundled 16 kHz model on first use, including offline installs.
    const MODEL: &[u8] = include_bytes!("../resources/silero_vad.onnx");
    static INSTALL: Mutex<()> = Mutex::new(());
    let _guard = INSTALL.lock().ok()?;
    let dir = model_dir_for(LocalModelKind::SenseVoice).parent()?.join("vad");
    let path = dir.join("silero-k2-9e2449e1.onnx");
    if fs::read(&path).ok().as_deref() != Some(MODEL) {
        fs::create_dir_all(&dir).ok()?;
        // Publication is atomic within the model cache. Do not read a partially written model.
        let staging = dir.join(format!("silero-{}.part", std::process::id()));
        fs::write(&staging, MODEL).ok()?;
        fs::rename(staging, &path).ok()?;
    }
    load_voice_detector(&path)
}

#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn load_voice_detector(path: &Path) -> Option<sherpa_onnx::VoiceActivityDetector> {
    use sherpa_onnx::{SileroVadModelConfig, VadModelConfig, VoiceActivityDetector};
    VoiceActivityDetector::create(&VadModelConfig {
        sample_rate: 16_000,
        num_threads: 1,
        silero_vad: SileroVadModelConfig {
            model: Some(path.to_str()?.to_owned()),
            threshold: 0.38,
            min_speech_duration: 0.14,
            min_silence_duration: 0.18,
            window_size: 512,
            max_speech_duration: 30.0,
        },
        ..Default::default()
    }, 45.0)
}

fn sensevoice_paths() -> (PathBuf, PathBuf) {
    let dir = model_dir_for(LocalModelKind::SenseVoice);
    (
        dir.join(SENSEVOICE_MODEL_FILE),
        dir.join(SENSEVOICE_TOKENS_FILE),
    )
}

fn funasr_paths() -> (PathBuf, PathBuf, PathBuf, PathBuf) {
    let dir = model_dir_for(LocalModelKind::FunAsrNano);
    (
        dir.join("encoder_adaptor.int8.onnx"),
        dir.join("llm.int8.onnx"),
        dir.join("embedding.int8.onnx"),
        dir.join("Qwen3-0.6B"),
    )
}

fn installed_size_bytes(kind: LocalModelKind) -> Option<u64> {
    match kind {
        LocalModelKind::SenseVoice => {
            let (model_path, tokens_path) = sensevoice_paths();
            let model_meta = fs::metadata(&model_path).ok()?;
            let tokens_meta = fs::metadata(&tokens_path).ok()?;
            if model_meta.len() >= SENSEVOICE_MIN_MODEL_BYTES
                && tokens_meta.len() >= SENSEVOICE_MIN_TOKENS_BYTES
            {
                Some(model_meta.len() + tokens_meta.len())
            } else {
                None
            }
        }
        LocalModelKind::FunAsrNano => {
            let (enc, llm, emb, tok_dir) = funasr_paths();
            let enc_meta = fs::metadata(&enc).ok()?;
            let llm_meta = fs::metadata(&llm).ok()?;
            let emb_meta = fs::metadata(&emb).ok()?;
            let tok_json = fs::metadata(tok_dir.join("tokenizer.json")).ok()?;
            if enc_meta.len() >= 100_000_000
                && llm_meta.len() >= 300_000_000
                && emb_meta.len() >= 50_000_000
                && tok_json.len() >= 1_000_000
            {
                Some(enc_meta.len() + llm_meta.len() + emb_meta.len() + tok_json.len())
            } else {
                None
            }
        }
    }
}

pub(crate) fn is_installed(kind: LocalModelKind) -> bool {
    installed_size_bytes(kind).is_some()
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

fn funasr_language_hint(normalized: &str) -> Option<String> {
    match normalized {
        "zh" => Some("中文".into()),
        "en" => Some("英文".into()),
        "ja" => Some("日文".into()),
        _ => None,
    }
}

pub(crate) fn format_funasr_hotwords(words: &[String]) -> Option<String> {
    let mut seen = std::collections::HashSet::new();
    let mut terms = Vec::new();
    let mut total = 0usize;
    for raw in words {
        let word = raw.trim().replace(',', " ");
        if word.is_empty() || word.chars().count() > 40 {
            continue;
        }
        if !seen.insert(word.to_ascii_lowercase()) {
            continue;
        }
        let sep = if terms.is_empty() { 0 } else { 1 };
        if terms.len() >= 40 || total + sep + word.len() > 400 {
            break;
        }
        total += sep + word.len();
        terms.push(word);
    }
    if terms.is_empty() {
        None
    } else {
        Some(terms.join(","))
    }
}

pub(crate) fn status_snapshot(kind: LocalModelKind) -> LocalAsrStatus {
    let size = installed_size_bytes(kind);
    let installed = size.is_some();
    let loaded = recognizer_cache()
        .lock()
        .map(|guard| guard.as_ref().is_some_and(|c| c.model == kind))
        .unwrap_or(false);
    let (downloading, extracting, downloaded_bytes, total_bytes, error) = download_states()
        .lock()
        .map(|guard| {
            guard
                .get(&kind)
                .map(|s| {
                    (
                        s.downloading,
                        s.extracting,
                        s.downloaded_bytes,
                        s.total_bytes,
                        s.error.clone(),
                    )
                })
                .unwrap_or((false, false, 0, 0, None))
        })
        .unwrap_or((false, false, 0, 0, None));

    let progress = if installed {
        1.0
    } else if extracting {
        0.98
    } else if downloading && total_bytes > 0 {
        (downloaded_bytes as f64 / total_bytes as f64).clamp(0.0, 0.96) as f32
    } else {
        0.0
    };

    let stage = if extracting {
        "extracting"
    } else if downloading {
        "downloading"
    } else if installed {
        "ready"
    } else if error.is_some() {
        "error"
    } else {
        "idle"
    };

    LocalAsrStatus {
        model_id: kind.id().into(),
        installed,
        loaded,
        downloading: downloading || extracting,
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
            kind.expected_bytes()
        },
        stage: stage.into(),
        model_dir: model_dir_for(kind).to_string_lossy().into_owned(),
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

fn build_recognizer(
    kind: LocalModelKind,
    language: &str,
    hotwords: Option<&str>,
) -> Result<OfflineRecognizer, String> {
    let threads = std::thread::available_parallelism()
        .map(|n| n.get().clamp(2, 4) as i32)
        .unwrap_or(4);

    let mut config = OfflineRecognizerConfig::default();
    config.model_config.num_threads = threads;
    config.model_config.provider = Some("cpu".into());
    config.model_config.debug = false;

    match kind {
        LocalModelKind::SenseVoice => {
            let (model_path, tokens_path) = sensevoice_paths();
            if !model_path.exists() || !tokens_path.exists() {
                return Err("本地 SenseVoice 模型尚未下载，请先在「语音与模型」中下载".into());
            }
            config.model_config.sense_voice = OfflineSenseVoiceModelConfig {
                model: Some(model_path.to_string_lossy().into_owned()),
                language: Some(language.to_string()),
                use_itn: true,
            };
            config.model_config.tokens = Some(tokens_path.to_string_lossy().into_owned());
        }
        LocalModelKind::FunAsrNano => {
            let (enc, llm, emb, tok_dir) = funasr_paths();
            if !enc.exists() || !llm.exists() || !emb.exists() || !tok_dir.exists() {
                return Err(
                    "本地 FunASR-Nano 中英增强模型尚未下载，请先在「语音与模型」中下载".into(),
                );
            }
            config.model_config.funasr_nano = OfflineFunASRNanoModelConfig {
                encoder_adaptor: Some(enc.to_string_lossy().into_owned()),
                llm: Some(llm.to_string_lossy().into_owned()),
                embedding: Some(emb.to_string_lossy().into_owned()),
                tokenizer: Some(tok_dir.to_string_lossy().into_owned()),
                system_prompt: None,
                user_prompt: None,
                max_new_tokens: 512,
                temperature: 1e-6,
                top_p: 0.8,
                seed: 42,
                language: funasr_language_hint(language),
                itn: 1,
                hotwords: hotwords
                    .filter(|s| !s.trim().is_empty())
                    .map(|s| s.to_string()),
            };
        }
    }

    OfflineRecognizer::create(&config).ok_or_else(|| {
        format!(
            "无法加载本地模型 {}，文件可能已损坏，请重新下载",
            kind.id()
        )
    })
}

fn get_or_load_recognizer(
    kind: LocalModelKind,
    language: &str,
    hotwords: Option<&str>,
) -> Result<Arc<OfflineRecognizer>, String> {
    let normalized = normalize_language(language);
    let hotwords_key = match kind {
        LocalModelKind::FunAsrNano => hotwords.unwrap_or("").to_string(),
        LocalModelKind::SenseVoice => String::new(),
    };

    if let Ok(mut guard) = recognizer_cache().lock() {
        if let Some(cached) = guard.as_mut() {
            if cached.model == kind
                && cached.language == normalized
                && cached.hotwords_key == hotwords_key
            {
                cached.last_used = Instant::now();
                return Ok(cached.recognizer.clone());
            }
        }
    }

    let hw = if hotwords_key.is_empty() {
        None
    } else {
        Some(hotwords_key.as_str())
    };
    let recognizer = Arc::new(build_recognizer(kind, &normalized, hw)?);
    ensure_idle_sweeper();
    if let Ok(mut guard) = recognizer_cache().lock() {
        *guard = Some(CachedRecognizer {
            recognizer: recognizer.clone(),
            model: kind,
            language: normalized,
            hotwords_key,
            last_used: Instant::now(),
        });
    }
    Ok(recognizer)
}

pub(crate) fn unload_recognizer(kind: Option<LocalModelKind>) {
    if let Ok(mut guard) = recognizer_cache().lock() {
        if let Some(target) = kind {
            if guard.as_ref().is_some_and(|c| c.model == target) {
                *guard = None;
            }
        } else {
            *guard = None;
        }
    }
}

pub(crate) async fn prepare(model_id: &str, locale: &str, hot_words: &[String]) -> Result<(), String> {
    let kind = LocalModelKind::from_id(Some(model_id));
    if !is_installed(kind) {
        return Err(match kind {
            LocalModelKind::FunAsrNano => {
                "本地 FunASR-Nano 中英增强模型尚未下载，请先在「设置 → 语音与模型」中下载（约 715 MB）"
                    .into()
            }
            LocalModelKind::SenseVoice => {
                "本地 SenseVoice 模型尚未下载，请先在「设置 → 语音与模型」中下载（约 228 MB）"
                    .into()
            }
        });
    }
    let lang = normalize_language(locale);
    let hotwords = match kind {
        LocalModelKind::FunAsrNano => format_funasr_hotwords(hot_words),
        LocalModelKind::SenseVoice => None,
    };
    let hw_key = hotwords.clone().unwrap_or_default();
    let already_loaded = recognizer_cache()
        .lock()
        .map(|guard| {
            guard
                .as_ref()
                .is_some_and(|c| c.model == kind && c.language == lang && c.hotwords_key == hw_key)
        })
        .unwrap_or(false);
    if !already_loaded {
        tokio::task::spawn_blocking(move || {
            let _ = get_or_load_recognizer(kind, &lang, hotwords.as_deref());
        });
    }
    Ok(())
}

pub(crate) async fn verify_ready(model_id: &str, locale: &str) -> Result<(), String> {
    let kind = LocalModelKind::from_id(Some(model_id));
    if !is_installed(kind) {
        return Err("所选本地模型尚未下载，请先点击「下载本地模型」".into());
    }
    let lang = normalize_language(locale);
    tokio::task::spawn_blocking(move || {
        let recognizer = get_or_load_recognizer(kind, &lang, None)?;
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
    model_id: String,
    locale: String,
    hot_words: &[String],
    cancelled: Option<Arc<AtomicBool>>,
) -> Result<TranscribeResponse, String> {
    if cancelled
        .as_ref()
        .is_some_and(|flag| flag.load(Ordering::Relaxed))
    {
        return Err("录音已取消".into());
    }
    let kind = LocalModelKind::from_id(Some(&model_id));
    if !is_installed(kind) {
        return Err("所选本地模型尚未下载，请先在「设置 → 语音与模型」中下载".into());
    }

    let started = Instant::now();
    let lang = normalize_language(&locale);
    let hotwords = match kind {
        LocalModelKind::FunAsrNano => format_funasr_hotwords(hot_words),
        LocalModelKind::SenseVoice => None,
    };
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
        let recognizer = get_or_load_recognizer(kind, &lang, hotwords.as_deref())?;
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
            .ok_or_else(|| "本地模型识别未返回结果".to_string())?;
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

fn emit_progress(app: &AppHandle, kind: LocalModelKind) {
    let _ = app.emit("local-asr-progress", status_snapshot(kind));
}

async fn download_url_list_to_file(
    client: &reqwest::Client,
    kind: LocalModelKind,
    urls: &[String],
    dest: &Path,
    min_bytes: u64,
    base_downloaded: u64,
    update_total: bool,
    cancel: &Arc<AtomicBool>,
    app: &AppHandle,
) -> Result<u64, String> {
    let part_path = dest.with_extension("part");
    let mut last_err = String::new();

    for url in urls {
        if cancel.load(Ordering::Relaxed) {
            let _ = fs::remove_file(&part_path);
            return Err("已取消下载".into());
        }
        let response = match client.get(url).send().await {
            Ok(resp) if resp.status().is_success() => resp,
            Ok(resp) => {
                last_err = format!("镜像返回 HTTP {}", resp.status());
                continue;
            }
            Err(err) => {
                last_err = format!("连接镜像失败：{err}");
                continue;
            }
        };

        let content_len = response.content_length().unwrap_or(0);
        if content_len > 0 && update_total {
            if let Ok(mut guard) = download_states().lock() {
                if let Some(st) = guard.get_mut(&kind) {
                    st.total_bytes = base_downloaded + content_len;
                }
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
                    if let Ok(mut guard) = download_states().lock() {
                        if let Some(st) = guard.get_mut(&kind) {
                            st.downloaded_bytes = base_downloaded + written;
                        }
                    }
                    if last_emit.elapsed() >= Duration::from_millis(120) {
                        emit_progress(app, kind);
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
            last_err = format!("下载文件不完整（{written} 字节）");
            continue;
        }
        if let Err(err) = fs::rename(&part_path, dest) {
            let _ = fs::remove_file(&part_path);
            return Err(format!("保存模型文件失败：{err}"));
        }
        emit_progress(app, kind);
        return Ok(written);
    }

    Err(if last_err.is_empty() {
        "下载模型失败，所有镜像源均不可用".into()
    } else {
        last_err
    })
}

fn extract_tar_bz2_strip_top(archive_path: &Path, dest_dir: &Path) -> Result<(), String> {
    let file = fs::File::open(archive_path).map_err(|e| format!("无法打开模型压缩包：{e}"))?;
    let decoder = BzDecoder::new(file);
    let mut archive = Archive::new(decoder);
    fs::create_dir_all(dest_dir).map_err(|e| format!("无法创建模型目录：{e}"))?;

    for entry in archive
        .entries()
        .map_err(|e| format!("读取压缩包内容失败：{e}"))?
    {
        let mut entry = entry.map_err(|e| format!("解析压缩包条目失败：{e}"))?;
        let raw_path = entry
            .path()
            .map_err(|e| format!("读取压缩包路径失败：{e}"))?
            .into_owned();
        let mut components = raw_path.components();
        // Strip top-level directory inside tar (e.g. sherpa-onnx-funasr-nano-int8-2025-12-30/)
        components.next();
        let rel: PathBuf = components
            .filter(|c| matches!(c, std::path::Component::Normal(_)))
            .collect();
        if rel.as_os_str().is_empty() {
            continue;
        }
        let target = dest_dir.join(&rel);
        if entry.header().entry_type().is_dir() {
            fs::create_dir_all(&target).map_err(|e| format!("创建目录失败：{e}"))?;
        } else if entry.header().entry_type().is_file() {
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).map_err(|e| format!("创建目录失败：{e}"))?;
            }
            entry
                .unpack(&target)
                .map_err(|e| format!("解压模型文件失败：{e}"))?;
        }
    }
    Ok(())
}

#[tauri::command]
pub(crate) fn local_asr_status(model_id: Option<String>) -> LocalAsrStatus {
    status_snapshot(LocalModelKind::from_id(model_id.as_deref()))
}

#[tauri::command]
pub(crate) fn cancel_local_asr_download(model_id: Option<String>) -> Result<(), String> {
    let kind = LocalModelKind::from_id(model_id.as_deref());
    if let Ok(guard) = download_states().lock() {
        if let Some(st) = guard.get(&kind) {
            if let Some(flag) = st.cancel_flag.as_ref() {
                flag.store(true, Ordering::Relaxed);
            }
        }
    }
    Ok(())
}

#[tauri::command]
pub(crate) fn delete_local_asr_model(model_id: Option<String>) -> Result<LocalAsrStatus, String> {
    let kind = LocalModelKind::from_id(model_id.as_deref());
    if let Ok(guard) = download_states().lock() {
        if guard.get(&kind).is_some_and(|s| s.downloading || s.extracting) {
            return Err("模型正在下载或解压中，请先取消".into());
        }
    }
    unload_recognizer(Some(kind));
    let dir = model_dir_for(kind);
    if dir.exists() {
        fs::remove_dir_all(&dir).map_err(|err| format!("删除本地模型失败：{err}"))?;
    }
    if let Ok(mut guard) = download_states().lock() {
        guard.remove(&kind);
    }
    Ok(status_snapshot(kind))
}

#[tauri::command]
pub(crate) async fn download_local_asr_model(
    app: AppHandle,
    model_id: Option<String>,
) -> Result<LocalAsrStatus, String> {
    let kind = LocalModelKind::from_id(model_id.as_deref());
    if is_installed(kind) {
        return Ok(status_snapshot(kind));
    }

    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut guard = download_states()
            .lock()
            .map_err(|_| "下载状态锁异常".to_string())?;
        let entry = guard.entry(kind).or_default();
        if entry.downloading || entry.extracting {
            return Err("本地模型正在下载中".into());
        }
        entry.downloading = true;
        entry.extracting = false;
        entry.downloaded_bytes = 0;
        entry.total_bytes = kind.expected_bytes();
        entry.error = None;
        entry.cancel_flag = Some(cancel.clone());
    }
    emit_progress(&app, kind);

    let dir = model_dir_for(kind);
    if let Err(err) = fs::create_dir_all(&dir) {
        if let Ok(mut guard) = download_states().lock() {
            if let Some(st) = guard.get_mut(&kind) {
                st.downloading = false;
                st.cancel_flag = None;
                st.error = Some(format!("无法创建模型目录：{err}"));
            }
        }
        emit_progress(&app, kind);
        return Err(format!("无法创建模型目录：{err}"));
    }

    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .build()
        .map_err(|err| format!("创建下载客户端失败：{err}"))?;

    let result = match kind {
        LocalModelKind::SenseVoice => async {
            let (model_path, tokens_path) = sensevoice_paths();
            let token_urls: Vec<String> = SENSEVOICE_MIRRORS
                .iter()
                .map(|m| format!("{m}/{SENSEVOICE_TOKENS_FILE}"))
                .collect();
            let model_urls: Vec<String> = SENSEVOICE_MIRRORS
                .iter()
                .map(|m| format!("{m}/{SENSEVOICE_MODEL_FILE}"))
                .collect();
            let tokens_bytes = download_url_list_to_file(
                &client,
                kind,
                &token_urls,
                &tokens_path,
                SENSEVOICE_MIN_TOKENS_BYTES,
                0,
                false,
                &cancel,
                &app,
            )
            .await?;
            let _model_bytes = download_url_list_to_file(
                &client,
                kind,
                &model_urls,
                &model_path,
                SENSEVOICE_MIN_MODEL_BYTES,
                tokens_bytes,
                true,
                &cancel,
                &app,
            )
            .await?;
            Ok::<(), String>(())
        }
        .await,
        LocalModelKind::FunAsrNano => async {
            let archive_path = dir.join(FUNASR_ARCHIVE_NAME);
            let urls: Vec<String> = FUNASR_MIRRORS.iter().map(|s| (*s).to_string()).collect();
            download_url_list_to_file(
                &client,
                kind,
                &urls,
                &archive_path,
                500_000_000,
                0,
                true,
                &cancel,
                &app,
            )
            .await?;
            if let Ok(mut guard) = download_states().lock() {
                if let Some(st) = guard.get_mut(&kind) {
                    st.extracting = true;
                }
            }
            emit_progress(&app, kind);

            let archive_clone = archive_path.clone();
            let dir_clone = dir.clone();
            let extract_res = tokio::task::spawn_blocking(move || {
                let res = extract_tar_bz2_strip_top(&archive_clone, &dir_clone);
                let _ = fs::remove_file(&archive_clone);
                res
            })
            .await
            .map_err(|e| format!("解压线程异常：{e}"))?;
            extract_res?;
            if !is_installed(kind) {
                return Err("模型解压后缺少必要文件，请重试".into());
            }
            Ok::<(), String>(())
        }
        .await,
    };

    if let Ok(mut guard) = download_states().lock() {
        if let Some(st) = guard.get_mut(&kind) {
            st.downloading = false;
            st.extracting = false;
            st.cancel_flag = None;
            match &result {
                Ok(()) => st.error = None,
                Err(err) => {
                    st.error = if err == "已取消下载" {
                        None
                    } else {
                        Some(err.clone())
                    };
                }
            }
        }
    }
    emit_progress(&app, kind);

    match result {
        Ok(()) => Ok(status_snapshot(kind)),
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
    fn formats_funasr_hotwords_cleanly() {
        let words = vec![
            "WithType".into(),
            "withtype".into(),
            "DeepSeek".into(),
            "Fast,API".into(),
            "".into(),
        ];
        assert_eq!(
            format_funasr_hotwords(&words),
            Some("WithType,DeepSeek,Fast API".into())
        );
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
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&16000u32.to_le_bytes());
        wav.extend_from_slice(&32000u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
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
