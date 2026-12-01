# Private Installer Implementation Plan

后续发布入口与目录保留规则以 [双版本发布流程](2026-10-14-dual-release.md) 为准。原单独私有打包脚本已合并为公私共用的 `package-installer-windows.ps1`。

**Goal:** Distribute one private NSIS EXE that installs WithType, imports model settings and credentials for the installing Windows user, then offers to open the app.

**Implementation:** Use Tauri's `bundle` command against a copy of the latest release executable in an isolated, ignored target directory. Apply a private-only `installerHooks` override. The post-install hook runs the existing PowerShell importer synchronously without a console and stops installation completion if import fails. Keep the standard installer and application identity unchanged.

**Tech Stack:** Tauri 2 bundler, NSIS, PowerShell 5.1, Node tests.

- [x] Add a compiled NSIS integration test using dummy credentials and a temporary settings path. Check fresh import, preservation of unrelated preferences, failure exit code, and suppression of the success step on failure.
- [x] Add `scripts/private-models.nsh`: reject a running app before replacement, extract the private profile into the installer temporary directory, call the importer, delete temporary profile/script on success and error, and report a failure without printing secret-bearing output.
- [x] Add `scripts/package-private-windows.ps1`: validate input files and profile; copy the release executable and loader into a unique staging target; invoke `tauri bundle --bundles nsis --config ...`; copy the result to an explicitly private output directory and package it with Chinese instructions. Keep all private inputs and output outside Git.
- [x] Produce the actual private EXE and ZIP using the existing ignored private profile and latest compiled release. Verify ZIP membership and checksums. Run unit tests and the compiled installer-hook integration test. Do not install over the user's active application for testing.
- [x] Document rebuild commands, installation order, failure recovery, and the distinction between the private installer and the credential-free public app.

Validation on 2026-10-14: 232 unit tests and 4 compiled NSIS hook integration tests passed. Private installer and ZIP were generated and ZIP member hashes verified. Source release SHA-256: `19C1BFA3CA7A0816B3F6033EA8A8BDAD26822922A17B4892DC641A65F9F24977`. Full installation on a clean Windows account has not been exercised; integration fixtures isolate the same real hooks and importer from the existing installation.
