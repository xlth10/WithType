import { useEffect, useRef, useState } from "react";
import { fallbackTaskDraft, makeTaskRequest, readTaskSuggestion, readTaskSuggestions, toLocalInput, UNCERTAIN_SAVE } from "../withpin/taskDraft.js";

const describe = (error) => String(error?.message || error);
// Retain unfinished submissions while this window stays alive, even when changing pages.
const submissions = new Map();

function formatReminderTime(localValue) {
  if (!localValue) return "";
  const date = new Date(localValue);
  if (!Number.isFinite(date.getTime())) return "";
  const now = new Date();
  const hhmm = `${String(date.getHours()).padStart(2, "0")}:${String(date.getMinutes()).padStart(2, "0")}`;
  const sameDay = date.getFullYear() === now.getFullYear() && date.getMonth() === now.getMonth() && date.getDate() === now.getDate();
  return sameDay ? hhmm : `${date.getMonth() + 1}月${date.getDate()}日 ${hhmm}`;
}

function receiptLabel(receipt, remindLocal) {
  if (!receipt) return "";
  if (receipt.reminder_status === "failed") return "已添加，提醒未设好。请打开待办检查通知权限或重设时间。";
  if (receipt.reminder_status === "scheduled") {
    const label = formatReminderTime(remindLocal);
    return label ? `已添加，${label} 提醒。` : "已添加，提醒已设好。";
  }
  return "已添加。";
}

export function WithPinConnection({ connected, invoke, onChange }) {
  const [busy, setBusy] = useState(false);
  const [liveState, setLiveState] = useState(connected ? "checking" : "disconnected");
  const [status, setStatus] = useState(null);

  const probeLive = async () => {
    try {
      const state = await invoke("withpin_status", {}, () => (connected ? "connected" : "disconnected"));
      setLiveState(state);
    } catch {
      setLiveState(connected ? "offline" : "disconnected");
    }
  };

  useEffect(() => {
    if (!connected) {
      setLiveState("disconnected");
      return undefined;
    }
    setLiveState("checking");
    void probeLive();
    const onFocus = () => { void probeLive(); };
    window.addEventListener("focus", onFocus);
    return () => window.removeEventListener("focus", onFocus);
  }, [connected]);

  async function change() {
    setBusy(true);
    setStatus(null);
    try {
      await invoke("withpin_connection", { connect: !connected });
      onChange(!connected);
      setLiveState(!connected ? "connected" : "disconnected");
      setStatus({ ok: true, text: connected ? "已断开与 WithPin 的连接。" : "已连接，可以通过「口述待办」快捷键、结果卡或历史记录存入待办。" });
    } catch (error) { setStatus({ ok: false, text: describe(error) }); }
    finally { setBusy(false); }
  }

  const badgeClass = liveState === "connected" ? "success" : liveState === "offline" ? "warn" : "";
  const badgeText = liveState === "connected"
    ? "已连接 WithPin"
    : liveState === "offline"
      ? "WithPin 未运行或未授权"
      : liveState === "checking"
        ? "正在检测连接…"
        : "未连接";

  return <>
    <header className="model-section-heading">
      <div><h2 id="withpin-link-heading">跨 App 联动</h2></div>
      <div className={`connection-badge ${badgeClass}`}>{badgeText}</div>
    </header>
    <div className="withpin-settings panel form-panel">
      <div className="panel-title"><div><h3>WithPin · 续页</h3><p>先在 WithPin 设置中允许本机 WithType 创建待办，再回到这里连接。连接后可在「快捷键」页将第三个动作设为「口述待办」，或从会议纪要结果卡自动提取待办。</p></div></div>
      <div className="form-actions">
        {connected && <button type="button" className="button secondary" onClick={() => void probeLive()} disabled={busy}>重新检测</button>}
        <button type="button" className="button secondary" onClick={() => invoke("withpin_open", {}).catch((error) => setStatus({ ok: false, text: describe(error) }))}>打开 WithPin 设置</button>
        <button type="button" className={`button ${connected ? "secondary" : "primary"}`} onClick={change} disabled={busy}>{connected ? "断开连接" : "连接 WithPin"}</button>
      </div>
      {liveState === "offline" && !status && <p className="test-result warn" role="status">当前未检测到运行中的 WithPin 或授权已关闭。打开 WithPin 后会自动恢复，也可以随时断开连接。</p>}
      {status && <p className={`test-result ${status.ok ? "success" : "error"}`} role={status.ok ? "status" : "alert"}>{status.text}</p>}
    </div>
  </>;
}

