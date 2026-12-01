import { test } from "node:test";
import assert from "node:assert/strict";
import { createPipeline } from "../src/dictation/pipeline.js";
import { copyResult, cancelPendingInput, MANUAL_INSERT_DELAY_MS, MANUAL_INSERT_DELAY_SECONDS, normalizeDelivery, recentResult, needsResultCard } from "../src/dictation/delivery.js";

const settings = { autoPaste: true, processingMode: "original", vocabulary: "", autoLearn: false };
const audio = { bytes: [0], filename: "test.wav", mime: "audio/wav", audioMs: 1000 };
const copied = { status: "copied", copied: true, pasted: false, message: "已复制" };

test("manual insertion uses a one-second countdown", () => {
  assert.equal(MANUAL_INSERT_DELAY_SECONDS, 1);
  assert.equal(MANUAL_INSERT_DELAY_MS, 1000);
});

test("a replacement action clears the old pending receipt and waits for native cancellation", async () => {
  const pending = { current: "old-session" }, calls = [];
  let finish;
  const cancellation = cancelPendingInput(pending, (name, args) => {
    calls.push({ name, args });
    return new Promise(resolve => { finish = resolve; });
  });
  assert.equal(pending.current, null, "late old-session receipts must not replace the new action");
  let started = false;
  const next = cancellation.then(() => { started = true; });
  await Promise.resolve();
  assert.equal(started, false, "the target-selection countdown must wait for native cancellation");
  assert.deepEqual(calls, [{ name: "cancel_paste", args: { sessionId: "old-session" } }]);
  finish(); await next;
  assert.equal(started, true);
  await cancelPendingInput(pending, () => { throw new Error("nothing left to cancel"); });
});
function setup(handlers) {
  const events = [], calls = [];
  const pipeline = createPipeline({ invoke: async (name, args) => {
    calls.push(name);
    if (handlers[name]) return handlers[name](args);
    if (name === "transcribe_audio") return { text: "完整正文" };
    throw new Error(name);
  }, onEvent: event => events.push(event) });
  return { pipeline, events, calls };
}

test("missing native result and key submission never claim confirmed insertion", () => {
  assert.equal(normalizeDelivery(undefined).status, "retained");
  const sent = normalizeDelivery({ status: "sent", pasted: true, copied: true });
  assert.equal(sent.pasted, false);
  assert.equal(needsResultCard(sent), false);
});

test("waiting for the original field preserves pending without claiming input or opening a focusable card", async () => {
  const { pipeline, events } = setup({ paste_text: () => ({
    status: "pending", copied: true, pasted: false, reason: "focus_changed",
    message: "切回原输入框后自动填入（2 分钟内）",
  }) });
  const result = await pipeline.complete({ snapshot: pipeline.begin({ intent: "dictation", settings }), audio });
  assert.equal(result.ok, true);
  assert.equal(result.delivery.status, "pending");
  assert.equal(result.pasted, false);
  assert.equal(events.at(-1).delivery.copied, true);
  assert.equal(events.at(-1).text, "完整正文");
  assert.equal(needsResultCard(result.delivery), false);
});

test("completed paste sends stay quiet while unsent results keep their recovery card", () => {
  for (const status of ["inserted", "sent"]) {
    assert.equal(needsResultCard(normalizeDelivery({ status, copied: true })), false, status);
  }
  assert.equal(needsResultCard({ status: "sent", copied: false }), true, "sent without copy");
  for (const status of ["copied", "retained"]) {
    assert.equal(needsResultCard(normalizeDelivery({ status })), true, status);
  }
  assert.equal(needsResultCard(normalizeDelivery(undefined)), true);
});

test("unconfirmed paste keeps complete body and provides recovery outcome", async () => {
  const { pipeline, events } = setup({ paste_text: () => ({ status: "sent", copied: true, pasted: false }) });
  const result = await pipeline.complete({ snapshot: pipeline.begin({ intent: "dictation", settings }), audio });
  assert.equal(result.ok, true);
  assert.equal(result.pasted, false);
  assert.equal(events.at(-1).delivery.status, "sent");
  assert.equal(events.at(-1).text, "完整正文");
  assert.equal(needsResultCard(events.at(-1).delivery), false);
});

