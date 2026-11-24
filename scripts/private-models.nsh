; Included only by package-private-windows.ps1, never by the public installer.
!define WITHTYPE_PRIVATE_PROFILE "$%WITHTYPE_PRIVATE_PROFILE%"
!define WITHTYPE_PRIVATE_IMPORTER "$%WITHTYPE_PRIVATE_IMPORTER%"
!define WITHTYPE_PRIVATE_CREDENTIAL_WRITER "$%WITHTYPE_PRIVATE_CREDENTIAL_WRITER%"
!if "${WITHTYPE_PRIVATE_PROFILE}" == ""
  !error "A private model profile is required."
!endif
!if "${WITHTYPE_PRIVATE_IMPORTER}" == ""
  !error "The model importer is required."
!endif
!if "${WITHTYPE_PRIVATE_CREDENTIAL_WRITER}" == ""
  !error "The precompiled credential writer is required."
!endif
; Compile-time override for isolated integration tests, not a runtime option.
!ifndef WITHTYPE_PROVISION_ARGUMENTS
  !define WITHTYPE_PROVISION_ARGUMENTS ""
!endif
!ifndef WITHTYPE_PROVISION_DIAGNOSTIC_PATH
  !define WITHTYPE_PROVISION_DIAGNOSTIC_PATH "$LOCALAPPDATA\WithType\installer-model-import.log"
!endif

!define MUI_WELCOMEPAGE_TITLE "WithType 私有版安装"
!define MUI_WELCOMEPAGE_TEXT "此安装包将安装 WithType，并为当前 Windows 用户配置预设模型。$\r$\n$\r$\n请先结束录音，并从系统托盘退出 WithType。安装成功后，即可打开应用使用。"
!define MUI_FINISHPAGE_TEXT "WithType 与预设模型配置已安装完成。$\r$\n$\r$\nAPI 密钥保存在 Windows 凭据管理器中，应用里的密钥输入框仍会保持空白。"

!macro NSIS_HOOK_PREINSTALL
  !if "${INSTALLMODE}" != "currentUser"
    !error "Private model provisioning requires currentUser installation."
  !endif
  ; Do not let Tauri's default process check kill an active recording.
  private_check_running:
    nsis_tauri_utils::FindProcessCurrentUser "${MAINBINARYNAME}.exe"
    Pop $0
    ${If} $0 = 0
      IfSilent private_running_abort
      MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "WithType 仍在运行。请从系统托盘退出后点击“重试”。" IDRETRY private_check_running
      private_running_abort:
        SetErrorLevel 1
        Abort "请先从系统托盘退出 WithType，再运行私有安装包。"
    ${EndIf}
!macroend

!macro NSIS_HOOK_POSTINSTALL
  InitPluginsDir
  SetOutPath "$PLUGINSDIR"
  SetDetailsPrint none
  File /oname=withtype-model-profile.json "${WITHTYPE_PRIVATE_PROFILE}"
  File /oname=provision-withtype-models.ps1 "${WITHTYPE_PRIVATE_IMPORTER}"
  File /oname=WithTypeCredentialWriter.dll "${WITHTYPE_PRIVATE_CREDENTIAL_WRITER}"
  SetDetailsPrint both
  DetailPrint "正在导入预设模型与 API 密钥…"
  Delete "${WITHTYPE_PROVISION_DIAGNOSTIC_PATH}"
  nsExec::ExecToStack /TIMEOUT=120000 '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$PLUGINSDIR\provision-withtype-models.ps1" -ProfilePath "$PLUGINSDIR\withtype-model-profile.json" -DiagnosticPath "${WITHTYPE_PROVISION_DIAGNOSTIC_PATH}" ${WITHTYPE_PROVISION_ARGUMENTS}'
  Pop $0
  Pop $1
  ; PowerShell errors can contain profile contents. Never echo its output.
  StrCpy $1 ""
  Delete "$PLUGINSDIR\withtype-model-profile.json"
  Delete "$PLUGINSDIR\provision-withtype-models.ps1"
  Delete "$PLUGINSDIR\WithTypeCredentialWriter.dll"
  SetOutPath "$INSTDIR"
  ${If} $0 != "0"
    StrCpy $2 "Windows PowerShell 未能完成模型导入。"
    ${Switch} $0
      ${Case} "10"
        StrCpy $2 "安装包内的模型配置校验失败。"
        ${Break}
      ${Case} "20"
        StrCpy $2 "无法读取当前用户的 WithType 设置。"
        ${Break}
      ${Case} "30"
        StrCpy $2 "Windows 无法初始化凭据写入组件。"
        ${Break}
      ${Case} "31"
      ${Case} "32"
        StrCpy $2 "无法将 API 密钥写入 Windows 凭据管理器。"
        ${Break}
      ${Case} "40"
        StrCpy $2 "无法保存当前用户的 WithType 模型设置。"
        ${Break}
      ${Case} "error"
        StrCpy $2 "无法启动 Windows PowerShell。"
        ${Break}
      ${Case} "timeout"
        StrCpy $2 "模型配置导入超时。"
        ${Break}
    ${EndSwitch}
    IfFileExists "${WITHTYPE_PROVISION_DIAGNOSTIC_PATH}" private_diagnostic_saved
      CreateDirectory "$LOCALAPPDATA\WithType"
      FileOpen $3 "${WITHTYPE_PROVISION_DIAGNOSTIC_PATH}" w
      IfErrors private_diagnostic_saved
        FileWrite $3 "stage=process; exit=$0"
        FileClose $3
    private_diagnostic_saved:
    DetailPrint "$2 错误代码：$0。"
    DetailPrint "诊断文件：${WITHTYPE_PROVISION_DIAGNOSTIC_PATH}"
    SetErrorLevel 1
    IfSilent +2
      MessageBox MB_OK|MB_ICONSTOP "WithType 已安装，但模型配置导入失败。$\r$\n$\r$\n$2 错误代码：$0。$\r$\n$\r$\n请将以下诊断文件发给分发者（不含 API 密钥）：$\r$\n${WITHTYPE_PROVISION_DIAGNOSTIC_PATH}"
    Abort "模型导入失败，未启动 WithType。"
  ${EndIf}
  DetailPrint "预设模型已配置完成。"
!macroend