export function WithPinDraft({ text, sourceRef, draftKey, connection, onClose, autoExtract = false, defaultKeepSource = false, heading = "存为待办 · WithPin" }) {
  const [recovered] = useState(() => draftKey ? submissions.get(draftKey) : undefined);
  const sourceText = String(text || "").trim();
  const initial = fallbackTaskDraft(sourceText);
  const [draft, setDraft] = useState(() => recovered?.draft ?? ({ title: initial.title, due: "", remind: "" }));
  const [excerpt, setExcerpt] = useState(recovered?.excerpt ?? initial.excerpt);
  const [keepSource, setKeepSource] = useState(recovered?.keepSource ?? defaultKeepSource);
  const [busy, setBusy] = useState("");
  const [error, setError] = useState(recovered && !recovered.receipt ? "上次保存结果待确认。可以重试同一条提交。" : "");
  const [notice, setNotice] = useState("");
  const [receipt, setReceipt] = useState(recovered?.receipt ?? null);
  const [retry, setRetry] = useState(Boolean(recovered && !recovered.receipt));
  const submission = useRef(recovered ?? null);
  const active = useRef(false);
  const autoRanRef = useRef(false);
  const titleInputRef = useRef(null);
  const disabled = Boolean(busy || receipt || retry);

  function close() {
    if (draftKey) submissions.delete(draftKey);
    onClose();
  }

  async function extract({ silent = false } = {}) {
    if (!connection?.extract || active.current || receipt || retry) return;
    const input = sourceText.slice(0, 6000);
    if (!input) return;
    active.current = true;
    setBusy("正在解析标题与时间…");
    if (!silent) { setError(""); setNotice(""); }
    try {
      const now = toLocalInput(new Date());
      const result = await connection.extract(input, now);
      const suggestion = readTaskSuggestion(result, input);
      setDraft({ title: suggestion.title, due: suggestion.due, remind: suggestion.remind });
      if (suggestion.excerpt) setExcerpt(suggestion.excerpt);
      setNotice("已自动提取标题与时间，回车即可保存。");
    } catch (failure) {
      if (!silent) setError(`提取失败，可手动填写。${describe(failure)}`);
    } finally {
      active.current = false;
      setBusy("");
      requestAnimationFrame(() => titleInputRef.current?.focus());
    }
  }

  useEffect(() => {
    if (!autoExtract || autoRanRef.current || recovered || !connection?.extract || !sourceText) {
      requestAnimationFrame(() => titleInputRef.current?.focus());
      return;
    }
    autoRanRef.current = true;
    void extract({ silent: true });
  }, [autoExtract, sourceText]);

  async function submit(event) {
    event?.preventDefault();
    if (active.current || receipt) return;
    active.current = true;
    setError("");
    setNotice("");
    setBusy("正在保存…");
    try {
      const source = keepSource ? { app: "WithType", excerpt, ...(sourceRef && { ref: sourceRef }) } : undefined;
      submission.current ??= { draft, excerpt, keepSource, request: makeTaskRequest(draft, crypto.randomUUID(), source) };
      if (draftKey) {
        if (!submissions.has(draftKey) && submissions.size >= 32) submissions.delete(submissions.keys().next().value);
        submissions.set(draftKey, submission.current);
      }
      const result = submission.current.receipt ?? await connection.invoke("withpin_create", { draft: submission.current.request });
      submission.current.receipt = result;
      setReceipt(result);
      setRetry(false);
    } catch (failure) {
      const message = describe(failure);
      const uncertain = retry || message.includes(UNCERTAIN_SAVE);
      if (!uncertain) {
        if (draftKey && submissions.get(draftKey) === submission.current) submissions.delete(draftKey);
        submission.current = null;
      }
      setRetry(uncertain);
      setError(message);
    } finally { active.current = false; setBusy(""); }
  }

  async function copyDraft() {
    setError("");
    try {
      const result = await connection.copy([draft.title, draft.due && `截止：${draft.due.replace("T", " ")}`,
        draft.remind && `提醒：${draft.remind.replace("T", " ")}`, keepSource && excerpt].filter(Boolean).join("\n"));
      if (result?.copied) setNotice("草稿已复制。");
      else setError("复制失败，请手动选择文字。");
    } catch (failure) { setError(describe(failure)); }
  }

  const receiptMessage = receiptLabel(receipt, draft.remind);

  return <form className="withpin-draft" aria-label="确认 WithPin 待办" onSubmit={submit} onKeyDown={(event) => {
    if (event.key === "Escape") {
      event.stopPropagation();
      if (!busy && !retry) close();
    } else if (event.key === "Enter" && (event.metaKey || event.ctrlKey) && !event.nativeEvent.isComposing && !busy && !receipt && draft.title.trim()) {
      event.preventDefault();
      void submit();
    }
  }}>
    <div className="withpin-draft-heading"><strong>{heading}</strong>
      {connection.extract && !receipt && <button type="button" className="button secondary withpin-compact-btn" disabled={disabled} onClick={() => void extract()}>重新提取</button>}
    </div>
    <label className="field"><span>标题</span><input ref={titleInputRef} value={draft.title} onChange={(event) => setDraft({ ...draft, title: event.target.value })} maxLength={300} required disabled={disabled} placeholder="待办标题（回车直接保存）" /></label>
    <div className="withpin-times">
      <label className="field"><span>截止时间</span><input type="datetime-local" value={draft.due} onChange={(event) => setDraft({ ...draft, due: event.target.value })} disabled={disabled} /></label>
      <label className="field"><span>提醒时间</span><input type="datetime-local" value={draft.remind} onChange={(event) => setDraft({ ...draft, remind: event.target.value })} disabled={disabled} /></label>
    </div>
    <label className="withpin-source"><input type="checkbox" checked={keepSource} disabled={disabled} onChange={(event) => setKeepSource(event.target.checked)} />{sourceRef ? "随待办保存原文摘录和链接" : "随待办保存原文摘录"}</label>
    {keepSource && <blockquote>{excerpt}</blockquote>}
    {error && <p className="withpin-result error" role="alert">{error}</p>}
    {notice && !error && !receipt && <p className="withpin-result success" role="status">{notice}</p>}
    {receipt && <p className={`withpin-result ${receipt.reminder_status === "failed" ? "warn" : "success"}`} role="status">{receiptMessage}</p>}
    <div className="withpin-actions">
      <button type="button" className="button secondary withpin-compact-btn" onClick={close} disabled={Boolean(busy || retry)}>{receipt ? "完成" : "取消"}</button>
      <button type="button" className="button secondary withpin-compact-btn" onClick={copyDraft} disabled={Boolean(busy)}>复制草稿</button>
      {receipt ? <button type="button" className="button primary withpin-compact-btn" onClick={() => connection.invoke("withpin_open", { taskId: receipt.task_id }).catch((failure) => setError(describe(failure)))}>打开待办</button>
        : <button type="submit" className="button primary withpin-compact-btn" disabled={Boolean(busy) || !draft.title.trim()}>{busy || (retry ? "重试保存" : "确认保存")}</button>}
    </div>
  </form>;
}

