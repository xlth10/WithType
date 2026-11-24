import assert from "node:assert/strict";
import { test, before, after } from "node:test";
import { mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { spawnSync } from "node:child_process";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../", import.meta.url));
const script = join(root, "scripts", "provision-withtype-models.ps1");
const launcher = join(root, "scripts", "configure-withtype-models.bat");
const powershell = join(process.env.SystemRoot || "C:\\Windows", "System32", "WindowsPowerShell", "v1.0", "powershell.exe");
const windowsIntegration = { skip: process.platform === "win32" ? false : "Requires Windows PowerShell and Windows Credential Manager" };
let credentialWriterDirectory;
let credentialWriterPath;
before(async () => {
  if (process.platform !== "win32") return;
  credentialWriterDirectory = await mkdtemp(join(tmpdir(), "withtype-credential-writer-"));
  credentialWriterPath = join(credentialWriterDirectory, "WithTypeCredentialWriter.dll");
  const result = spawnSync(powershell, [
    "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File",
    join(root, "scripts", "build-credential-writer.ps1"), "-OutputPath", credentialWriterPath,
  ], { encoding: "utf8", windowsHide: true, timeout: 60000 });
  assert.equal(result.status, 0, result.error?.message || result.stderr || result.stdout);
});
after(async () => {
  if (credentialWriterDirectory) await rm(credentialWriterDirectory, { recursive: true, force: true });
});

test("double-click launcher imports its sibling private profile", async () => {
  const source = await readFile(launcher, "utf8");
  assert.match(source, /provision-withtype-models\.ps1/i);
  assert.match(source, /withtype-model-profile\.json/i);
  assert.match(source, /powershell\.exe/i);
});

test("double-click launcher reopens the installed app after provisioning", async () => {
  const source = await readFile(launcher, "utf8");
  assert.match(source, /%LOCALAPPDATA%\\WithType\\withtype\.exe/i);
  assert.match(source, /start\s+""\s+"%APP%"/i);
});

test("double-click launcher explains that stored API keys are not displayed", async () => {
  const source = await readFile(launcher, "utf8");
  assert.match(source, /API key fields stay blank/i);
});

test("double-click launcher waits and retries while WithType is still running", async () => {
  const source = await readFile(launcher, "utf8");
  assert.match(source, /:wait_for_withtype_exit/i);
  assert.match(source, /goto\s+wait_for_withtype_exit/i);
  assert.doesNotMatch(source, /exit\s+\/b\s+2/i);
});

test("provisioning merges model settings without exposing keys or replacing preferences", windowsIntegration, async () => {
  const directory = await mkdtemp(join(tmpdir(), "withtype-provision-"));
  const profilePath = join(directory, "profile.json");
  const settingsPath = join(directory, "settings.json");
  const asrKey = "ASR_SECRET_MUST_NOT_LEAK";
  const textKey = "TEXT_SECRET_MUST_NOT_LEAK";
  try {
    await writeFile(profilePath, JSON.stringify({
      asrEndpoint: "https://models.example.test/v1",
      asrModel: "asr-model",
      textEndpoint: "https://models.example.test/",
      textModel: "main-model",
      textFastModel: "fast-model",
      textFallbackModels: "fallback-model",
      textTimeoutMs: 45000,
      textAuthMode: "bearer",
      asrApiKey: asrKey,
      textApiKey: textKey,
    }));
    await writeFile(settingsPath, JSON.stringify({
      shortcut: "Alt+1",
      autoPaste: false,
      textModel: "old-model",
    }));

    const result = spawnSync(powershell, [
      "-NoProfile",
      "-ExecutionPolicy", "Bypass",
      "-File", script,
      "-ProfilePath", profilePath,
      "-SettingsPath", settingsPath,
      "-SkipCredentials",
    ], { cwd: root, encoding: "utf8" });

    assert.equal(result.status, 0, result.stderr || result.stdout);
    assert.ok(!`${result.stdout}${result.stderr}`.includes(asrKey));
    assert.ok(!`${result.stdout}${result.stderr}`.includes(textKey));
    const settings = JSON.parse(await readFile(settingsPath, "utf8"));
    assert.equal(settings.shortcut, "Alt+1");
    assert.equal(settings.autoPaste, false);
    assert.equal(settings.asrEndpoint, "https://models.example.test/v1");
    assert.equal(settings.asrModel, "asr-model");
    assert.equal(settings.textEndpoint, "https://models.example.test/");
    assert.equal(settings.textModel, "main-model");
    assert.equal(settings.textFastModel, "fast-model");
    assert.equal(settings.textFallbackModels, "fallback-model");
    assert.equal(settings.textTimeoutMs, 45000);
    assert.equal(settings.textAuthMode, "bearer");
    assert.equal("asrApiKey" in settings, false);
    assert.equal("textApiKey" in settings, false);
  } finally {
    await rm(directory, { recursive: true, force: true });
  }
});

test("provisioning writes API keys to Windows Credential Manager without logging them", windowsIntegration, async () => {
  const directory = await mkdtemp(join(tmpdir(), "withtype-credential-"));
  const profilePath = join(directory, "profile.json");
  const settingsPath = join(directory, "settings.json");
  const suffix = `${process.pid}-${Date.now()}`;
  const asrTarget = `withtype-test-asr-${suffix}`;
  const textTarget = `withtype-test-text-${suffix}`;
  const asrKey = "TEMP_ASR_CREDENTIAL_SECRET";
  const textKey = "TEMP_TEXT_CREDENTIAL_SECRET";
  const cmdkey = join(process.env.SystemRoot || "C:\\Windows", "System32", "cmdkey.exe");
  try {
    await writeFile(profilePath, JSON.stringify({
      asrEndpoint: "https://models.example.test/v1",
      asrModel: "asr-model",
      textEndpoint: "https://models.example.test/",
      textModel: "main-model",
      textFastModel: "fast-model",
      textFallbackModels: "fallback-model",
      textTimeoutMs: 60000,
      textAuthMode: "bearer",
      asrApiKey: asrKey,
      textApiKey: textKey,
    }));

    const result = spawnSync(powershell, [
      "-NoProfile",
      "-ExecutionPolicy", "Bypass",
      "-File", script,
      "-ProfilePath", profilePath,
      "-SettingsPath", settingsPath,
      "-AsrCredentialTarget", asrTarget,
      "-TextCredentialTarget", textTarget,
      "-CredentialWriterPath", credentialWriterPath,
    ], { cwd: root, encoding: "utf8" });

    assert.equal(result.status, 0, result.stderr || result.stdout);
    assert.ok(!`${result.stdout}${result.stderr}`.includes(asrKey));
    assert.ok(!`${result.stdout}${result.stderr}`.includes(textKey));
    const listed = spawnSync(cmdkey, ["/list"], { encoding: "utf8" });
    assert.equal(listed.status, 0, listed.stderr);
    assert.ok(listed.stdout.includes(asrTarget));
    assert.ok(listed.stdout.includes(textTarget));
  } finally {
    spawnSync(cmdkey, [`/delete:${asrTarget}`], { encoding: "utf8" });
    spawnSync(cmdkey, [`/delete:${textTarget}`], { encoding: "utf8" });
    await rm(directory, { recursive: true, force: true });
  }
});

test("provisioning imports credentials without a writable compiler temporary directory", windowsIntegration, async () => {
  const directory = await mkdtemp(join(tmpdir(), "withtype-no-compiler-temp-"));
  const profilePath = join(directory, "profile.json");
  const settingsPath = join(directory, "settings.json");
  const diagnosticPath = join(directory, "model-import.log");
  const compilerTemp = join(directory, "blocked-temp");
  const suffix = `${process.pid}-${Date.now()}`;
  const asrTarget = `withtype-test-no-compiler-asr-${suffix}`;
  const textTarget = `withtype-test-no-compiler-text-${suffix}`;
  const cmdkey = join(process.env.SystemRoot, "System32", "cmdkey.exe");
  try {
    await writeFile(compilerTemp, "temporary directory is unavailable");
    await writeFile(profilePath, JSON.stringify({
      asrEndpoint: "https://models.example.test/v1", asrModel: "asr-model",
      textEndpoint: "https://models.example.test/v1", textModel: "text-model",
      textFastModel: "", textFallbackModels: "", textTimeoutMs: 60000,
      textAuthMode: "bearer", asrApiKey: "TEMP_ASR_TEST_SECRET", textApiKey: "TEMP_TEXT_TEST_SECRET",
    }));
    const result = spawnSync(powershell, [
      "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File", script,
      "-ProfilePath", profilePath, "-SettingsPath", settingsPath, "-DiagnosticPath", diagnosticPath,
      "-AsrCredentialTarget", asrTarget, "-TextCredentialTarget", textTarget,
      "-CredentialWriterPath", credentialWriterPath,
    ], { cwd: root, encoding: "utf8", windowsHide: true, env: { ...process.env, TEMP: compilerTemp, TMP: compilerTemp } });
    assert.equal(result.status, 0, `${result.stderr}${result.stdout}\n${await readFile(diagnosticPath, "utf8").catch(() => "")}`);
    assert.equal(JSON.parse(await readFile(settingsPath, "utf8")).textModel, "text-model");
    const listed = spawnSync(cmdkey, ["/list"], { encoding: "utf8", windowsHide: true });
    assert.equal(listed.status, 0);
    assert.ok(listed.stdout.includes(asrTarget) && listed.stdout.includes(textTarget));
  } finally {
    for (const target of [asrTarget, textTarget]) spawnSync(cmdkey, [`/delete:${target}`], { windowsHide: true });
    await rm(directory, { recursive: true, force: true });
  }
});

for (const failure of ["profile", "settings-read", "credentials-initialize", "credentials-asr", "settings-write"]) {
  test(`provisioning reports a safe diagnostic for ${failure} failures`, windowsIntegration, async () => {
    const directory = await mkdtemp(join(tmpdir(), "withtype-provision-error-"));
    const profilePath = join(directory, "profile.json");
    const settingsPath = failure === "settings-write" ? join(directory, "blocked", "settings.json") : join(directory, "settings.json");
    const diagnosticPath = join(directory, "diagnostics", "model-import.log");
    const secret = "PRIVATE_SECRET_MUST_NOT_APPEAR_IN_ERRORS";
    try {
      const profile = {
        asrEndpoint: "https://models.example.test/v1", asrModel: "asr-model",
        textEndpoint: "https://models.example.test/v1", textModel: "text-model",
        textFastModel: "", textFallbackModels: "", textTimeoutMs: 60000,
        textAuthMode: "bearer", asrApiKey: secret, textApiKey: secret,
      };
      if (failure === "profile") profile.textTimeoutMs = secret;
      if (failure === "settings-write") await writeFile(join(directory, "blocked"), "parent is a file");
      if (failure === "settings-read") await writeFile(settingsPath, "invalid-json");
      if (failure === "credentials-asr") profile.asrApiKey = secret.repeat(16);
      await writeFile(profilePath, JSON.stringify(profile));
      const result = spawnSync(powershell, [
        "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File", script,
        "-ProfilePath", profilePath, "-SettingsPath", settingsPath,
        "-DiagnosticPath", diagnosticPath,
        ...(failure.startsWith("credentials-") ? [
          "-AsrCredentialTarget", `withtype-test-invalid-${process.pid}-${Date.now()}`,
          "-CredentialWriterPath", failure === "credentials-initialize" ? join(directory, "missing.dll") : credentialWriterPath,
        ] : ["-SkipCredentials"]),
      ], { cwd: root, encoding: "utf8", windowsHide: true });
      const codes = { profile: 10, "settings-read": 20, "credentials-initialize": 30, "credentials-asr": 31, "settings-write": 40 };
      assert.equal(result.status, codes[failure], result.stderr || result.stdout);
      const diagnostic = await readFile(diagnosticPath, "utf8");
      assert.match(diagnostic, new RegExp(`stage=${failure}`));
      assert.match(diagnostic, /powershell=\d+\.\d+/);
      assert.match(diagnostic, /exception=[\w.]+/);
      assert.ok(!`${result.stdout}${result.stderr}${diagnostic}`.includes(secret));
      if (failure === "settings-read") assert.equal(await readFile(settingsPath, "utf8"), "invalid-json");
      else await assert.rejects(readFile(settingsPath));
    } finally {
      await rm(directory, { recursive: true, force: true });
    }
  });
}
