# WithType Online Updater Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add signed, user-confirmed online updates for the Windows NSIS build, with a quiet startup check, a manual update page, download progress, installation, and automatic restart.

**Architecture:** Tauri's Rust updater plugin owns network checks, signature verification, download, installation, and restart. The React frontend calls two project-local Tauri commands and renders persistent update state; it never receives the updater private key or a raw installer URL. Release artifacts are generated as a static `latest.json` plus the signed NSIS installer and are uploaded to an HTTPS static host.

**Tech Stack:** Tauri 2, `tauri-plugin-updater`, Rust commands/events, React 19, Node test runner, NSIS, static HTTPS hosting.

---

## Approval assumptions

This plan uses these concrete product decisions:

- The production manifest URL is `https://downloads.withtype.app/stable/latest.json`.
- The first updater-capable bootstrap release is `0.2.0`.
- NSIS is the only online-update carrier. MSI and portable ZIP remain manual-download artifacts.
- Updates are checked once after the main frontend hydrates. Network failures during the automatic check are silent.
- Installation always requires a user click. There is no unattended auto-install.
- Windows updater installation mode is `passive`.
- The Tauri updater signing key is separate from Windows Authenticode signing. The updater key is mandatory; Authenticode signing remains a recommended follow-up for SmartScreen reputation.
- The existing `0.1.0` build cannot update itself. Existing testers must manually install `0.2.0` once; releases after that can update online.
- Production updater artifacts are built on a Windows runner with the MSVC linker. The current workstation has Rust 1.98.1, which satisfies the updater plugin's Rust 1.90 minimum, but it does not currently expose `link.exe`; its GNU build remains development-only.

Do not start implementation until the owner confirms the HTTPS hostname. If a different hostname is chosen, replace the production manifest URL consistently in this plan and in the implementation.

## File map

- Create `src-tauri/src/updater.rs`: updater state, check/install commands, progress events, unit-testable progress calculation.
- Modify `src-tauri/src/lib.rs`: register the updater plugin, state, and commands only.
- Modify `src-tauri/Cargo.toml`: add `tauri-plugin-updater = "2"`.
- Modify `src-tauri/tauri.conf.json`: enable updater artifacts, embed the public key, configure the HTTPS endpoint and passive NSIS installation.
- Create `src/update/state.js`: pure update state reducer.
- Create `src/update/useUpdater.js`: Tauri command/event orchestration and one quiet startup check.
- Create `src/components/UpdateSettings.jsx`: current version, manual check, release notes, progress, install action.
- Modify `src/App.jsx`: add the updater hook, sidebar destination, persistent availability badge, and page rendering.
- Modify `src/styles.css`: compact updater status and progress styles.
- Create `tests/update-state.test.mjs`: reducer and progress-state tests.
- Modify `tests/desktop-ui-contract.test.mjs`: source/config contracts for the update page and signed endpoint.
- Create `scripts/update-manifest.mjs`: deterministic static manifest builder.
- Create `scripts/prepare-update-release.mjs`: validate and stage the signed NSIS release.
- Create `tests/update-manifest.test.mjs`: manifest generation and failure-path tests.
- Create `docs/release/online-update.md`: key custody, build, upload, rollback, and bootstrap runbook.
- Modify `README.md`: link the release runbook and identify NSIS as the beta update channel.
- Modify `package.json`, `src-tauri/Cargo.toml`, and `src-tauri/tauri.conf.json`: keep release version `0.2.0` synchronized.

### Task 1: Build and test the static updater manifest

**Files:**
- Create: `scripts/update-manifest.mjs`
- Create: `scripts/prepare-update-release.mjs`
- Create: `tests/update-manifest.test.mjs`

- [ ] **Step 1: Write the failing manifest tests**

```js
import assert from "node:assert/strict";
import { test } from "node:test";
import { buildUpdateManifest } from "../scripts/update-manifest.mjs";

test("builds a Windows x64 static updater manifest", () => {
  assert.deepEqual(buildUpdateManifest({
    version: "0.2.0",
    baseUrl: "https://downloads.withtype.app/stable",
    fileName: "WithType_0.2.0_x64-setup.exe",
    signature: "signed-value",
    notes: "Updater bootstrap",
    pubDate: "2026-10-14T12:00:00Z",
  }), {
    version: "0.2.0",
    notes: "Updater bootstrap",
    pub_date: "2026-10-14T12:00:00Z",
    platforms: {
      "windows-x86_64": {
        url: "https://downloads.withtype.app/stable/v0.2.0/WithType_0.2.0_x64-setup.exe",
        signature: "signed-value",
      },
    },
  });
});

test("rejects non-HTTPS release URLs and empty signatures", () => {
  const base = {
    version: "0.2.0",
    fileName: "WithType_0.2.0_x64-setup.exe",
    notes: "Updater bootstrap",
    pubDate: "2026-10-14T12:00:00Z",
  };
  assert.throws(() => buildUpdateManifest({ ...base, baseUrl: "http://downloads.withtype.app", signature: "sig" }), /HTTPS/);
  assert.throws(() => buildUpdateManifest({ ...base, baseUrl: "https://downloads.withtype.app", signature: "" }), /signature/);
});
```

