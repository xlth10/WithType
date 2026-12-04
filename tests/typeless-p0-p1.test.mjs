import assert from "node:assert/strict";
import { test } from "node:test";
import { formatCjkSpacing } from "../src/text/localText.js";
import { SMART_INSTRUCTION, buildMessages, formatHotWordsHint } from "../src/text/builtinSkills.js";
import { displayShortcut, singleModifierFromCode } from "../src/shortcuts/capture.js";
import { shortcutConflict, shortcutKey } from "../src/text/settingsMigration.js";
import { createPipeline } from "../src/dictation/pipeline.js";
import { DEFAULT_SETTINGS } from "../src/text/settingsMigration.js";
import { cleanShortFillers } from "../src/text/localText.js";
import { hasSpokenDisfluency, needsSmartEditing } from "../src/text/dictationRouting.js";

test("formatCjkSpacing 在中英词边界补单个空格并保留中文数字习惯与换行", () => {
  assert.equal(formatCjkSpacing("测试一下Typeless的使用体验"), "测试一下 Typeless 的使用体验");
  assert.equal(formatCjkSpacing("支持Claude、ChatGPT和Qwen3模型"), "支持 Claude、ChatGPT 和 Qwen3 模型");
  assert.equal(formatCjkSpacing("测试  Claude  体验"), "测试 Claude 体验");
  assert.equal(formatCjkSpacing("明天三点，预算是5万，不是50万。"), "明天三点，预算是5万，不是50万。");
  assert.equal(formatCjkSpacing("第1个GPT-4o模型，v2.0版本， 完成度 30% 。"), "第1个 GPT-4o 模型，v2.0 版本，完成度 30%。");
  assert.equal(formatCjkSpacing("总结：\n\n1. 测试Typeless\n2. 对比Claude"), "总结：\n\n1. 测试 Typeless\n2. 对比 Claude");
});

test("formatHotWordsHint 去重保留大小写并只注入非 command 任务", () => {
  assert.equal(formatHotWordsHint([]), "");
  const hint = formatHotWordsHint(["Claude", "claude", "ChatGPT", "Typeless"]);
  assert.ok(hint.includes("Claude、ChatGPT、Typeless"));
  assert.equal(hint.match(/Claude/gi)?.length, 1);

  const smart = buildMessages({
    task: "smart",
    instruction: SMART_INSTRUCTION,
    rawText: "试一下克劳德",
    hotWords: ["Claude", "Typeless"],
  });
  assert.ok(smart[0].content.includes("专有名词参考"));
  assert.ok(smart[0].content.includes("Claude、Typeless"));

  const cmd = buildMessages({
    task: "command",
    instruction: "按指令生成",
    rawText: "写封邮件",
    hotWords: ["Claude"],
  });
  assert.ok(!cmd[0].content.includes("专有名词参考"));
});

test("pipeline 将热词传给 LLM 并对非原文结果做确定性中英排版", async () => {
  let sentSystem = "";
  const pipeline = createPipeline({
    invoke: async (command, payload) => {
      if (command === "transcribe_audio") {
        return { text: "我想对比一下Claude和Typeless的体验，比如在GitHub上写代码、写文档和日常沟通这三件事。" };
      }
      if (command === "process_text") {
        sentSystem = payload.request.messages[0].content;
        return { text: "我想对比一下Claude和Typeless的体验，比如在GitHub上写代码、写文档和日常沟通。" };
      }
      if (command === "paste_text") return { status: "inserted", copied: true, pasted: true };
      return null;
    },
  });
  const settings = {
    ...DEFAULT_SETTINGS,
    processingMode: "smart",
    textEndpoint: "https://text.example/v1",
    textModel: "qwen",
    vocabulary: "",
    learnedEntries: [{ kind: "hotword", source: "auto", target: "Typeless" }],
  };
  const result = await pipeline.complete({
    snapshot: pipeline.begin({ intent: "dictation", settings }),
    audio: { audioBase64: "UklGRg==", filename: "test.wav", audioMs: 4000 },
  });
  assert.equal(result.ok, true);
  assert.ok(sentSystem.includes("Typeless"));
  assert.equal(result.text, "我想对比一下 Claude 和 Typeless 的体验，比如在 GitHub 上写代码、写文档和日常沟通。");
});

