# Windows 光标回归

运行 `python tests/windows-cursor/verify.py`。需要 Windows、Edge、Python 的
`pywin32` / `websocket-client`，以及已缓存依赖的 Rust GNU 工具链。可用
`WITHTYPE_MINGW_DIR` 指定 MinGW，或用 `WITHTYPE_CURSOR_TARGET` 选择 MSVC。

测试在独立 Edge 用户目录打开本地测试页，直接编译并调用产品的 `uia.rs`
和投递策略。它只读取固定测试内容，不读取聊天记录、不操作剪贴板、不发送按键。
运行时测试窗口需要保持前台。构建缓存、浏览器目录和结果均写入
`src-tauri/target/cursor-regression/`。

10 个场景覆盖 textarea、带/不带 textbox role 的 contenteditable、空输入框、
首尾光标、选区及中文 emoji。每个场景验证框外动态文字不改变内容凭据、框内
改写仍改变凭据、光标移动仍改变选区、切换输入框仍丢失原焦点。具有稳定范围的
场景同时验证插入后的内容确认。

空框和段尾的 Chromium UIA 范围可能在内容变更后重建或包含段落标记，因此测试
不把这些场景的未确认结果当作失败；产品继续保留 `sent` 与 `inserted` 的区别，
不重复发送粘贴。该测试验证真实 UIA 读取与判定，不代替 ChatGPT、飞书的完整
快捷键、录音及 Ctrl+V 验收。

`input_resume.py` 另外验证真实窗口切回和 CMD 短语输入。先运行 Cargo
`test --lib --no-run --message-format=json`，将输出保存为
`src-tauri/target/input-test-build.jsonl`，再执行该脚本。它调用产品的
Target、等待策略和粘贴按键，仅向核验过的隔离测试窗口输入固定文字，
结束时恢复剪贴板；不要与安装器集成测试并行运行。可使用
`--terminal-only` 或 `--browser-only` 分别验证。详细范围见
`docs/windows-input-resume-2026-10-29.md`。