test("failed key submission still exposes the full result in a recovery card", async () => {
  const { pipeline, events } = setup({
    paste_text: () => ({ status: "copied", copied: true, pasted: false, reason: "send_failed" }),
  });
  const result = await pipeline.complete({ snapshot: pipeline.begin({ intent: "dictation", settings }), audio });
  assert.equal(result.pasted, false);
  assert.equal(events.at(-1).text, "完整正文");
  assert.equal(needsResultCard(events.at(-1).delivery), true);
});

test("paste exception actually attempts copy fallback before reporting failure", async () => {
  const { pipeline, calls, events } = setup({ paste_text: () => { throw new Error("input blocked"); }, copy_text: () => copied });
  const result = await pipeline.complete({ snapshot: pipeline.begin({ intent: "dictation", settings }), audio });
  assert.deepEqual(calls, ["transcribe_audio", "paste_text", "copy_text"]);
  assert.equal(result.delivery.copied, true);
  assert.equal(events.at(-1).type, "paste-failed");
  assert.equal(events.at(-1).text, "完整正文");
});

test("copy failure is retained, not successful completion or insertion", async () => {
  const { pipeline, events } = setup({ copy_text: () => { throw new Error("clipboard unavailable"); } });
  const result = await pipeline.complete({ snapshot: pipeline.begin({ intent: "dictation", settings: { ...settings, autoPaste: false } }), audio });
  assert.equal(result.ok, false);
  assert.equal(result.stage, "copy");
  assert.equal(events.at(-1).delivery.status, "retained");
  assert.equal(events.at(-1).delivery.copied, false);
  assert.equal(events.at(-1).text, "完整正文");
  assert.match(events.at(-1).delivery.message, /clipboard unavailable/);
});

test("retry and original recovery do not inject text into settings window", async () => {
  for (const method of ["retry", "insertRaw"]) {
    const { pipeline, calls } = setup({ copy_text: () => copied });
    const result = await pipeline[method]({ intent: "dictation", rawText: "恢复正文", settings });
    assert.equal(result.delivery.status, "copied");
    assert.deepEqual(calls, ["capture_input_target", "copy_text"]);
    assert.equal(result.pasted, false);
  }
});

test("explicit insertion captures the chosen target before pasting", async () => {
  let learn;
  const { pipeline, calls } = setup({ capture_input_target: () => {}, paste_text: args => { learn = args.learn; return { status: "inserted", pasted: true, copied: true }; } });
  const result = await pipeline.insertResult({ text: "选择目标后的正文", settings: { ...settings, autoLearn: true } });
  assert.deepEqual(calls, ["capture_input_target", "paste_text"]);
  assert.equal(result.pasted, true);
  assert.equal(learn, false, "历史或生成内容的显式输入不学习纠正词汇");
});

test("target capture failure still delivers a recoverable result", async () => {
  const { pipeline, events } = setup({ capture_input_target: () => { throw new Error("provider timeout"); }, paste_text: () => copied });
  const result = await pipeline.insertResult({ text: "保留完整正文", settings });
  assert.equal(result.delivery.status, "copied");
  assert.equal(events.at(-1).text, "保留完整正文");
});

test("capture failure explains why automatic insertion was skipped without losing the transcript", async () => {
  const { pipeline, events } = setup({
    capture_input_target: () => { throw new Error("provider timeout"); },
    paste_text: () => copied,
  });
  const result = await pipeline.insertResult({ text: "保留完整正文", settings });
  assert.equal(result.delivery.status, "copied");
  assert.equal(result.delivery.reason, "capture_failed");
  assert.match(result.delivery.message, /输入位置检查失败/);
  const capture = events.find(event => event.type === "input-target");
  assert.equal(capture.capture.error, "provider timeout");
  assert.equal(events.at(-1).text, "保留完整正文");
});

test("recording adopts its native target once and delivery waits for that capture", async () => {
  let resolveCapture, markCaptured, captureArgs;
  const captured = new Promise(resolve => { markCaptured = resolve; });
  const { pipeline, calls, events } = setup({
    capture_input_target: args => {
      captureArgs = args;
      markCaptured();
      return new Promise(resolve => { resolveCapture = resolve; });
    },
    paste_text: () => copied,
  });
  const snapshot = pipeline.begin({ intent: "dictation", settings, inputToken: "input-4-7" });
  const firstCapture = pipeline.captureTarget(snapshot);
  assert.equal(pipeline.captureTarget(snapshot), firstCapture);
  const running = pipeline.complete({ snapshot, audio });
  await captured;
  assert.deepEqual(captureArgs, { sessionId: snapshot.requestId, inputToken: "input-4-7" });
  assert.equal(calls.includes("paste_text"), false);
  resolveCapture({ reason: "compatibility", message: "已找到输入位置", elapsedMs: 25 });
  const result = await running;
  assert.equal(calls.filter(name => name === "capture_input_target").length, 1);
  assert.equal(calls.filter(name => name === "paste_text").length, 1);
  assert.equal(result.delivery.capture.reason, "compatibility");
  assert.equal(events.at(-1).timings.captureMs, 25);
});

