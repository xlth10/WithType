import assert from "node:assert/strict";
import { test } from "node:test";
import { mkdtemp, readFile, writeFile, rm, access, copyFile } from "node:fs/promises";
import { spawn, spawnSync } from "node:child_process";
import { once } from "node:events";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../", import.meta.url));
const nsis = join(process.env.LOCALAPPDATA, "tauri", "NSIS", "makensis.exe");
const importer = join(root, "scripts", "provision-withtype-models.ps1");
const hook = join(root, "scripts", "private-models.nsh");
const cmdkey = join(process.env.SystemRoot, "System32", "cmdkey.exe");
const nsisString = value => value.replaceAll("$", "$$").replaceAll('"', '$\\"');

async function exerciseInstaller({ existing = false, invalid = false, running = false, compilerTempBlocked = false } = {}) {
  const directory = await mkdtemp(join(tmpdir(), "withtype-private-install-"));
  const suffix = `${process.pid}-${Date.now()}-${Math.random().toString(16).slice(2)}`;
  const asrTarget = `withtype-test-private-asr-${suffix}`;
  const textTarget = `withtype-test-private-text-${suffix}`;
  const profilePath = join(directory, "private-profile.json");
  const settingsPath = join(directory, "settings.json");
  const diagnosticPath = join(directory, "model-import.log");
  const credentialWriterPath = join(directory, "WithTypeCredentialWriter.dll");
  const compilerTemp = join(directory, "blocked-compiler-temp");
  const exe = join(directory, "setup.exe");
  const asrKey = "PRIVATE_TEST_ASR_SECRET";
  const textKey = "PRIVATE_TEST_TEXT_SECRET";
  const processName = `withtype-private-test-${suffix}`;
  let runningProcess;
  const profile = {
    asrEndpoint: "https://models.example.test/v1", asrModel: "test-asr",
    textEndpoint: "https://models.example.test/v1", textModel: "test-text",
    textFastModel: "", textFallbackModels: "", textTimeoutMs: 60000,
    textAuthMode: "bearer", asrApiKey: asrKey, textApiKey: textKey,
  };
  try {
    await access(hook);
    const buildWriter = spawnSync(join(process.env.SystemRoot, "System32", "WindowsPowerShell", "v1.0", "powershell.exe"), [
      "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File",
      join(root, "scripts", "build-credential-writer.ps1"), "-OutputPath", credentialWriterPath,
    ], { encoding: "utf8", windowsHide: true, timeout: 60000 });
    assert.equal(buildWriter.status, 0, buildWriter.error?.message || buildWriter.stderr || buildWriter.stdout);
    if (compilerTempBlocked) await writeFile(compilerTemp, "compiler temporary directory is unavailable");
    if (invalid) delete profile.asrApiKey;
    await writeFile(profilePath, JSON.stringify(profile));
    if (existing) await writeFile(settingsPath, JSON.stringify({ shortcut: "Alt+1", autoPaste: false, textModel: "old" }));
    const fixture = `
Unicode true
RequestExecutionLevel user
!include LogicLib.nsh
!define INSTALLMODE "currentUser"
!define MAINBINARYNAME "${processName}"
!define WITHTYPE_PROVISION_DIAGNOSTIC_PATH "${nsisString(diagnosticPath)}"
!addplugindir "${nsisString(join(process.env.LOCALAPPDATA, "tauri", "NSIS", "Plugins", "x86-unicode", "additional"))}"
!define WITHTYPE_PROVISION_ARGUMENTS ' -SettingsPath "${nsisString(settingsPath)}" -AsrCredentialTarget "${asrTarget}" -TextCredentialTarget "${textTarget}"'
!include "${nsisString(hook)}"
Name "WithType private installer integration test"
OutFile "${nsisString(exe)}"
InstallDir "${nsisString(directory)}"
SilentInstall silent
Section
  !insertmacro NSIS_HOOK_PREINSTALL
  InitPluginsDir
  FileOpen $0 "$INSTDIR\\temporary-path.txt" w
  FileWrite $0 "$PLUGINSDIR"
  FileClose $0
${compilerTempBlocked ? `  System::Call 'kernel32::SetEnvironmentVariableW(w "TEMP", w "${nsisString(compilerTemp)}") i.r0'
  System::Call 'kernel32::SetEnvironmentVariableW(w "TMP", w "${nsisString(compilerTemp)}") i.r0'` : ""}
  !insertmacro NSIS_HOOK_POSTINSTALL
  FileOpen $0 "$INSTDIR\\completed.txt" w
  FileWrite $0 "success"
  FileClose $0
SectionEnd
`;
    await writeFile(join(directory, "fixture.nsi"), fixture);
    const compile = spawnSync(nsis, ["/V2", "/INPUTCHARSET", "UTF8", join(directory, "fixture.nsi")], {
      encoding: "utf8", timeout: 60000, windowsHide: true,
      env: { ...process.env, WITHTYPE_PRIVATE_PROFILE: profilePath, WITHTYPE_PRIVATE_IMPORTER: importer, WITHTYPE_PRIVATE_CREDENTIAL_WRITER: credentialWriterPath },
    });
    assert.equal(compile.status, 0, compile.error?.message || compile.stderr || compile.stdout);
    if (running) {
      const processPath = join(directory, `${processName}.exe`);
      await copyFile(join(process.env.SystemRoot, "System32", "ping.exe"), processPath);
      runningProcess = spawn(processPath, ["-t", "127.0.0.1"], { stdio: "ignore", windowsHide: true });
      await once(runningProcess, "spawn");
    }
    const run = spawnSync(exe, ["/S"], { encoding: "utf8", timeout: 45000, windowsHide: true });
    assert.equal(run.status, invalid || running ? 1 : 0,
      run.error?.message || run.stderr || run.stdout || await readFile(diagnosticPath, "utf8").catch(() => ""));
    if (running) {
      assert.equal(runningProcess.exitCode, null, "installer must not kill the running app");
      await assert.rejects(access(settingsPath));
      await assert.rejects(access(join(directory, "completed.txt")));
      return;
    }
    const temporary = await readFile(join(directory, "temporary-path.txt"), "utf8");
    await assert.rejects(access(join(temporary, "withtype-model-profile.json")));
    await assert.rejects(access(join(temporary, "provision-withtype-models.ps1")));
    await assert.rejects(access(join(temporary, "WithTypeCredentialWriter.dll")));
    if (invalid) {
      const diagnostic = await readFile(diagnosticPath, "utf8");
      assert.match(diagnostic, /stage=profile/);
      assert.ok(!diagnostic.includes(asrKey) && !diagnostic.includes(textKey));
      await assert.rejects(access(join(directory, "completed.txt")));
      await assert.rejects(access(settingsPath));
      return;
    }
    assert.equal(await readFile(join(directory, "completed.txt"), "utf8"), "success");
    await assert.rejects(access(diagnosticPath));
    const saved = await readFile(settingsPath, "utf8");
    const settings = JSON.parse(saved);
    assert.equal(settings.asrModel, profile.asrModel);
    assert.equal(settings.textModel, profile.textModel);
    assert.equal(settings.textEndpoint, profile.textEndpoint);
    assert.ok(!saved.includes(asrKey) && !saved.includes(textKey));
    if (existing) {
      assert.equal(settings.shortcut, "Alt+1");
      assert.equal(settings.autoPaste, false);
    }
    const credentials = spawnSync(cmdkey, ["/list"], { encoding: "utf8", windowsHide: true });
    assert.equal(credentials.status, 0);
    assert.ok(credentials.stdout.includes(asrTarget) && credentials.stdout.includes(textTarget));
  } finally {
    if (runningProcess && runningProcess.exitCode === null) {
      const exited = once(runningProcess, "exit");
      runningProcess.kill();
      await exited;
    }
    for (const target of [asrTarget, textTarget]) spawnSync(cmdkey, [`/delete:${target}`], { windowsHide: true });
    await rm(directory, { recursive: true, force: true });
  }
}

test("private NSIS hook imports models and credentials before completion on a fresh profile", () => exerciseInstaller());
test("private NSIS hook preserves existing non-model settings", () => exerciseInstaller({ existing: true }));
test("private NSIS hook fails without launching the success step when the profile is invalid", () => exerciseInstaller({ invalid: true }));
test("private NSIS hook refuses to install over a running app without killing it", () => exerciseInstaller({ running: true }));
test("private NSIS hook imports credentials when the compiler temporary directory is unavailable", () => exerciseInstaller({ compilerTempBlocked: true }));
