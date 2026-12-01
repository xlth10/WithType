import assert from "node:assert/strict";
import { test } from "node:test";
import { mkdtemp, mkdir, readFile, writeFile, readdir, rm, rename, cp } from "node:fs/promises";
import { createHash } from "node:crypto";
import { spawnSync, spawn } from "node:child_process";
import { once } from "node:events";
import { join } from "node:path";
import { tmpdir } from "node:os";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../", import.meta.url));
const publish = join(root, "scripts", "publish-windows-release.ps1");
const ps = join(process.env.SystemRoot || "C:\\Windows", "System32", "WindowsPowerShell", "v1.0", "powershell.exe");
const windowsOnly = { skip: process.platform !== "win32" ? "Requires Windows PowerShell" : false };
const hash = value => createHash("sha256").update(value).digest("hex");

async function fixture(run) {
  const directory = await mkdtemp(join(tmpdir(), "withtype-release-"));
  try {
    const current = join(directory, "current");
    const candidate = join(directory, ".candidate");
    await mkdir(current);
    await writeFile(join(current, "old-version.txt"), "last passing release");
    await writeFile(join(directory, "private-input.json"), "preserve private input");
    for (const edition of ["public", "private"]) {
      const folder = join(candidate, edition);
      await mkdir(folder, { recursive: true });
      const exe = Buffer.from(`installer ${edition}`);
      const zip = Buffer.from(`verified ZIP ${edition}`);
      await writeFile(join(folder, `WithType-${edition}-setup.exe`), exe);
      await writeFile(join(folder, `withtype-${edition}-windows-x64.zip`), zip);
      await writeFile(join(folder, "build-receipt.json"), JSON.stringify({
        edition, version: "0.1.1", sourceExecutableSha256: hash("shared executable"),
        installerSha256: hash(exe), archiveSha256: hash(zip),
      }));
    }
    await writeFile(join(candidate, "verification.json"), JSON.stringify({ passed: true }));
    const invoke = () => spawnSync(ps, ["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File", publish, "-OutputRoot", directory], {
      cwd: root, encoding: "utf8", windowsHide: true, timeout: 15000,
    });
    await run({ directory, current, candidate, invoke });
    assert.equal(await readFile(join(directory, "private-input.json"), "utf8"), "preserve private input");
  } finally { await rm(directory, { recursive: true, force: true }); }
}

test("publishing replaces both editions and removes the previous release", windowsOnly, () => fixture(async ({ directory, current, invoke }) => {
  const result = invoke();
  assert.equal(result.status, 0, result.stderr || result.stdout);
  assert.deepEqual((await readdir(current)).sort(), ["private", "public", "verification.json"]);
  assert.deepEqual((await readdir(directory)).sort(), ["current", "private-input.json"]);
}));

test("publishing tolerates a temporary directory lock during the release switch", windowsOnly, () => fixture(async ({ current, invoke }) => {
  const holder = spawn(process.execPath, ["-e", "console.log('ready'); setTimeout(() => {}, 2500)"], {
    cwd: current, windowsHide: true, stdio: ["ignore", "pipe", "ignore"],
  });
  const exited = once(holder, "exit");
  try {
    await once(holder.stdout, "data");
    const result = invoke();
    assert.equal(result.status, 0, result.stderr || result.stdout);
    assert.deepEqual((await readdir(current)).sort(), ["private", "public", "verification.json"]);
  } finally {
    if (holder.exitCode === null) holder.kill();
    await exited;
  }
}));

test("missing private installer leaves the last passing release untouched", windowsOnly, () => fixture(async ({ candidate, current, invoke }) => {
  await rm(join(candidate, "private", "WithType-private-setup.exe"));
  const result = invoke();
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /Missing private installer/);
  assert.equal(await readFile(join(current, "old-version.txt"), "utf8"), "last passing release");
}));

test("corrupt package leaves the last passing release untouched", windowsOnly, () => fixture(async ({ candidate, current, invoke }) => {
  await writeFile(join(candidate, "public", "withtype-public-windows-x64.zip"), "corrupt");
  const result = invoke();
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /checksum mismatch/);
  assert.equal(await readFile(join(current, "old-version.txt"), "utf8"), "last passing release");
}));

test("editions from different executable builds cannot be published as one release", windowsOnly, () => fixture(async ({ candidate, current, invoke }) => {
  const receiptPath = join(candidate, "private", "build-receipt.json");
  const receipt = JSON.parse(await readFile(receiptPath, "utf8"));
  receipt.sourceExecutableSha256 = hash("other executable");
  await writeFile(receiptPath, JSON.stringify(receipt));
  const result = invoke();
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /different executable builds/);
  assert.equal(await readFile(join(current, "old-version.txt"), "utf8"), "last passing release");
}));

test("failed validation cannot replace the last passing release", windowsOnly, () => fixture(async ({ candidate, current, invoke }) => {
  await writeFile(join(candidate, "verification.json"), JSON.stringify({ passed: false }));
  const result = invoke();
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /Verification failed/);
  assert.equal(await readFile(join(current, "old-version.txt"), "utf8"), "last passing release");
}));

test("an interrupted directory switch restores the previous release even when the new candidate fails", windowsOnly, () => fixture(async ({ directory, candidate, current, invoke }) => {
  await rename(current, join(directory, ".previous"));
  await writeFile(join(candidate, "verification.json"), JSON.stringify({ passed: false }));
  const result = invoke();
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /Verification failed/);
  assert.equal(await readFile(join(current, "old-version.txt"), "utf8"), "last passing release");
}));

test("repeated publication uses fixed directories and drops obsolete versioned files", windowsOnly, () => fixture(async ({ directory, candidate, current, invoke }) => {
  assert.equal(invoke().status, 0);
  await cp(current, candidate, { recursive: true });
  await writeFile(join(current, "old-version-0.0.1.zip"), "obsolete package");
  const result = invoke();
  assert.equal(result.status, 0, result.stderr || result.stdout);
  assert.deepEqual((await readdir(current)).sort(), ["private", "public", "verification.json"]);
  assert.deepEqual((await readdir(directory)).sort(), ["current", "private-input.json"]);
}));
