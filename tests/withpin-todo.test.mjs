import assert from "node:assert/strict";
import { test } from "node:test";
import { fallbackTaskDraft, makeTaskRequest, readTaskSuggestion, readTaskSuggestions } from "../src/withpin/taskDraft.js";
import { normalizeSettings } from "../src/text/settingsMigration.js";
import { createPipeline } from "../src/dictation/pipeline.js";

test("readTaskSuggestions parses multiple tasks, validates dates, deduplicates and checks verbatim excerpts", () => {
  const source = "上午和客户对完报价。明天上午十点提醒我给小王发新版报价单，周五下午五点前发给客户确认。另外把合同给法务过一下。";
  const output = "```json\n" + JSON.stringify({
    tasks: [
      { title: "给小王发新版报价单", due: "2026-11-30T17:00", remind: "2026-11-29T10:00", excerpt: "明天上午十点提醒我给小王发新版报价单" },
      { title: "给小王发新版报价单", due: "2026-11-30T17:00", remind: "2026-11-29T10:00", excerpt: "重复项应被去重" },
      { title: "把合同发给法务审阅", due: "invalid-date", remind: "", excerpt: "不是原文里的句子" },
      { title: "   ", due: "", remind: "", excerpt: "" },
    ],
  }) + "\n```";
  const items = readTaskSuggestions(output, source);
  assert.equal(items.length, 2);
  assert.equal(items[0].title, "给小王发新版报价单");
  assert.equal(items[0].due, "2026-11-30T17:00");
  assert.equal(items[0].remind, "2026-11-29T10:00");
  assert.equal(items[0].excerpt, "明天上午十点提醒我给小王发新版报价单");
  assert.equal(items[1].title, "把合同发给法务审阅");
  assert.equal(items[1].due, "");
  assert.equal(items[1].excerpt, "");

  assert.deepEqual(readTaskSuggestions('{"tasks":[]}', source), []);
  assert.throws(() => readTaskSuggestion('{"tasks":[]}', source), /没有提取到明确的行动项/);
});

test("fallbackTaskDraft and makeTaskRequest preserve title and source excerpt cleanly", () => {
  const draft = fallbackTaskDraft("明天十点提醒我催合同\n补充细节");
  assert.equal(draft.title, "明天十点提醒我催合同");
  const request = makeTaskRequest({ title: draft.title, due: "", remind: "" }, "9e879603-15a3-4276-9315-a2b1ca0d1a60", { app: "WithType", ref: "withtype://history/1", excerpt: draft.excerpt });
  assert.equal(request.title, "明天十点提醒我催合同");
  assert.equal(request.source.ref, "withtype://history/1");
});

test("settings migration preserves todo actionType", () => {
  const { settings } = normalizeSettings({ actionType: "todo" }, "macos");
  assert.equal(settings.actionType, "todo");
});

test("pipeline todo intent emits answer card event without pasting or rewriting", async () => {
  const events = [];
  const calls = [];
  const pipeline = createPipeline({
    invoke: async (cmd) => {
      calls.push(cmd);
      if (cmd === "transcribe_audio") return { text: "下午两点提醒我整理客户反馈", durationMs: 210 };
      throw new Error(`unexpected invoke: ${cmd}`);
    },
    onEvent: (event) => events.push(event),
  });
  const { settings } = normalizeSettings({ actionType: "todo", processingMode: "smart" }, "macos");
  const snapshot = pipeline.begin({ intent: "todo", settings });
  const result = await pipeline.complete({
    snapshot,
    audio: { audioBase64: "AA==", filename: "todo.wav", audioMs: 1200, encodeMs: 5 },
  });
  assert.equal(result.ok, true);
  assert.equal(result.intent, "todo");
  assert.equal(result.pasted, false);
  assert.ok(!calls.includes("paste_text"), "todo intent must never paste into external app");
  assert.ok(!calls.includes("process_text"), "todo intent must not run dictation rewrite before card");
  const answer = events.find((e) => e.type === "answer");
  assert.ok(answer);
  assert.equal(answer.intent, "todo");
  assert.equal(answer.text, "下午两点提醒我整理客户反馈");
});