test("单修饰键编码、别名归一化、显示与冲突检测保持一致", () => {
  assert.equal(singleModifierFromCode("AltRight"), "RightOption");
  assert.equal(singleModifierFromCode("MetaRight"), "RightCommand");
  assert.equal(displayShortcut("RightOption", "MacIntel"), "Right ⌥ Option");
  assert.equal(displayShortcut("RightCommand", "MacIntel"), "Right ⌘ Cmd");
  assert.equal(shortcutKey("RightOption"), "rightoption");
  assert.equal(shortcutKey("right alt"), "rightoption");
  assert.notEqual(shortcutKey("RightOption"), shortcutKey("LeftOption"));
  assert.notEqual(shortcutKey("RightOption"), shortcutKey("Alt+Space"));
  assert.equal(
    shortcutConflict({ shortcut: "RightOption", askShortcut: "RightCommand", actionShortcut: "", copyShortcut: "", phraseShortcut: "" }, "ask", "right alt"),
    "dictation",
  );
});

test("短句口水词检测准确分流，不误伤干净短句", () => {
  for (const dirty of [
    "嗯，明天开会。",
    "呃先发给我",
    "那个，我们开始吧",
    "我觉得，我觉得可以",
    "就是，这样也行",
    "好，对吧，就这么定",
  ]) {
    assert.equal(hasSpokenDisfluency(dirty), true, dirty);
    assert.equal(needsSmartEditing(dirty, 15), true, dirty);
  }
  for (const clean of ["明天开会。", "不要发送。", "这个不对称。", "不要付款", "那个问题", "嗯"]) {
    assert.equal(hasSpokenDisfluency(clean), false, clean);
  }
});

test("cleanShortFillers 与流水线在短句口水词与无文字服务兜底时生效", async () => {
  assert.equal(cleanShortFillers("嗯，那个，其实就是说，明天开会。"), "明天开会。");
  assert.equal(cleanShortFillers("嗯"), "嗯");
  assert.ok(SMART_INSTRUCTION.includes("中文同音/近音错字纠偏"));
  assert.ok(SMART_INSTRUCTION.includes("果断删去前面没说完的半句"));

  let llmCalls = 0;
  const smartPipeline = createPipeline({
    invoke: async (command) => {
      if (command === "transcribe_audio") return { text: "嗯，那个，明天开会。" };
      if (command === "process_text") { llmCalls += 1; return { text: "明天开会" }; }
      if (command === "paste_text") return { status: "inserted", copied: true, pasted: true };
      return null;
    },
  });
  const res = await smartPipeline.complete({
    snapshot: smartPipeline.begin({
      intent: "dictation",
      settings: { ...DEFAULT_SETTINGS, processingMode: "smart", textEndpoint: "https://text.example/v1", textModel: "qwen", vocabulary: "" },
    }),
    audio: { audioBase64: "UklGRg==", filename: "test.wav", audioMs: 1200 },
  });
  assert.equal(llmCalls, 1);
  assert.equal(res.text, "明天开会");

  const offlinePipeline = createPipeline({
    invoke: async (command) => {
      if (command === "transcribe_audio") return { text: "嗯，那个，先这样吧。" };
      if (command === "paste_text") return { status: "inserted", copied: true, pasted: true };
      return null;
    },
  });
  const offlineRes = await offlinePipeline.complete({
    snapshot: offlinePipeline.begin({
      intent: "dictation",
      settings: { ...DEFAULT_SETTINGS, processingMode: "smart", textEndpoint: "", textModel: "", vocabulary: "" },
    }),
    audio: { audioBase64: "UklGRg==", filename: "test.wav", audioMs: 1200 },
  });
  assert.equal(offlineRes.text, "先这样吧");
});

test("Windows accepts only the three right-hand single modifiers and canonicalizes Alt", () => {
  assert.equal(singleModifierFromCode("AltRight", "windows"), "RightAlt");
  assert.equal(singleModifierFromCode("ControlRight", "windows"), "RightControl");
  assert.equal(singleModifierFromCode("ShiftRight", "windows"), "RightShift");
  for (const key of ["AltLeft", "ControlLeft", "MetaRight", "KeyC"]) assert.equal(singleModifierFromCode(key, "windows"), null);
  assert.equal(shortcutKey("RightAlt"), shortcutKey("RightOption"));
  assert.equal(displayShortcut("RightAlt", "Win32"), "Right Alt");
});
