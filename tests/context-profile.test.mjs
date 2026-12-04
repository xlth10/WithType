import test from "node:test";
import assert from "node:assert/strict";
import { resolveContextProfile } from "../src/text/contextProfile.js";
import { buildMessages } from "../src/text/builtinSkills.js";
import { DEFAULT_SETTINGS, normalizeSettings } from "../src/text/settingsMigration.js";
import { createPipeline } from "../src/dictation/pipeline.js";

test("classifies native app names and ignores unknown apps", () => {
  for (const [app, profile] of [["Code.exe", "code"], ["com.microsoft.VSCode", "code"], ["微信", "chat"], ["lark", "chat"], ["OUTLOOK.EXE", "mail"], ["飞书文档", "doc"], ["com.microsoft.Word", "doc"], ["Chrome", "general"], [null, "general"]]) {
    assert.equal(resolveContextProfile(app), profile);
  }
  assert.equal(resolveContextProfile("Cursor", false), "general");
  assert.equal(normalizeSettings({}).settings.textContextAware, true);
  assert.equal(normalizeSettings({ textContextAware: false }).settings.textContextAware, false);
});

test("only text organization uses scene styles and only from the fixed set", () => {
  for (const task of ["smart", "skill", "translate", "ask", "command"]) {
    const request = { task, instruction: "整理", rawText: "口述原文" };
    assert.equal(buildMessages({ ...request, contextProfile: "private-title" })[0].content, buildMessages(request)[0].content);
    assert.equal(buildMessages({ ...request, contextProfile: "chat" })[0].content.includes("自然口语"), ["smart", "skill"].includes(task));
  }
});

test("real pipeline sends a fixed scene style without window metadata", async () => {
  for (const enabled of [true, false]) {
    let request;
    const pipeline = createPipeline({ invoke: async (command, payload) => {
      if (command === "process_text") {
        request = payload.request;
        return { text: "请查看订单，然后在 GitHub 搜索 test_case。" };
      }
      if (command === "paste_text") return { status: "inserted", copied: true, pasted: true };
      return null;
    } });
    await pipeline.retry({ intent: "dictation", rawText: "我想先看一下这个订单，然后麻烦你在 GitHub 搜索这个 test_case，最后请告诉我处理结果。", settings: { ...DEFAULT_SETTINGS, processingMode: "smart", textEndpoint: "https://text.example/v1", textModel: "model", textContextAware: enabled }, windowContext: { app: "com.microsoft.VSCode", title: "private-token-1234", value: "private-field-9876" } });
    const serialized = JSON.stringify(request);
    assert.ok(request);
    assert.equal(serialized.includes("下划线"), enabled);
    for (const privateValue of ["com.microsoft.VSCode", "private-token-1234", "private-field-9876"]) assert.ok(!serialized.includes(privateValue));
  }
});