- [ ] **Step 2: Run the focused test and verify it fails**

Run: `node --test tests/update-manifest.test.mjs`

Expected: FAIL because `scripts/update-manifest.mjs` does not exist.

- [ ] **Step 3: Implement the pure manifest builder**

```js
export function buildUpdateManifest({ version, baseUrl, fileName, signature, notes, pubDate }) {
  if (!/^\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.-]+)?$/.test(version)) throw new Error("version must be SemVer");
  const root = new URL(baseUrl.endsWith("/") ? baseUrl : `${baseUrl}/`);
  if (root.protocol !== "https:") throw new Error("update base URL must use HTTPS");
  if (!signature.trim()) throw new Error("updater signature is empty");
  const url = new URL(`v${version}/${fileName}`, root).toString();
  return {
    version,
    notes: notes.trim(),
    pub_date: pubDate,
    platforms: {
      "windows-x86_64": { url, signature: signature.trim() },
    },
  };
}
```

- [ ] **Step 4: Run the focused test and verify it passes**

Run: `node --test tests/update-manifest.test.mjs`

Expected: 2 tests pass.

- [ ] **Step 5: Add the staging CLI**

Implement `scripts/prepare-update-release.mjs` to:

1. Read the version from `src-tauri/tauri.conf.json`.
2. Assert the same version appears in `package.json` and `src-tauri/Cargo.toml`.
3. Require `--base-url`, `--notes-file`, and optionally `--release-dir`.
4. Locate `WithType_<version>_x64-setup.exe` and its adjacent `.sig` under the NSIS bundle directory.
5. Copy both files to `dist/update/v<version>/`.
6. Write `dist/update/latest.json` using `buildUpdateManifest`.
7. Re-read the written JSON and verify its URL, version, and signature before returning success.

The command contract is:

```powershell
node scripts/prepare-update-release.mjs `
  --base-url https://downloads.withtype.app/stable `
  --notes-file docs/release/notes-0.2.0.md `
  --release-dir src-tauri/target/release/bundle/nsis
```

Expected output tree:

```text
dist/update/
├── latest.json
└── v0.2.0/
    ├── WithType_0.2.0_x64-setup.exe
    └── WithType_0.2.0_x64-setup.exe.sig
```

- [ ] **Step 6: Add CLI failure tests**

Extend `tests/update-manifest.test.mjs` with temporary directories and assert that the CLI logic rejects:

- mismatched versions;
- missing `.sig` files;
- missing NSIS installers;
- HTTP base URLs;
- an empty release-notes file.

- [ ] **Step 7: Run all JavaScript tests**

Run: `npm test`

Expected: all existing tests and the new updater manifest tests pass.

- [ ] **Step 8: Commit the release-manifest unit**

```bash
git add scripts/update-manifest.mjs scripts/prepare-update-release.mjs tests/update-manifest.test.mjs
git commit -m "build: prepare signed updater manifests"
```

### Task 2: Add the Tauri updater backend

**Files:**
- Create: `src-tauri/src/updater.rs`
- Modify: `src-tauri/src/lib.rs`
- Modify: `src-tauri/Cargo.toml`
- Modify: `src-tauri/tauri.conf.json`

- [ ] **Step 1: Generate the updater signing key outside the repository**

Run in PowerShell:

```powershell
npm run tauri signer generate -- -w "$env:USERPROFILE\.tauri\withtype-updater.key"
```

Expected:

- private key: `%USERPROFILE%\.tauri\withtype-updater.key`;
- public key: `%USERPROFILE%\.tauri\withtype-updater.key.pub`.

Back up both files in the approved password manager or encrypted backup. Never commit the private key or its password. Losing the private key permanently prevents updater-capable installed clients from accepting future releases.

- [ ] **Step 2: Write the backend progress unit test first**

