<div align="center">

# WithType

**本地优先、懂你词库的桌面 AI 语音输入法**

[简体中文](README.md) · [English](README.en.md)

[![License: MIT](https://img.shields.io/badge/License-MIT-365a42?style=flat-square)](LICENSE)
[![macOS](https://img.shields.io/badge/macOS-Apple%20Silicon-252b22?style=flat-square)](docs/macos-build.md)
[![Windows](https://img.shields.io/badge/Windows-x64-365a42?style=flat-square)](docs/private-windows-distribution.md)
[![Offline ASR](https://img.shields.io/badge/Offline%20ASR-FunASR--Nano%20%2F%20SenseVoice-252b22?style=flat-square)](#核心特性)
[![Suite: WithPin](https://img.shields.io/badge/Suite-WithPin-365a42?style=flat-square)](../withpin/README.md)

[核心特性](#核心特性) · [视频演示](#视频演示) · [快速开始](#快速开始) · [开发构建](#开发与构建) · [开源协议](#开源协议)

<br />

![WithType 桌面应用核心界面四连览](docs/media/showcase-strip.png)

</div>

**WithType（有下文）** 是一款为桌面效率工作流打造的 AI 语音输入工具。在任意应用中按一次快捷键即可开口说话，松手自动去除「嗯、那个」等口语赘词、规范中英混排空格与技术专有名词，并将成稿精准落入当前光标位置。支持 **完全本地离线识别**、**改字自动学词** 与 **[WithPin](../withpin/README.md)** 待办联动。

---

## 视频演示

<div align="center">
  <a href="promo-video/WithType-19.4s-Vertical-AppOpening-Soft.mp4" title="点击观看完整 1080×1920 60fps 有声宣传片">
    <img src="docs/media/promo-preview.gif" alt="WithType 产品宣传片预览" width="320" />
  </a>
  <br />
  <sub>点击动图观看完整高清有声宣传片：<code>promo-video/WithType-19.4s-Vertical-AppOpening-Soft.mp4</code></sub>
</div>

---

## 核心特性

* **双本地离线识别引擎，音频不出本机**
  * **FunASR-Nano (INT8 · Qwen3-0.6B)**：针对中文、英文及中英混说优化，支持将个人词典热词原生注入本地 ASR。
  * **SenseVoice-Small (INT8)**：约 228 MB 轻量级模型，纯中文日常听写毫秒级出字。
  * 同时支持 macOS 原生 **Apple Speech**，以及任意 **OpenAI 兼容云端语音 / 文字模型（BYOM）**。
* **自然口语整理与中英混排**
  * 自动清理重复半句、停顿垫词与口水词，修正标点并规范 CJK 与英文/数字间的半角空格（Pangu 排版）。
  * 支持 **保留原文 / 轻度整理 / 自动整理 / 自定义模板** 四种输出风格切换。
* **越用越懂你的自动学词词典**
  * 粘贴落笔后，在原输入框随手修正专有名词（如 `we type → WithType`），WithType 会自动记忆并用于后续识别热词与纠偏；支持热词与明确替换规则分离管理及 CSV 导入导出。
* **单修饰键触发与墨珠 HUD**
  * macOS 支持 `Right ⌥` / `Right ⌘` 等单键「轻按开关 / 长按松开即停」混合触发手势。
  * 全程配备暖纸质感 **5 颗墨珠（Ink Beads）** 悬浮胶囊，粘贴后自动无痕还原用户原有剪贴板。
* **随心问与 WithPin 联动**
  * 选中屏幕任意文字按下「随心问」快捷键，直接语音提问并在悬浮卡片内追问；通过「口述待办」将语音直接沉淀为 [WithPin](../withpin/README.md) 桌边任务。

---

## 快速开始

### 快捷键一览

| 入口 | 默认快捷键 | 说明 |
| :--- | :--- | :--- |
| **语音输入** | `Ctrl+Alt+Space` / 自定义单修饰键 | 任意应用中开口口述并自动落笔 |
| **随心问** | `Ctrl+Alt+Shift+Space` | 可携带当前选中文本向 AI 提问 |
| **动作 / 模板** | `Ctrl+Alt+Shift+T` | 翻译、内置模板（邮件/汇报/纪要/需求）或生成 WithPin 待办 |
| **复制上次结果** | `Ctrl+Alt+V` | 一键重新复制最近一次成稿 |

### 隐私与数据安全

* 所有 API 密钥均加密保存在系统凭据库（macOS Keychain / Windows Credential Manager），绝不写入明文配置文件。
* 历史记录在本机加密存储，支持保留期限配置与待处理录音自动清理。

---

## 开发与构建

### 环境要求

* **Node.js** 22+
* **Rust** (stable toolchain)
* **macOS**：Xcode Command Line Tools
* **Windows**：Visual Studio C++ Build Tools (MSVC) 或 MSYS2 MinGW-w64 + WebView2 Runtime

### 本地运行与打包

```bash
# 1. 安装依赖
npm ci

# 2. 启动开发模式
npm run tauri dev

# 3. 构建并签名 macOS 应用（产物位于 dist/macos/WithType.app）
bash ./build-macos.sh

# 4. 运行测试与外观基线校验
npm test
npm run build
npm run verify:appearance
cargo test --manifest-path src-tauri/Cargo.toml
```

> **Windows 构建参考**：执行 `npm run desktop:build` 进行完整打包与校验；内网离线构建可通过环境变量 `SHERPA_ONNX_ARCHIVE_DIR` 指定预编译 `sherpa-onnx` 静态库缓存目录。详见 [Windows 分发文档](docs/private-windows-distribution.md) 与 [Mac 构建文档](docs/macos-build.md)。

---

## 开源协议

本项目基于 **[MIT License](LICENSE)** 开源。

部分词库学习与近音匹配逻辑参考自 [Typefree](https://github.com/kdsz001/typefree)（GPL-3.0），本地语音推理基于 [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx)。完整第三方依赖与许可声明请参阅 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。