/** Auto-extract multiple actionable tasks from long text / meeting notes and batch-save to WithPin. */
export function WithPinCandidates({ text, sourceRef, connection }) {
  const sourceText = String(text || "").trim();
  const [phase, setPhase] = useState("idle"); // idle | loading | ready | empty
  const [items, setItems] = useState([]);
  const [keepSource, setKeepSource] = useState(true);
  const [saving, setSaving] = useState(false);
  const [summary, setSummary] = useState("");
  const lastTextRef = useRef("");

  useEffect(() => {
    if (!connection?.extractMany || sourceText.length < 12) return undefined;
    if (lastTextRef.current === sourceText) return undefined;
    lastTextRef.current = sourceText;
    let disposed = false;
    setPhase("loading");
    setSummary("");
    (async () => {
      try {
        const now = toLocalInput(new Date());
        const raw = await connection.extractMany(sourceText.slice(0, 6000), now);
        if (disposed) return;
        const parsed = readTaskSuggestions(raw, sourceText);
        if (!parsed.length) {
          setItems([]);
          setPhase("empty");
          return;
        }
        setItems(parsed.map((item) => ({
          ...item,
          id: crypto.randomUUID(),
          requestId: crypto.randomUUID(),
          selected: true,
          receipt: null,
          error: "",
          uncertain: false,
        })));
        setPhase("ready");
      } catch {
        if (!disposed) setPhase("empty");
      }
    })();
    return () => { disposed = true; };
  }, [sourceText, connection]);

  if (phase === "idle" || phase === "empty") return null;
  if (phase === "loading") {
    return <div className="withpin-candidates loading" role="status">正在识别文中的待跟进事项…</div>;
  }

  const updateItem = (id, patch) => {
    setItems((current) => current.map((item) => {
      if (item.id !== id) return item;
      const next = { ...item, ...patch };
      // If user edits fields after a non-uncertain failure, allocate a fresh requestId.
      if (!item.uncertain && !item.receipt && ("title" in patch || "due" in patch || "remind" in patch)) {
        next.requestId = crypto.randomUUID();
      }
      return next;
    }));
  };

  const pendingSelected = items.filter((item) => item.selected && !item.receipt && item.title.trim());

  async function saveSelected() {
    if (saving || !pendingSelected.length) return;
    setSaving(true);
    setSummary("");
    let okCount = 0;
    let failCount = 0;
    for (const item of pendingSelected) {
      try {
        const excerptText = item.excerpt || sourceText.slice(0, 300);
        const source = keepSource ? { app: "WithType", excerpt: excerptText, ...(sourceRef && { ref: sourceRef }) } : undefined;
        const request = makeTaskRequest(item, item.requestId, source);
        const receipt = await connection.invoke("withpin_create", { draft: request });
        okCount += 1;
        updateItem(item.id, { receipt, error: "", uncertain: false });
      } catch (failure) {
        failCount += 1;
        const message = describe(failure);
        const uncertain = item.uncertain || message.includes(UNCERTAIN_SAVE);
        updateItem(item.id, { error: message, uncertain });
      }
    }
    setSaving(false);
    if (okCount && !failCount) setSummary(`已将 ${okCount} 条待办存入 WithPin。`);
    else if (okCount && failCount) setSummary(`已存入 ${okCount} 条，${failCount} 条待重试。`);
    else if (failCount) setSummary("保存未完成，请核对下方提示后重试。");
  }

  return <section className="withpin-candidates" aria-label="识别到的待办候选">
    <div className="withpin-candidates-head">
      <strong>发现 {items.length} 条待跟进事项 · WithPin</strong>
      <label className="withpin-source"><input type="checkbox" checked={keepSource} disabled={saving} onChange={(e) => setKeepSource(e.target.checked)} />附带原文摘录与链接</label>
    </div>
    <ul className="withpin-candidate-list">
      {items.map((item) => {
        const locked = saving || Boolean(item.receipt) || item.uncertain;
        return <li key={item.id} className={`withpin-candidate-row ${item.receipt ? "saved" : ""}`}>
          <div className="withpin-candidate-main">
            <input type="checkbox" aria-label={`选择：${item.title}`} checked={item.selected} disabled={locked} onChange={(e) => updateItem(item.id, { selected: e.target.checked })} />
            <input className="withpin-candidate-title" value={item.title} disabled={locked} maxLength={300} aria-label="待办标题" onChange={(e) => updateItem(item.id, { title: e.target.value })} />
          </div>
          <div className="withpin-candidate-meta">
            <label><span>截止</span><input type="datetime-local" value={item.due} disabled={locked} onChange={(e) => updateItem(item.id, { due: e.target.value })} /></label>
            <label><span>提醒</span><input type="datetime-local" value={item.remind} disabled={locked} onChange={(e) => updateItem(item.id, { remind: e.target.value })} /></label>
          </div>
          {item.excerpt && keepSource && <p className="withpin-candidate-excerpt">“{item.excerpt}”</p>}
          {item.error && <p className="withpin-result error" role="alert">{item.error}</p>}
          {item.receipt && <div className="withpin-candidate-receipt">
            <span className={item.receipt.reminder_status === "failed" ? "warn" : "success"}>{receiptLabel(item.receipt, item.remind)}</span>
            <button type="button" className="button quiet withpin-link-btn" onClick={() => connection.invoke("withpin_open", { taskId: item.receipt.task_id }).catch((err) => updateItem(item.id, { error: describe(err) }))}>打开待办 ↗</button>
          </div>}
        </li>;
      })}
    </ul>
    {summary && <p className="withpin-result success" role="status">{summary}</p>}
    <div className="withpin-actions">
      <button type="button" className="button primary withpin-compact-btn" disabled={saving || !pendingSelected.length} onClick={() => void saveSelected()}>
        {saving ? "正在存入…" : pendingSelected.length ? `存入 WithPin (${pendingSelected.length})` : "已全部存入"}
      </button>
    </div>
  </section>;
}