Create `src-tauri/src/updater.rs` with a pure helper test:

```rust
#[cfg(test)]
mod tests {
    use super::progress_percent;

    #[test]
    fn progress_is_bounded_and_handles_unknown_lengths() {
        assert_eq!(progress_percent(25, Some(100)), Some(25));
        assert_eq!(progress_percent(150, Some(100)), Some(100));
        assert_eq!(progress_percent(10, None), None);
        assert_eq!(progress_percent(10, Some(0)), None);
    }
}
```

Add `mod updater;` to `src-tauri/src/lib.rs` so the test compiles.

- [ ] **Step 3: Run the focused Rust test and verify it fails**

Run:

```powershell
& "$env:USERPROFILE\.cargo\bin\cargo.exe" test `
  --manifest-path src-tauri/Cargo.toml `
  updater::tests::progress_is_bounded_and_handles_unknown_lengths
```

Expected: FAIL because `progress_percent` is not implemented.

- [ ] **Step 4: Implement updater state, commands, and events**

`src-tauri/src/updater.rs` will contain:

```rust
use std::sync::Mutex;

use serde::Serialize;
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_updater::{Update, UpdaterExt};

#[derive(Default)]
pub struct UpdateState {
    pending: Mutex<Option<Update>>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateMetadata {
    version: String,
    current_version: String,
    notes: Option<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct UpdateProgress {
    downloaded: u64,
    total: Option<u64>,
    percent: Option<u8>,
    finished: bool,
}

fn progress_percent(downloaded: u64, total: Option<u64>) -> Option<u8> {
    let total = total.filter(|value| *value > 0)?;
    Some(((downloaded.saturating_mul(100) / total).min(100)) as u8)
}

#[tauri::command]
pub async fn check_for_update(
    app: AppHandle,
    state: State<'_, UpdateState>,
) -> Result<Option<UpdateMetadata>, String> {
    let update = app
        .updater()
        .map_err(|error| format!("无法初始化更新服务：{error}"))?
        .check()
        .await
        .map_err(|error| format!("检查更新失败：{error}"))?;
    let metadata = update.as_ref().map(|item| UpdateMetadata {
        version: item.version.clone(),
        current_version: item.current_version.clone(),
        notes: item.body.clone(),
    });
    *state.pending.lock().map_err(|error| error.to_string())? = update;
    Ok(metadata)
}

#[tauri::command]
pub async fn install_pending_update(
    app: AppHandle,
    state: State<'_, UpdateState>,
) -> Result<(), String> {
    let update = state
        .pending
        .lock()
        .map_err(|error| error.to_string())?
        .take()
        .ok_or_else(|| "没有待安装的更新，请重新检查".to_string())?;
    let progress_app = app.clone();
    let finish_app = app.clone();
    let mut downloaded = 0_u64;
    update
        .download_and_install(
            move |chunk_length, total| {
                downloaded = downloaded.saturating_add(chunk_length as u64);
                let _ = progress_app.emit("update-progress", UpdateProgress {
                    downloaded,
                    total,
                    percent: progress_percent(downloaded, total),
                    finished: false,
                });
            },
            move || {
                let _ = finish_app.emit("update-progress", UpdateProgress {
                    downloaded: 0,
                    total: None,
                    percent: Some(100),
                    finished: true,
                });
            },
        )
        .await
        .map_err(|error| format!("下载或安装更新失败：{error}"))?;
    app.restart();
}
```

Keep this module independent of the existing voice, settings, and tray state.

- [ ] **Step 5: Register the plugin and commands**

In `src-tauri/src/lib.rs`:

```rust
mod updater;
```

Add to the builder before `.setup(...)`:

```rust
.manage(updater::UpdateState::default())
.plugin(tauri_plugin_updater::Builder::new().build())
```

Add to `tauri::generate_handler!`:

```rust
updater::check_for_update,
updater::install_pending_update,
```

- [ ] **Step 6: Add the plugin dependency and configuration**

In `src-tauri/Cargo.toml`:

```toml
tauri-plugin-updater = "2"
```

In `src-tauri/tauri.conf.json`, set these exact structured values:

- `bundle.createUpdaterArtifacts` to `true`;
- `plugins.updater.pubkey` to the exact single-line contents of `%USERPROFILE%\.tauri\withtype-updater.key.pub` generated in Step 1;
- `plugins.updater.endpoints` to `["https://downloads.withtype.app/stable/latest.json"]`;
- `plugins.updater.windows.installMode` to `"passive"`.

