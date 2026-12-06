<div align="center">

# WithType

**Local-First, Vocabulary-Aware AI Voice Dictation for macOS & Windows**

[简体中文](README.md) · [English](README.en.md)

[![License: MIT](https://img.shields.io/badge/License-MIT-365a42?style=flat-square)](LICENSE)
[![macOS](https://img.shields.io/badge/macOS-Apple%20Silicon-252b22?style=flat-square)](docs/macos-build.md)
[![Windows](https://img.shields.io/badge/Windows-x64-365a42?style=flat-square)](docs/private-windows-distribution.md)
[![Offline ASR](https://img.shields.io/badge/Offline%20ASR-FunASR--Nano%20%2F%20SenseVoice-252b22?style=flat-square)](#features)
[![Suite: WithPin](https://img.shields.io/badge/Suite-WithPin-365a42?style=flat-square)](../withpin/README.en.md)

[Features](#features) · [Trailer](#video-trailer) · [Quick Start](#quick-start) · [Development](#development--build) · [License](#license)

<br />

![WithType Desktop UI Showcase](docs/media/showcase-strip.png)

</div>

**WithType** is a local-first AI voice dictation app built for calm, fast desktop writing. Press a global shortcut in any application, speak naturally, and drop clean, properly spaced text straight into your active cursor—complete with **100% offline speech recognition**, **auto-learning personal vocabulary**, and seamless **[WithPin](../withpin/README.en.md)** task capture.

---

## Video Trailer

<div align="center">
  <a href="promo-video/WithType-19.4s-Vertical-AppOpening-Soft.mp4" title="Watch full 1080×1920 60fps promo video with audio">
    <img src="docs/media/promo-preview.gif" alt="WithType Promo Video Preview" width="320" />
  </a>
  <br />
  <sub>Click the preview above to watch the full video with audio: <code>promo-video/WithType-19.4s-Vertical-AppOpening-Soft.mp4</code></sub>
</div>

---

## Features

* **Dual Offline ASR Engines — Audio Stays on Device**
  * **FunASR-Nano (INT8 · Qwen3-0.6B)**: Tuned for Chinese–English code-switching and technical terms, with **native personal dictionary hotword biasing**.
  * **SenseVoice-Small (INT8)**: Lightweight (~228 MB) engine delivering millisecond-level local transcription.
  * Also supports on-device **Apple Speech** on macOS and any **OpenAI-compatible ASR / LLM endpoint (BYOM)**.
* **Disfluency Cleanup & Bilingual Typography**
  * Removes filler words, hesitations, and mid-sentence restarts while preserving original intent and formatting clean spacing between CJK characters, English identifiers, and numbers.
  * Four instant output modes: **Raw / Light Clean / Smart Polish / Custom Template**.
* **Auto-Learning Personal Dictionary**
  * Correct a mistranscribed name or term right inside your target app (`we type → WithType`), and WithType learns it for future ASR biasing and text correction—with CSV import/export support.
* **Single-Modifier Hotkeys & Ink Bead HUD**
  * Supports macOS single-modifier triggers (`Right ⌥`, `Right ⌘`, etc.) with tap-to-toggle or hold-to-talk gestures.
  * Warm-paper **5-bead Ink Motion** floating HUD with non-destructive paste that restores your previous clipboard afterward.
* **Speak-to-Ask & WithPin Integration**
  * Ask AI about any selected text on screen in a floating answer card, or dictate tasks straight into [WithPin](../withpin/README.en.md).

---

## Quick Start

### Default Shortcuts

| Entry | Default Shortcut | Purpose |
| :--- | :--- | :--- |
| **Dictate** | `Ctrl+Alt+Space` / Single Modifier | Dictate directly into the active cursor in any app |
| **Speak-to-Ask** | `Ctrl+Alt+Shift+Space` | Ask AI with optional selected text context |
| **Action / Template** | `Ctrl+Alt+Shift+T` | Translate, run built-in/custom templates, or create a WithPin todo |
| **Copy Last Result** | `Ctrl+Alt+V` | Re-copy the latest dictation output |

### Privacy & Security

* All API credentials are stored securely in the OS credential store (macOS Keychain / Windows Credential Manager)—never in plaintext settings files.
* History is encrypted locally on disk with configurable retention and automatic cleanup for recoverable audio.

---

## Development & Build

### Prerequisites

* **Node.js** 22+
* **Rust** (stable toolchain)
* **macOS**: Xcode Command Line Tools
* **Windows**: Visual Studio C++ Build Tools (MSVC) or MSYS2 MinGW-w64 + WebView2 Runtime

### Commands

```bash
# 1. Install dependencies
npm ci

# 2. Run in development mode
npm run tauri dev

# 3. Build signed macOS app bundle (dist/macos/WithType.app)
bash ./build-macos.sh

# 4. Run tests and appearance verification
npm test
npm run build
npm run verify:appearance
cargo test --manifest-path src-tauri/Cargo.toml
```

> **Windows Builds**: Run `npm run desktop:build` for full release packaging. For offline/intranet Windows builds, set `SHERPA_ONNX_ARCHIVE_DIR` to a local cache containing the prebuilt `sherpa-onnx` static archive. See [Windows Distribution](docs/private-windows-distribution.md) and [macOS Build Guide](docs/macos-build.md).

---

## License

This project is licensed under the **[MIT License](LICENSE)**.

Vocabulary extraction and phonetic matching draw from [Typefree](https://github.com/kdsz001/typefree) (GPL-3.0), and local inference is powered by [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx). See [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) for complete third-party notices.
