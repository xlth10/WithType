# 输入恢复与终端投递实施计划

目标：语音结果就绪后等待用户切回原输入框，再执行一次粘贴；快捷短语支持 CMD 和 Windows Terminal。

沿用 Windows input-delivery 单线程及原目标、选区、内容凭据。最多保留一个待输入任务，等待 2 分钟；取消、新任务、剪贴板更新、内容改变和超时均结束等待。使用现有浮层表达等待，不激活新的结果窗口。终端仅针对明确识别的 ConsoleWindowClass / CASCADIA_HOSTING_WINDOW_CLASS 兼容，不把终端输出区的只读属性当作不可输入。

- [x] 增加先失败的 Rust 等待策略测试及前端 pending 状态测试。
- [x] delivery/policy.rs：定义等待判定、终端粘贴类型；覆盖取消、超时、剪贴板变化和只投递一次。
- [x] delivery/platform.rs：保留 Target，worker 定时复核后调用原投递流程；终端使用 Ctrl+V / Ctrl+Shift+V，不发送 Enter。
- [x] delivery/platform.rs：按窗口类识别终端，保持目标窗口与进程校验；兼容仅在即时快捷短语启用。
- [x] delivery.rs、lib.rs：快捷短语采用同一终端路径，区分已发送与已确认。
- [x] dictation/delivery.js、App.jsx：pending 契约、等待浮层、取消、按 requestId 更新历史，迟到事件不覆盖新任务。
- [x] 运行 Rust / 前端测试，真实 Edge 切换与终端 fixture，构建公版及私有版，记录验证范围。

验证命令：`node --test tests/delivery.test.mjs`；配置现有 GNU 工具链后 `cargo test --manifest-path src-tauri/Cargo.toml --target x86_64-pc-windows-gnu --lib`；`python tests/windows-cursor/verify.py`；`npm run desktop:build -- --target x86_64-pc-windows-gnu`。