Do not set `dangerousInsecureTransportProtocol`. The production endpoint must remain HTTPS.

- [ ] **Step 7: Run backend tests**

Run:

```powershell
& "$env:USERPROFILE\.cargo\bin\cargo.exe" test --manifest-path src-tauri/Cargo.toml --lib
```

Expected: all Rust library tests pass, including the updater progress test.

- [ ] **Step 8: Commit the backend unit**

```bash
git add src-tauri/src/updater.rs src-tauri/src/lib.rs src-tauri/Cargo.toml src-tauri/Cargo.lock src-tauri/tauri.conf.json
git commit -m "feat: add signed Tauri updater backend"
```

### Task 3: Add a tested frontend update state machine

**Files:**
- Create: `src/update/state.js`
- Create: `src/update/useUpdater.js`
- Create: `tests/update-state.test.mjs`

- [ ] **Step 1: Write failing reducer tests**

```js
import assert from "node:assert/strict";
import { test } from "node:test";
import { initialUpdateState, updateReducer } from "../src/update/state.js";

test("update check distinguishes current and available versions", () => {
  const checking = updateReducer(initialUpdateState, { type: "check-started", silent: true });
  assert.equal(checking.status, "checking");
  assert.equal(checking.silent, true);
  assert.equal(updateReducer(checking, { type: "check-current" }).status, "current");
  const available = updateReducer(checking, {
    type: "update-available",
    info: { version: "0.2.1", currentVersion: "0.2.0", notes: "Fix" },
  });
  assert.equal(available.status, "available");
  assert.equal(available.info.version, "0.2.1");
});

test("download progress remains persistent and bounded", () => {
  const downloading = updateReducer({ ...initialUpdateState, status: "available" }, { type: "install-started" });
  const progressed = updateReducer(downloading, { type: "progress", progress: { percent: 42 } });
  assert.equal(progressed.status, "downloading");
  assert.equal(progressed.percent, 42);
  assert.equal(updateReducer(progressed, { type: "failed", error: "offline" }).error, "offline");
});
```

- [ ] **Step 2: Run the focused tests and verify they fail**

Run: `node --test tests/update-state.test.mjs`

Expected: FAIL because `src/update/state.js` does not exist.

- [ ] **Step 3: Implement the reducer**

Create `src/update/state.js` with explicit states: `idle`, `checking`, `current`, `available`, `downloading`, and `error`. Clamp progress to `0..100`, preserve update metadata while downloading, and clear stale errors when a new check starts.

- [ ] **Step 4: Implement the updater hook**

Create `src/update/useUpdater.js`:

- accept the existing `desktopInvoke` function and an `enabled` flag;
- subscribe to `update-progress` with `@tauri-apps/api/event`;
- expose `check({ silent })`, `install()`, and reducer state;
- start exactly one quiet check 1500 ms after `enabled` becomes true;
- suppress automatic-check errors in the UI while retaining them for manual checks;
- clean up the timeout and event listener on unmount;
- never auto-download or auto-install.

- [ ] **Step 5: Run reducer and full frontend tests**

Run:

```powershell
node --test tests/update-state.test.mjs
npm test
```

Expected: all tests pass.

- [ ] **Step 6: Commit the frontend state unit**

```bash
git add src/update/state.js src/update/useUpdater.js tests/update-state.test.mjs
git commit -m "feat: manage updater state in the frontend"
```

### Task 4: Add the update page and persistent availability indicator

**Files:**
- Create: `src/components/UpdateSettings.jsx`
- Modify: `src/App.jsx`
- Modify: `src/styles.css`
- Modify: `tests/desktop-ui-contract.test.mjs`

- [ ] **Step 1: Add a failing UI contract test**

Extend `tests/desktop-ui-contract.test.mjs`:

```js
test("desktop exposes a user-confirmed online update flow", async () => {
  const app = await read("src/App.jsx");
  const component = await read("src/components/UpdateSettings.jsx");
  const rust = await read("src-tauri/src/updater.rs");
  assert.match(app, /about-update/);
  assert.match(app, /useUpdater/);
  assert.match(component, /检查更新/);
  assert.match(component, /下载并重启/);
  assert.match(component, /role="progressbar"/);
  assert.match(rust, /check_for_update/);
  assert.match(rust, /install_pending_update/);
  assert.equal(config.bundle.createUpdaterArtifacts, true);
  assert.equal(config.plugins.updater.windows.installMode, "passive");
  assert.ok(config.plugins.updater.endpoints.every((url) => url.startsWith("https://")));
});
```

