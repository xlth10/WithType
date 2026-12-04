import test from "node:test";
import assert from "node:assert/strict";
import { historyTimingStages } from "../src/history/timings.js";

test("history shows measured stages in order and marks only slow processing stages", () => {
  assert.deepEqual(historyTimingStages({ pasteMs: 42, audioMs: 7100, asrMs: 1100, textMs: 2700 }), [
    { key: "audioMs", label: "录音", duration: "7.1s", slow: false },
    { key: "asrMs", label: "识别", duration: "1.1s", slow: false },
    { key: "textMs", label: "整理", duration: "2.7s", slow: true },
    { key: "pasteMs", label: "上屏", duration: "42ms", slow: false },
  ]);
  assert.equal(historyTimingStages({ pasteMs: 750 })[0].slow, true);
});

test("missing or skipped stages do not appear as zero-duration readings", () => {
  assert.deepEqual(historyTimingStages(), []);
  assert.deepEqual(historyTimingStages({ asrMs: 0, pasteMs: -1, textMs: NaN, audioMs: "400" }), []);
});
