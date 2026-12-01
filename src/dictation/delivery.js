const STATUSES = new Set(["inserted", "sent", "copied", "retained", "pending"]);

export const MANUAL_INSERT_DELAY_SECONDS = 1;
export const MANUAL_INSERT_DELAY_MS = MANUAL_INSERT_DELAY_SECONDS * 1000;

export async function cancelPendingInput(pending, invoke) {
  const sessionId = pending.current;
  pending.current = null;
  if (sessionId) await invoke("cancel_paste", { sessionId }, () => Promise.resolve());
}

export function normalizeDelivery(value) {
  if (!value || !STATUSES.has(value.status)) {
    return { status: "retained", copied: false, pasted: false, message: "投递没有返回确认，结果已保留，请手动复制" };
  }
  return { status: value.status, copied: value.copied === true,
    pasted: value.status === "inserted" && value.pasted === true,
    message: String(value.message || ({ inserted: "已输入", sent: "已发送粘贴，尚未确认输入", copied: "已复制，可以粘贴", retained: "结果已保留，请手动复制", pending: "切回原输入框后自动填入（2 分钟内）" }[value.status])),
    ...(typeof value.reason === "string" ? { reason: value.reason } : {}),
    ...(value.diagnostics && typeof value.diagnostics === "object" ? { diagnostics: value.diagnostics } : {}) };
}

export async function copyResult(invoke, text, sessionId) {
  try {
    return normalizeDelivery(await invoke("copy_text", { text, sessionId }, async () => {
      await navigator.clipboard.writeText(text);
      return { status: "copied", copied: true, pasted: false, message: "已复制，可以粘贴" };
    }));
  } catch (error) {
    return { status: "retained", copied: false, pasted: false, message: `复制失败，结果已保留：${String(error?.message || error)}` };
  }
}

export function recentResult(history) {
  const entry = history.find(item => !item.archived && typeof item.text === "string" && item.text.trim());
  return entry ? { id: entry.id, text: entry.text, intent: entry.intent, ms: entry.ms, breakdown: entry.breakdown,
    delivery: entry.delivery, savedAt: entry.savedAt } : null;
}

export function needsResultCard(delivery) {
  if (delivery?.status === "sent") return delivery.copied === false;
  return !["inserted", "pending"].includes(delivery?.status);
}