- [ ] **Step 2: Run the contract test and verify it fails**

Run: `node --test tests/desktop-ui-contract.test.mjs`

Expected: FAIL because the updater page is not present.

- [ ] **Step 3: Implement `UpdateSettings`**

The component receives `{ updater, currentVersion, previewMode }` and renders:

- current version;
- last check result;
- available version and release notes;
- `检查更新` as the manual action;
- `下载并重启` only when an update is available;
- an accessible progress bar during download;
- an inline retryable error for manual failures;
- no update controls in browser preview.

Use existing Phosphor icons and button styles. Do not add a modal or another card nested inside a panel.

- [ ] **Step 4: Integrate the hook and route in `App.jsx`**

Import `getVersion` from `@tauri-apps/api/app`, `useUpdater`, and `UpdateSettings`.

Add sidebar item:

```js
["about-update", ArrowClockwise, "关于与更新"]
```

Accept `about-update` in browser preview routing. Instantiate the hook only for the main window after hydration:

```js
const updater = useUpdater(desktopInvoke, {
  enabled: isTauri() && windowLabel === "main" && hydrated,
});
```

Show a small dot or `新版本` label on the sidebar item while `updater.status === "available"`. Render the page alongside the existing settings pages. Resolve the current version through `getVersion()` in Tauri and show `浏览器预览` outside Tauri.

- [ ] **Step 5: Add restrained CSS**

Add styles for:

- version/status row;
- sidebar update badge;
- release notes with bounded wrapping;
- fixed-height progress track that does not shift layout;
- disabled/downloading actions.

Reuse the existing neutral palette and 8 px-or-less corner radius.

- [ ] **Step 6: Run tests and frontend build**

Run:

```powershell
npm test
npm run build
```

Expected: all tests pass and Vite completes without warnings introduced by the updater UI.

- [ ] **Step 7: Verify desktop and preview states visually**

Check these states at 1060×720 and 640×480:

- no update available;
- checking;
- update available with long notes;
- download at 0%, 42%, and 100%;
- offline manual check failure.

Confirm labels do not overlap, the progress bar does not resize the page, and the persistent availability indicator remains visible after changing pages.

- [ ] **Step 8: Commit the UI unit**

```bash
git add src/components/UpdateSettings.jsx src/App.jsx src/styles.css tests/desktop-ui-contract.test.mjs
git commit -m "feat: add online update controls"
```

### Task 5: Create the bootstrap release and publishing runbook

**Files:**
- Create: `docs/release/online-update.md`
- Create: `docs/release/notes-0.2.0.md`
- Modify: `README.md`
- Modify: `package.json`
- Modify: `src-tauri/Cargo.toml`
- Modify: `src-tauri/tauri.conf.json`

- [ ] **Step 1: Synchronize the bootstrap version**

Set `0.2.0` in:

- `package.json`;
- `src-tauri/Cargo.toml`;
- `src-tauri/tauri.conf.json`.

Run `npm install --package-lock-only --ignore-scripts` so the root package version in `package-lock.json` remains synchronized. The following Cargo test/build updates the root package version in `src-tauri/Cargo.lock`.

Add release notes describing the new manual check, signed updates, and the one-time reinstall requirement for `0.1.0` users.

- [ ] **Step 2: Document key custody and environment variables**

`docs/release/online-update.md` must state:

- where the private/public updater keys are stored and backed up;
- that the private key and password never enter Git;
- that `.env` is not used by the Tauri updater signer;
- how to set `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` in PowerShell;
- that Tauri updater signatures and Windows Authenticode signatures solve different problems;
- that version-specific files upload before `latest.json`.

- [ ] **Step 3: Build signed updater artifacts on an MSVC-capable Windows runner**

Run:

```powershell
$env:TAURI_SIGNING_PRIVATE_KEY="$env:USERPROFILE\.tauri\withtype-updater.key"
$env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD=Read-Host "Updater signing password"
npm run desktop:build
```

Expected NSIS outputs:

```text
src-tauri/target/release/bundle/nsis/WithType_0.2.0_x64-setup.exe
src-tauri/target/release/bundle/nsis/WithType_0.2.0_x64-setup.exe.sig
```

Before accepting the build, run `Get-Command link.exe` and confirm it resolves to the Visual Studio Build Tools linker. Do not publish the earlier GNU-target artifact as the stable updater source.

- [ ] **Step 4: Stage and inspect the static update release**

Run:

