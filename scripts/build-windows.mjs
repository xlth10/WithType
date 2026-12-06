import { spawnSync } from "node:child_process";
import { existsSync } from "node:fs";
import { delimiter, join } from "node:path";
import { fileURLToPath } from "node:url";
import { homedir } from "node:os";

const root = fileURLToPath(new URL("../", import.meta.url));
process.env.PATH = `${join(homedir(), ".cargo", "bin")}${delimiter}${process.env.PATH}`;

function run(command, args) {
  const result = spawnSync(command, args, { cwd: root, stdio: "inherit", windowsHide: true });
  if (result.error) throw result.error;
  if (result.status !== 0) throw new Error(`${command} failed (${result.status}); the last published release is unchanged.`);
}

try {
  if (process.platform !== "win32") throw new Error("Windows release builds must run on Windows.");
  let target;
  let publicOnly = false;
  const args = process.argv.slice(2);
  for (let i = 0; i < args.length; i++) {
    if (args[i] === "--target") target = args[++i];
    else if (args[i].startsWith("--target=")) target = args[i].slice(9);
    else if (args[i] === "--public-only") publicOnly = true;
    else throw new Error("Usage: npm run desktop:build -- [--target x86_64-pc-windows-gnu|x86_64-pc-windows-msvc] [--public-only]");
  }
  if (!target) {
    const rust = spawnSync("rustc", ["-vV"], { encoding: "utf8", windowsHide: true });
    if (rust.status !== 0) throw new Error("Cannot determine the Rust toolchain. Check rustup and PATH.");
    target = rust.stdout.match(/^host:\s*(\S+)/m)?.[1];
  }
  if (!["x86_64-pc-windows-gnu", "x86_64-pc-windows-msvc"].includes(target)) throw new Error("A Windows x64 target is required.");
  const profile = process.env.WITHTYPE_PRIVATE_PROFILE || join(root, "private", "withtype-model-profile.json");
  if (!publicOnly && !existsSync(profile)) throw new Error("Missing private model profile. Set WITHTYPE_PRIVATE_PROFILE or create private/withtype-model-profile.json. Both editions are required.");
  const cargoArgs = ["--manifest-path", "src-tauri/Cargo.toml", "--target", target];
  run("cargo", ["test", ...cargoArgs, "--lib"]);
  // Bundle only in the isolated release pipeline, avoiding versioned installers in target/.
  run(process.execPath, ["node_modules/@tauri-apps/cli/tauri.js", "build", "--target", target, "--no-bundle"]);
  run("cargo", ["test", ...cargoArgs, "--release", "--features", "tauri/custom-protocol", "--lib", "production_assets_tests"]);
  const targetDir = process.env.CARGO_TARGET_DIR || join(root, "src-tauri", "target");
  const psArgs = ["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File",
    "scripts/release-windows.ps1", "-ReleaseDir", join(targetDir, target, "release"), "-Target", target];
  if (publicOnly) {
    psArgs.push("-PublicOnly");
  } else {
    psArgs.push("-ProfilePath", profile);
  }
  run("powershell.exe", psArgs);
} catch (error) {
  console.error(error.message);
  process.exitCode = 1;
}