test("cancellation during target capture prevents late paste and late target events", async () => {
  let resolveCapture, markCaptured;
  const captured = new Promise(resolve => { markCaptured = resolve; });
  const { pipeline, calls, events } = setup({
    capture_input_target: () => {
      markCaptured();
      return new Promise(resolve => { resolveCapture = resolve; });
    },
    paste_text: () => copied,
    cancel_paste: () => {}, cancel_audio_session: () => {}, cancel_text_request: () => {},
  });
  const snapshot = pipeline.begin({ intent: "dictation", settings });
  pipeline.captureTarget(snapshot);
  const running = pipeline.complete({ snapshot, audio });
  await captured;
  pipeline.cancel();
  resolveCapture({ reason: "ready", elapsedMs: 30 });
  assert.equal((await running).stale, true);
  assert.equal(calls.includes("paste_text"), false);
  assert.equal(events.some(event => ["input-target", "done", "paste-failed"].includes(event.type)), false);
});

test("manual insertion captures the newly chosen target instead of adopting a recording token", async () => {
  let captureArgs;
  const { pipeline } = setup({
    capture_input_target: args => { captureArgs = args; return { reason: "ready", elapsedMs: 10 }; },
    paste_text: () => copied,
  });
  await pipeline.insertResult({ text: "正文", settings, inputToken: "old-recording-target" });
  assert.equal(Object.hasOwn(captureArgs, "inputToken"), false);
});

test("native rejection and verification diagnostics survive result normalization", () => {
  const result = normalizeDelivery({ status: "sent", copied: true, pasted: false,
    reason: "sent_unverified", diagnostics: { captureMs: 12, verifyMs: 680, sentEvents: 4 } });
  assert.equal(result.reason, "sent_unverified");
  assert.deepEqual(result.diagnostics, { captureMs: 12, verifyMs: 680, sentEvents: 4 });
  assert.equal(result.pasted, false);
});

test("already committed result is archived after cancellation without done UI event", async () => {
  let resolve;
  const { pipeline, events } = setup({ paste_text: () => new Promise(r => { resolve = r; }), cancel_paste: () => {}, cancel_audio_session: () => {}, cancel_text_request: () => {} });
  const running = pipeline.complete({ snapshot: pipeline.begin({ intent: "dictation", settings }), audio });
  await new Promise(r => setTimeout(r, 0));
  pipeline.cancel();
  resolve({ status: "retained", copied: true, pasted: false, message: "输入尚未确认" });
  const result = await running;
  assert.equal(result.stale, true);
  assert.equal(events.at(-1).type, "archived-result");
  assert.equal(events.some(e => e.type === "done"), false);
});

test("copy fallback committed during cancellation is also recoverable", async () => {
  let resolve;
  const { pipeline, events } = setup({ paste_text: () => { throw new Error("blocked"); }, copy_text: () => new Promise(r => { resolve = r; }), cancel_paste: () => {}, cancel_audio_session: () => {}, cancel_text_request: () => {} });
  const running = pipeline.complete({ snapshot: pipeline.begin({ intent: "dictation", settings }), audio });
  await new Promise(r => setTimeout(r, 0));
  pipeline.cancel();
  resolve(copied);
  assert.equal((await running).stale, true);
  assert.equal(events.at(-1).type, "archived-result");
  assert.equal(events.some(e => ["done", "paste-failed"].includes(e.type)), false);
});

test("latest recoverable result is restored from persisted history, not clipboard", async () => {
  assert.equal(recentResult([{ text: "取消后已提交的正文", archived: true, savedAt: 4 }, { text: "", savedAt: 3 }, { text: "上次完成", savedAt: 2 }]).text, "上次完成");
  assert.equal(recentResult([]), null);
  const result = await copyResult(async () => { throw new Error("denied"); }, "保留正文");
  assert.equal(result.copied, false);
  assert.equal(result.status, "retained");
});
