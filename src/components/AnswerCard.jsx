import { useEffect, useRef, useState } from "react";
import { CaretRight, Check, ClipboardText, PaperPlaneTilt, X } from "@phosphor-icons/react";
import { AppIcon } from "./AppIcon.jsx";
import { MarkdownBody } from "./MarkdownBody.jsx";
import { WithPinCandidates, WithPinDraft } from "./WithPin.jsx";
import { MANUAL_INSERT_DELAY_SECONDS } from "../dictation/delivery.js";
import { normalizeReference, referenceNotice } from "../text/askContext.js";

/** A shared reading surface for answers, voice-to-todo confirmation, and reviewed Skill output. */
export function AnswerCard({ card, onClose, onFollowup, onCopy, onInsert, withPin }) {
  const [withPinDraft, setWithPinDraft] = useState("");
  const [turns, setTurns] = useState([]);
  const [draft, setDraft] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [copied, setCopied] = useState(false);
  const conversationRef = useRef("");
  const generationRef = useRef(0);
  const contentRef = useRef(null);
  const followScrollRef = useRef(true);
  const copyTimerRef = useRef(null);
  const followupRef = useRef(null);
  const isDelivery = card?.kind === "delivery";
  const isSkill = card?.kind === "skill";
  const isTodo = card?.kind === "todo";
  const reference = normalizeReference(card?.reference);
  const referenceWarning = !isDelivery && !isSkill && !isTodo ? referenceNotice(reference) : "";
  const streaming = busy || Boolean(card?.streaming);
  const progressLabel = isSkill ? "正在整理" : "正在回答";
  const latestAnswer = [...turns].reverse().find((turn) => turn.answer)?.answer || "";
  const close = () => { generationRef.current += 1; onClose(); };

  useEffect(() => {
    if (!card) return;
    const id = card.requestId || card.question;
    if (conversationRef.current !== id) {
      conversationRef.current = id; generationRef.current += 1;
      followScrollRef.current = Boolean(card.streaming);
      if (contentRef.current) contentRef.current.scrollTop = 0;
      setTurns([{ question: card.question, answer: card.answer }]);
      setDraft(""); setBusy(false); setError(""); setCopied(false); setWithPinDraft("");
    } else {
      setTurns((current) => current.length ? [{ ...current[0], answer: card.answer }, ...current.slice(1)] : [{ question: card.question, answer: card.answer }]);
    }
  }, [card?.requestId, card?.question, card?.answer]);

  useEffect(() => { setError(card?.error || ""); }, [card?.error]);

  useEffect(() => {
    if (followScrollRef.current && contentRef.current) contentRef.current.scrollTop = contentRef.current.scrollHeight;
  }, [turns]);
  useEffect(() => {
    const handleKey = (e) => {
      if (e.key === "Escape" && !withPinDraft) {
        e.preventDefault();
        close();
        return;
      }
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "c" && !e.shiftKey && !e.altKey) {
        const activeTag = document.activeElement?.tagName;
        const selected = window.getSelection()?.toString();
        if (!selected && activeTag !== "INPUT" && activeTag !== "TEXTAREA" && latestAnswer && !isTodo && !withPinDraft) {
          e.preventDefault();
          copy();
        }
      }
    };
    window.addEventListener("keydown", handleKey);
    return () => window.removeEventListener("keydown", handleKey);
  }, [onClose, withPinDraft, latestAnswer, isTodo]);
  useEffect(() => {
    const el = followupRef.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(96, Math.max(32, el.scrollHeight))}px`;
  }, [draft]);
  useEffect(() => () => { generationRef.current += 1; clearTimeout(copyTimerRef.current); }, []);

  if (!card) return null;
  const submit = async (event) => {
    event.preventDefault();
    const question = draft.trim();
    if (!question || streaming || isSkill) return;
    const previous = turns.filter((turn) => turn.answer);
    const generation = ++generationRef.current;
    followScrollRef.current = true;
    setDraft(""); setError(""); setBusy(true); setCopied(false);
    setTurns((current) => [...current, { question, answer: "" }]);
    try {
      const answer = await onFollowup({ turns: previous, question, reference, onDelta: (text) => {
        if (generation !== generationRef.current) return;
        setTurns((current) => current.map((turn, i) => i === current.length - 1 ? { ...turn, answer: text } : turn));
      } });
      if (generation === generationRef.current) setTurns((current) => current.map((turn, i) => i === current.length - 1 ? { ...turn, answer } : turn));
    } catch (failure) {
      if (generation === generationRef.current) setError(String(failure?.message || failure));
    } finally { if (generation === generationRef.current) setBusy(false); }
  };
  const copy = async () => {
    try {
      if (onCopy) {
        const result = await onCopy(latestAnswer);
        if (!result?.copied) throw new Error(result?.message || "复制失败");
      } else await navigator.clipboard.writeText(latestAnswer);
      setCopied(true); clearTimeout(copyTimerRef.current);
      copyTimerRef.current = setTimeout(() => setCopied(false), 1800);
    } catch { setError("复制失败，请选中文字手动复制。"); }
  };

  return <main className="answer-shell">
    <section className="answer-card" aria-label={isTodo ? "口述待办" : isDelivery ? "语音结果" : isSkill ? "按模板整理的结果" : "提问回答"}>
      <header data-tauri-drag-region>
        <div className="answer-heading" data-tauri-drag-region><AppIcon size={34} className="answer-app-icon" /><div data-tauri-drag-region><strong data-tauri-drag-region>{card.title || (isTodo ? "口述待办" : isDelivery ? "语音结果" : isSkill ? "整理结果" : "随心问")}</strong><small data-tauri-drag-region>{streaming ? progressLabel : isTodo ? "核对后按回车存入 WithPin" : isDelivery ? card.message : isSkill ? "整理完成 · 可复制或存为待办" : "可以继续追问"}</small></div></div>
        <button className="icon-button" onClick={close} aria-label="关闭回答" title="关闭 · Esc"><X size={18} /></button>
      </header>
      {isTodo ? (withPin ? <div className="answer-content"><WithPinDraft text={latestAnswer} sourceRef={card.sourceRef} draftKey={card.requestId ? `todo:${card.requestId}` : undefined} connection={withPin} autoExtract defaultKeepSource={Boolean(card.sourceRef)} heading="口述待办 · WithPin" onClose={close} /></div>
        : <>
          <div className="answer-content">
            <p className="withpin-result warn" role="status">尚未连接 WithPin。可在「服务设置 → 跨 App 联动」中连接后一键存入，也可以先复制下方口述内容。</p>
            <article className="answer-turn"><div className="answer-response"><span className="answer-response-label">口述内容</span><p className="answer-text">{latestAnswer}</p></div></article>
          </div>
          <footer><span>结果已保留在历史中</span><div className="answer-footer-actions"><button className="answer-primary" onClick={copy} disabled={!latestAnswer}>{copied ? <Check size={16} /> : <ClipboardText size={16} />}{copied ? "已复制" : "复制内容"}</button></div></footer>
        </>)
      : withPinDraft && withPin ? <div className="answer-content"><WithPinDraft text={withPinDraft} sourceRef={card.sourceRef} draftKey={card.requestId ? `answer:${card.requestId}` : undefined} connection={withPin} autoExtract defaultKeepSource={Boolean(card.sourceRef)} onClose={() => setWithPinDraft("")} /></div> : <>
      <div className="answer-content" ref={contentRef} onScroll={() => { const el = contentRef.current; followScrollRef.current = el.scrollHeight - el.scrollTop - el.clientHeight < 64; }} aria-live={streaming ? "polite" : "off"} aria-busy={streaming}>
        {!isDelivery && !isSkill && !isTodo && reference.status === "selected" && <details className="answer-reference" key={card.requestId || card.question}>
          <summary><CaretRight size={14} aria-hidden="true" /><span>引用</span><span className="answer-reference-excerpt">{reference.text.replace(/\s+/g, " ").trim()}</span></summary>
          <pre>{reference.text}</pre>
        </details>}
        {referenceWarning && <p className="answer-reference-warning" role="status">{referenceWarning}</p>}
        {turns.map((turn, index) => {
          const isStreamingTurn = streaming && index === turns.length - 1;
          return <article className="answer-turn" key={index}>
            {turn.question && <div className="answer-question"><span>{isSkill ? "口述内容" : index ? "继续追问" : "你的问题"}</span><p>{turn.question}</p></div>}
            <div className="answer-response">
              <span className="answer-response-label">{isDelivery ? "语音结果" : isSkill ? "整理结果" : "回答"}</span>
              {turn.answer ? <MarkdownBody text={turn.answer} streaming={isStreamingTurn} className="answer-text" /> : isStreamingTurn ? <p className="answer-text answer-pending">{progressLabel}<span className="stream-caret" aria-hidden="true" /></p> : null}
            </div>
          </article>;
        })}
        {error && <p className="answer-error" role="alert">{error}</p>}
        {!streaming && withPin && (isSkill || isDelivery) && latestAnswer && <WithPinCandidates text={latestAnswer} sourceRef={card.sourceRef} connection={withPin} />}
      </div>
      {!isSkill && !isDelivery && <form className="answer-followup" onSubmit={submit}><textarea ref={followupRef} rows={1} aria-label="继续追问" value={draft} onChange={(e) => setDraft(e.target.value)} onKeyDown={(e) => { if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing && e.keyCode !== 229) { e.preventDefault(); e.currentTarget.form.requestSubmit(); } }} placeholder="继续提问，按 Enter 发送" maxLength={2000} disabled={streaming} /><button type="submit" aria-label="发送追问" disabled={!draft.trim() || streaming}><PaperPlaneTilt size={18} weight="fill" /></button></form>}
      <footer><span>{isDelivery ? card.message : isSkill ? "结果已保留在历史中" : "回答仅显示在卡片中"}</span><div className="answer-footer-actions">{withPin && (isSkill || isDelivery) && <button disabled={streaming || !latestAnswer} onMouseDown={(event) => event.preventDefault()} onClick={() => {
        const selection = window.getSelection();
        const selected = contentRef.current?.contains(selection?.anchorNode) && contentRef.current?.contains(selection?.focusNode) ? selection.toString().trim() : "";
        setWithPinDraft(selected || latestAnswer);
      }}>存为待办</button>}<button className={!onInsert ? "answer-primary" : undefined} onClick={copy} disabled={!latestAnswer}>{copied ? <Check size={16} /> : <ClipboardText size={16} />}{copied ? "已复制" : (isSkill || isDelivery) ? "复制结果" : "复制回答"}</button>{onInsert && <button className="answer-primary" onClick={() => onInsert(latestAnswer)} disabled={streaming || !latestAnswer}>{MANUAL_INSERT_DELAY_SECONDS}秒后输入</button>}</div></footer>
      </>}
    </section>
  </main>;
}
