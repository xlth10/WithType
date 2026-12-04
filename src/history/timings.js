const STAGES = [
  { key: "audioMs", label: "录音" },
  { key: "asrMs", label: "识别", slowAt: 2500 },
  { key: "textMs", label: "整理", slowAt: 2500 },
  { key: "pasteMs", label: "上屏", slowAt: 750 },
];

export function historyTimingStages(timings) {
  return STAGES.flatMap(({ key, label, slowAt }) => {
    const ms = timings?.[key];
    if (!Number.isFinite(ms) || ms <= 0) return [];
    const duration = ms < 1000 ? `${Math.round(ms)}ms` : `${(ms / 1000).toFixed(1).replace(/\.0$/, "")}s`;
    return [{ key, label, duration, slow: slowAt !== undefined && ms >= slowAt }];
  });
}
