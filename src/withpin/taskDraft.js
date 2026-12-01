export const UNCERTAIN_SAVE = "未确认是否保存";

export function toLocalInput(date) {
  const local = new Date(date.getTime() - date.getTimezoneOffset() * 60_000);
  return local.toISOString().slice(0, 16);
}

function toTimestamp(value) {
  if (!value) return undefined;
  const date = new Date(value);
  if (!Number.isFinite(date.getTime()) || toLocalInput(date) !== value) {
    throw new Error("请填写有效的日期和时间。");
  }
  return date.toISOString();
}

export function fallbackTaskDraft(source) {
  const clean = String(source || "").trim();
  return {
    title: clean.split(/\r?\n/).find(Boolean)?.trim().slice(0, 300) || "",
    due: "",
    remind: "",
    excerpt: clean.slice(0, 1200),
  };
}

export function makeTaskRequest(draft, requestId, source) {
  const title = draft.title.trim();
  if (!title) throw new Error("请填写待办标题。");
  const due_at = toTimestamp(draft.due);
  const remind_at = toTimestamp(draft.remind);
  return {
    request_id: requestId, title,
    ...(due_at && { due_at }),
    ...(remind_at && { remind_at }),
    ...(source?.excerpt && { source }),
  };
}

function normalizeSuggestion(raw, source) {
  if (!raw || typeof raw !== "object" || typeof raw.title !== "string" || !raw.title.trim()) return null;
  const dates = { due: "", remind: "" };
  for (const key of ["due", "remind"]) {
    const value = typeof raw[key] === "string" ? raw[key].trim() : "";
    try { dates[key] = value && toTimestamp(value) ? value : ""; } catch { dates[key] = ""; }
  }
  const excerpt = typeof raw.excerpt === "string" ? raw.excerpt.trim() : "";
  return {
    title: raw.title.trim().slice(0, 300),
    ...dates,
    excerpt: excerpt && source.includes(excerpt) ? excerpt.slice(0, 1200) : "",
  };
}

/** Parse one or multiple structured task candidates from LLM JSON output. */
export function readTaskSuggestions(text, source = "") {
  const stripped = String(text || "").trim().replace(/^```(?:json)?\s*|\s*```$/gi, "");
  const raw = JSON.parse(stripped);
  const list = Array.isArray(raw)
    ? raw
    : Array.isArray(raw?.tasks)
      ? raw.tasks
      : raw && typeof raw === "object"
        ? [raw]
        : [];
  const seen = new Set();
  const items = [];
  for (const entry of list) {
    const item = normalizeSuggestion(entry, source);
    if (!item) continue;
    const key = `${item.title.toLowerCase()}|${item.due}|${item.remind}`;
    if (seen.has(key)) continue;
    seen.add(key);
    items.push(item);
    if (items.length >= 8) break;
  }
  return items;
}

export function readTaskSuggestion(text, source) {
  const items = readTaskSuggestions(text, source);
  if (!items.length) throw new Error("没有提取到明确的行动项。");
  return items[0];
}
