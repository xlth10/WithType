WithType 私有版安装说明

1. 将 ZIP 完整解压到本机文件夹。
2. 如果 WithType 已经运行，请先从右下角系统托盘退出。
3. 双击名称包含 private-setup 的 EXE，按安装向导完成安装。
4. 安装程序会自动导入语音模型、文字模型及 API 密钥。
5. 完成后选择运行 WithType。在“模型配置”中确认模型名称，并点击测试服务。

不需要单独运行 BAT，也不需要重复填写密钥。
密钥输入框保持空白是正常行为，已保存密钥不会回显。
模型配置按 Windows 用户保存，请使用平时运行 WithType 的账户安装。
如提示配置导入失败，请记录弹窗中的错误代码，并将以下诊断文件发给分发者：
%LOCALAPPDATA%\WithType\installer-model-import.log
诊断只记录失败阶段、系统错误代码和 PowerShell 环境，不含 API 密钥。
卸载入口位于 Windows 设置 → 应用 → 已安装的应用 → WithType。
新电脑如缺少 WebView2，安装程序需要联网下载该运行组件。

本包仅供指定用户使用，包含可被提取的 API 密钥，请勿公开传播。