```powershell
node scripts/prepare-update-release.mjs `
  --base-url https://downloads.withtype.app/stable `
  --notes-file docs/release/notes-0.2.0.md `
  --release-dir src-tauri/target/release/bundle/nsis
```

Inspect `dist/update/latest.json` and confirm:

- version is `0.2.0`;
- platform key is `windows-x86_64`;
- URL is HTTPS and points to the versioned NSIS installer;
- `signature` contains the file contents of the generated `.sig`, not a path.

- [ ] **Step 5: Publish in safe order**

Upload:

1. `dist/update/v0.2.0/WithType_0.2.0_x64-setup.exe`;
2. `dist/update/v0.2.0/WithType_0.2.0_x64-setup.exe.sig`;
3. `dist/update/latest.json` last.

Verify all three URLs over HTTPS from a machine outside the development network. Ensure the host serves `latest.json` with `application/json` and the installer with a binary content type.
Serve `latest.json` with `Cache-Control: no-cache` or a short maximum age; versioned installer paths may use long-lived immutable caching.

- [ ] **Step 6: Document bootstrap distribution**

State clearly in the README and release runbook:

- `0.1.0` users manually install `0.2.0` once;
- distribute the NSIS installer to beta users;
- do not use the portable ZIP as the online-update test baseline;
- user settings and Windows Credential Manager entries remain outside the installation directory.

- [ ] **Step 7: Commit the bootstrap release metadata**

```bash
git add docs/release/online-update.md docs/release/notes-0.2.0.md README.md package.json package-lock.json src-tauri/Cargo.toml src-tauri/Cargo.lock src-tauri/tauri.conf.json
git commit -m "docs: define the online update release process"
```

### Task 6: Prove the end-to-end update path

**Files:**
- Modify: `docs/release/online-update.md`

- [ ] **Step 1: Install the bootstrap build cleanly**

Install `WithType_0.2.0_x64-setup.exe` using the same current-user NSIS path intended for testers. Configure a disposable model endpoint value so persistence can be checked without exposing a real key.

- [ ] **Step 2: Produce and publish a `0.2.1` test update**

Change the three version fields to `0.2.1`, add `docs/release/notes-0.2.1.md`, build with the same updater private key, stage the release, upload versioned files, and replace `latest.json` last.

- [ ] **Step 3: Verify update discovery**

Launch `0.2.0` and confirm:

- the startup check does not open an installer or restart automatically;
- the sidebar shows a persistent update indicator;
- the update page displays `0.2.1` and release notes;
- a manual re-check remains safe and idempotent.

- [ ] **Step 4: Verify download, installation, and restart**

Click `下载并重启` and confirm:

- progress advances without freezing the voice controller;
- the passive NSIS installer completes;
- the application restarts as `0.2.1`;
- settings, shortcuts, learned vocabulary, history, and Credential Manager secrets remain intact.

- [ ] **Step 5: Verify failure handling**

Temporarily block the update host and confirm:

- automatic check failure is silent;
- manual check displays a retryable error;
- normal voice input remains available;
- restarting after network recovery allows a successful check.

- [ ] **Step 6: Run the final verification suite**

Run:

```powershell
npm test
npm run build
& "$env:USERPROFILE\.cargo\bin\cargo.exe" test --manifest-path src-tauri/Cargo.toml --lib
npm run desktop:build
```

Expected: all test commands pass, the desktop build emits NSIS `.exe` and `.sig` artifacts, and `prepare-update-release.mjs` emits a valid `latest.json`.

- [ ] **Step 7: Record the acceptance evidence**

Append the tested versions, manifest URL, Windows version, installation mode, and result of each persistence check to `docs/release/online-update.md`. Do not call the updater complete until the `0.2.0 → 0.2.1` installed-app test succeeds.

- [ ] **Step 8: Commit final acceptance documentation**

```bash
git add docs/release/online-update.md docs/release/notes-0.2.1.md package.json package-lock.json src-tauri/Cargo.toml src-tauri/Cargo.lock src-tauri/tauri.conf.json
git commit -m "test: verify signed Windows online updates"
```

## Explicit non-goals

- No silent or forced updates.
- No dynamic update server or per-user update channel in the first version.
- No updater support for the portable ZIP.
- No rollback button; rollback is a separately signed higher SemVer release if urgently required.
- No `dangerousInsecureTransportProtocol` exception for the current HTTP GitLab remote.
- No Windows Authenticode certificate purchase or setup in this updater change.
- No modification or cleanup of unrelated working-tree changes.
