import { test } from "node:test";
import assert from "node:assert/strict";
import { checkMacPermissions, guideMacPermissions } from "../src/dictation/macPermissions.js";

function mock({ microphone = "notDetermined", speech = "notDetermined", accessibility = false, microphoneResult = "authorized", speechResult = "authorized" } = {}) {
  const calls = [];
  const invoke = async (command, args) => {
    calls.push([command, args]);
    if (command === "microphone_permission_status") return args.requestAuthorization ? microphoneResult : microphone;
    if (command === "apple_speech_status") return { authorization: args.requestAuthorization ? speechResult : speech };
    if (command === "get_vocabulary_learning_capability") return { permissionGranted: accessibility };
    if (command === "open_macos_privacy_settings") return undefined;
    throw new Error(`Unexpected command ${command}`);
  };
  return { calls, invoke };
}

test("只读检查不申请权限；非 Apple ASR 不请求语音识别", async () => {
  const m = mock();
  assert.deepEqual(await checkMacPermissions({ ...m, locale: "zh-CN", apple: false }), { microphone: "notDetermined", speech: "notNeeded", accessibility: "denied" });
  assert.deepEqual(m.calls.map(([name]) => name), ["microphone_permission_status", "get_vocabulary_learning_capability"]);
  assert.equal(m.calls[0][1].requestAuthorization, false);
});

test("一键按顺序请求麦克风、语音，最后打开辅助功能设置", async () => {
  const m = mock(); const updates = [];
  const result = await guideMacPermissions({ ...m, locale: "zh-CN", apple: true, onUpdate: (value) => updates.push(value) });
  assert.deepEqual(result, { microphone: "authorized", speech: "authorized", accessibility: "denied" });
  assert.deepEqual(m.calls.slice(3), [
    ["microphone_permission_status", { requestAuthorization: true }],
    ["apple_speech_status", { locale: "zh-CN", requestAuthorization: true }],
    ["open_macos_privacy_settings", { permission: "accessibility" }],
  ]);
  assert.equal(updates.length, 3);
});

test("用户拒绝麦克风后停止后续弹窗，保留可修复状态", async () => {
  const m = mock({ microphoneResult: "denied" });
  const state = await guideMacPermissions({ ...m, locale: "zh-CN", apple: true });
  assert.equal(state.microphone, "denied");
  assert.equal(m.calls.some(([name, args]) => name === "apple_speech_status" && args.requestAuthorization), false);
  assert.equal(m.calls.some(([name]) => name === "open_macos_privacy_settings"), false);
});

test("已授权不重复弹窗；系统限制不尝试再次申请", async () => {
  const granted = mock({ microphone: "authorized", speech: "authorized", accessibility: true });
  await guideMacPermissions({ ...granted, locale: "zh-CN", apple: true });
  assert.equal(granted.calls.length, 3);
  const restricted = mock({ microphone: "restricted" });
  await guideMacPermissions({ ...restricted, locale: "zh-CN", apple: true });
  assert.equal(restricted.calls.length, 3);
});
