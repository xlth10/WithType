# Windows 自动插入的光标范围误判修复

用户现象：ChatGPT、飞书转写后没有输入，弹出结果卡片。当前机器日志中存在
`Ready` 捕获后 `ContentChanged` 拦截，`sent_events=0`；另有 `FocusChanged`
拦截，本轮未证明该类焦点变化属于误判。

## 确认的根因

实际 Edge UIA 复现：输入框与选区保持不变，仅更新框外兄弟节点，旧代码的
`witness(256)` 就发生变化。`MoveEndpointByUnit` 可以越过编辑元素的
`DocumentRange`，把页面上下文纳入前后文。18 字符的编辑框曾取得 52/61 字节
的前后文，导致整个投递链将无关页面刷新解释为光标附近被修改。

修复将选区和扩展前后文限制在当前编辑范围。当前元素及 focused child 使用
自身 DocumentRange；借用外部文字容器时使用原输入元素的 TextChild.TextRange
或 RangeFromChild。全文回退也使用同一范围，且按 UTF-16 检查读取上限。
密码、只读、控件身份、焦点、选区及框内内容保护继续生效。

投递日志新增 `native_focus`、`uia_focus`、`selection`、`witness`、
`field_content` 阶段。只记录状态及前文/选中/后文是否变化，不记录正文。

## 验证

- 修复前：独立 Edge 的 textarea、role=textbox contenteditable、普通
  contenteditable 在框外节点更新后全部出现内容凭据变化，回归断言失败。
- 修复后：`tests/windows-cursor/verify.py` 的 10 组真实 UIA 场景通过；
  框外更新不再拦截，框内改写、光标移动及切换输入框仍被识别。
- 前端全量单元测试：336 通过。
- Rust 单元测试：106 通过，1 个使用桌面剪贴板的测试按原约定忽略。
- 正式 `npm run desktop:build -- --target x86_64-pc-windows-gnu` 成功：
  同时生成并验证公版、私有版；视觉资源校验、5 项 NSIS 安装集成测试通过。
  两版 source/installer/archive SHA-256 与回执一致，`.candidate`/`.previous`
  已清理；固定发布目录为 `dist/windows/current/public/` 和 `private/`。

实机回归及发布校验结果保存在 `docs/verification/cursor-2026-10-29/`。
本轮没有覆盖安装或停止用户当前运行的 WithType，安装修复版后才会影响实际使用。

测试脚本与能力边界见 `tests/windows-cursor/README.md`。它不向真实聊天窗口
注入文字，因此不能据此声称 ChatGPT、飞书所有版本均已端到端验收。
