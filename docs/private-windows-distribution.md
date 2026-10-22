# Windows 双版本分发流程

每次正式构建同时产生公版、私有版。两版使用同一份已编译 EXE；公版由用户配置模型，私有版在安装时自动导入指定的模型与 API 密钥。默认分发格式是 NSIS 安装程序和 ZIP，公版另外提供便携 ZIP。

## 固定目录与保留规则

```text
private/withtype-model-profile.json        # 构建输入，不在 Git 中
dist/windows/
  current/
    public/
      WithType-public-setup.exe
      withtype-public-windows-x64.zip
      withtype-public-windows-x64.zip.sha256
      withtype-windows-x64-portable.zip
      withtype-windows-x64-portable.zip.sha256
      README.txt
      build-receipt.json
    private/
      WithType-private-setup.exe
      withtype-private-windows-x64.zip
      withtype-private-windows-x64.zip.sha256
      README.txt
      build-receipt.json
    verification.json
```

产物名字固定。版本号、源 EXE 哈希和安装包/ZIP 哈希记录在收据中，不另建日期或版本号目录。只有 `current` 是正式发布版本。

1. 在 `.candidate` 创建公版、私有版和便携包。
2. 校验 ZIP 内每个文件的哈希，运行单元测试、前端资源校验、真实 NSIS 安装步骤集成测试。
3. 确认两版 EXE 来源哈希、版本一致后，将旧 `current` 临时移到 `.previous`，再将 `.candidate` 改为 `current`。
4. 替换成功后删除 `.previous`；替换失败则恢复旧 `current`。下次运行会恢复发生在两次重命名之间的中断。
5. 本轮打包缓存与失败的 `.candidate` 在退出时清理。构建锁阻止两次发布同时修改目录。

不清理 `private/`、源码、用户配置、录音历史或 `src-tauri/target` 增量编译缓存。不要把真实模型配置放在发布目录，也不要使用低层打包脚本直接覆盖 `current`。

## 完整构建

在本地准备 `private/withtype-model-profile.json`，格式见 `scripts/withtype-model-profile.example.json`。自定义位置可设置 `WITHTYPE_PRIVATE_PROFILE`，该文件必须位于发布目录外。

GNU 构建运行 `./build-local.sh`，或在已经配置好 GNU 工具链的终端运行：

```powershell
npm run desktop:build -- --target x86_64-pc-windows-gnu
```

MSVC 构建在已准备 Visual C++ Build Tools 和 Rust 的终端运行：

```powershell
npm run desktop:build -- --target x86_64-pc-windows-msvc
```

统一入口依次执行 Rust 测试、Tauri 编译、生产资源测试和双版本打包/验证。普通编译不在 `target/bundle` 下生成重复安装包；安装包只在发布流程的临时目录创建。

## 仅对已编译版本重新打包

```powershell
npm run desktop:package -- -ReleaseDir src-tauri\target\x86_64-pc-windows-gnu\release -Target x86_64-pc-windows-gnu
```

此命令不重新编译 Rust，仍同时构建两版并执行发布前测试。应传入已经验证过的 release EXE，不能用它替代完整源码构建验收。

## 用户安装

公版：解压后运行 `WithType-public-setup.exe`，然后填写自己的模型服务。

私有版：先从托盘退出正在运行的 WithType；解压后运行 `WithType-private-setup.exe`，安装器自动导入模型和密钥，再显示完成页供用户运行应用，无需单独执行 BAT。保留标准 NSIS 的卸载入口。模型导入失败时显示错误并阻止完成/自动运行步骤，用户可重新运行安装器。

普通设置合并到当前 Windows 用户的 `settings.json`，保留快捷键等偏好；密钥写入 Windows 凭据管理器，输入框不回显。凭据写入组件在分发者打包时编译为 AnyCPU 的 `WithTypeCredentialWriter.dll`，随私有安装器临时解包；目标电脑只加载 DLL，不再临时编译 C# 或调用 `csc.exe`。临时配置、PowerShell 脚本和 DLL 在导入后清理，公版不嵌入这些私有导入资源。

模型导入失败时，弹窗显示失败阶段和错误代码，诊断保存在 `%LOCALAPPDATA%\WithType\installer-model-import.log`。代码 10 表示配置校验失败，20 表示读取已有设置失败，30 表示加载预编译凭据组件失败，31/32 表示写入语音/文字模型凭据失败，40 表示保存设置失败。诊断只包含阶段、异常类型、数值错误代码和 PowerShell 环境，不记录异常原文、配置内容或密钥。无法启动 PowerShell、脚本未能执行或超时也会保留进程错误代码。再次导入前清除旧诊断，避免误用上次失败记录。

开发时直接调用导入脚本，可通过 `-CredentialWriterPath` 指向已经编译的 DLL。旧 BAT 工具默认从相邻目录加载 DLL；可在开发机执行 `powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts/build-credential-writer.ps1 -OutputPath scripts/WithTypeCredentialWriter.dll` 准备该文件。正式用户仍使用完整私有安装器。

私有 EXE 包含可提取的密钥，只发给指定用户。公版不嵌入私有配置；真实私有 JSON、安装包和 ZIP 不提交 Git。

## CI 与测试

GitHub Actions 使用相同构建入口，需设置 `WITHTYPE_PRIVATE_MODEL_PROFILE_JSON` Secret。CI 构建两版，但只上传公版，产物保留 7 天；私有包和输入在工作完成后清理。私有版通过本机构建后定向分发。

```powershell
node --test tests\windows-release.test.mjs
node --test tests\private-installer.integration.mjs
npm test
```

发布测试用临时目录检查替换和失败保留行为；安装测试编译并执行真正的 NSIS 测试程序，使用独立测试凭据，不覆盖本机现有安装。全新 Windows 机器的完整安装验收仍需在目标机器上进行。
