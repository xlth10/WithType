import { useId, useMemo, useRef, useState } from "react";
import { DownloadSimple, MagnifyingGlass, PencilSimple, Plus, Trash, UploadSimple, X } from "@phosphor-icons/react";
import { correctionKey, getAsrVocabularySummary, MAX_RULES, MAX_AUTO_HOTWORDS } from "../vocabulary/rules.js";
import { exportVocabularyCsv, MAX_CSV_BYTES, previewVocabularyCsv, validateVocabularyWord } from "../vocabulary/management.js";
import "./VocabularySettings.css";

const PAGE_SIZE = 25;
const IMPORT_BYTES = MAX_CSV_BYTES;
const sourceKey = (item) => item.source === "imported" ? "import" : ["auto", "manual", "import"].includes(item.source) ? item.source : "legacy";
const sourceLabel = (item) => ({ auto: "自动学习", manual: "手动", import: "导入", legacy: "旧版" })[sourceKey(item)];
const rowStatus = { add: "可新增", duplicate: "已存在", invalid: "无效", overflow: "超出容量" };
const learningReason = (reason) => ({ ready: "", accessibility_permission_required: "需要在系统设置中授予辅助功能权限，自动学习才会生效。", unsupported_platform: "当前环境无法自动观察外部输入框。可在历史记录中纠正，或直接添加正确词。", platform_unsupported: "当前环境无法自动观察外部输入框。可在历史记录中纠正，或直接添加正确词。" })[reason] ?? reason;

export function VocabularySettings({ settings, setSettings, vocabulary, onDismiss, onAddWord, onEditWord, onImportWords, onExportWords, ready, capability = {} }) {
  const id = useId();
  const [addOpen, setAddOpen] = useState(false);
  const [newWord, setNewWord] = useState("");
  const [query, setQuery] = useState("");
  const [kind, setKind] = useState("all");
  const [source, setSource] = useState("all");
  const [page, setPage] = useState(1);
  const [editingKey, setEditingKey] = useState(null);
  const [editedWord, setEditedWord] = useState("");
  const [importOpen, setImportOpen] = useState(false);
  const [csvText, setCsvText] = useState("");
  const [fileName, setFileName] = useState("");
  const [previewVisible, setPreviewVisible] = useState(false);
  const [busy, setBusy] = useState("");
  const [error, setError] = useState(null);
  const [notice, setNotice] = useState("");
  const addInput = useRef(null);
  const fileInput = useRef(null);
  const editButtons = useRef(new Map());
  const entries = vocabulary.entries || [];
  const candidates = vocabulary.candidates || [];
  const hotwordCount = entries.filter((item) => item.kind === "hotword").length;
  const automaticLearningAvailable = Boolean(capability.automaticLearningAvailable);
  const hints = useMemo(() => getAsrVocabularySummary(settings.vocabulary, entries), [settings.vocabulary, entries]);
  const filtered = useMemo(() => {
    const search = query.trim().toLocaleLowerCase();
    return entries.filter((item) => (kind === "all" || (kind === "hotword" ? item.kind === "hotword" : item.kind !== "hotword"))
      && (source === "all" || sourceKey(item) === source)
      && (!search || `${item.target}\n${item.variant || ""}`.toLocaleLowerCase().includes(search)));
  }, [entries, query, kind, source]);
  const pageCount = Math.max(1, Math.ceil(filtered.length / PAGE_SIZE));
  const currentPage = Math.min(page, pageCount);
  const visibleRows = filtered.slice((currentPage - 1) * PAGE_SIZE, currentPage * PAGE_SIZE);
  const preview = useMemo(() => previewVisible ? previewVocabularyCsv(csvText, vocabulary, settings.vocabulary) : null, [previewVisible, csvText, vocabulary, settings.vocabulary]);
  const disabled = !ready || Boolean(busy);
  const closeEdit = (key) => {
    setEditingKey(null); setError(null);
    requestAnimationFrame(() => (editButtons.current.get(key) || addInput.current)?.focus());
  };

  const perform = async (action, task, success) => {
    if (disabled) return false;
    setBusy(action); setError(null); setNotice("");
    try {
      const result = await task();
      if (result?.ok === false) throw new Error(result.error || "保存失败，请重试。");
      if (success) setNotice(success);
      return true;
    } catch (failure) {
      setError({ action, text: String(failure?.message || failure || "操作失败，请重试。") });
      return false;
    } finally { setBusy(""); }
  };
  const submitWord = async (event) => {
    event.preventDefault();
    const checked = validateVocabularyWord(newWord);
    if (!checked.valid) { setError({ action: "add", text: checked.reason }); return; }
    if (!onAddWord) return;
    if (await perform("add", () => onAddWord(checked.word), `已添加「${checked.word}」。`)) {
      setNewWord(""); setAddOpen(false);
    }
  };
  const saveEdit = async (event, item) => {
    event.preventDefault();
    const checked = validateVocabularyWord(editedWord);
    if (!checked.valid) { setError({ action: "edit", text: checked.reason }); return; }
    if (await perform("edit", () => onEditWord(item, checked.word), "正确词已更新。")) closeEdit(correctionKey({ ...item, target: checked.word }));
  };
  const readFile = async (event) => {
    const file = event.target.files?.[0];
    event.target.value = "";
    if (!file) return;
    setPreviewVisible(false); setError(null); setNotice("");
    if (file.size > IMPORT_BYTES) { setError({ action: "import", text: "文件超过 1 MB，请拆分为较小的 CSV 文件后重试。" }); return; }
    setBusy("read");
    try { setCsvText(await file.text()); setFileName(file.name); }
    catch { setError({ action: "import", text: "无法读取这个文件，请重新选择或粘贴 CSV 内容。" }); }
    finally { setBusy(""); }
  };
  const showError = (action) => error?.action === action && <p className="vocab-error" role="alert">{error.text}</p>;

  const sourceTabs = [
    ["all", "全部"],
    ["auto", "自动学词"],
    ["manual", "手动添加"],
    ...(entries.some((item) => sourceKey(item) === "import") ? [["import", "导入"]] : []),
  ];

  return <section className="page-content vocabulary-settings">
    <header className="page-heading">
      <div><h1>词典</h1><p>粘贴后 4 秒内手动改字即自动记住，同时作用于语音识别热词与文字整理。</p></div>
      <div className="vocab-file-actions">
        <button type="button" className="button secondary" disabled={disabled} aria-expanded={importOpen} aria-controls={`${id}-import`} onClick={() => { setImportOpen(!importOpen); setError(null); }}><UploadSimple size={16} aria-hidden="true" />导入</button>
        <button type="button" className="button secondary" disabled={disabled || (!entries.length && !settings.vocabulary.trim()) || !onExportWords} onClick={() => perform("export", () => onExportWords(exportVocabularyCsv(vocabulary, { manualVocabulary: settings.vocabulary })))}><DownloadSimple size={16} aria-hidden="true" />{busy === "export" ? "导出中…" : "导出"}</button>
        <button type="button" className="button primary" disabled={disabled} aria-expanded={addOpen} onClick={() => { setAddOpen((open) => !open); setError(null); requestAnimationFrame(() => addInput.current?.focus()); }}><Plus size={16} aria-hidden="true" />添加新词</button>
      </div>
    </header>
    {!ready && <p role="status" className="vocab-error">词库尚未就绪，请查看应用提示后重试。</p>}
    {addOpen && <section className="panel vocab-add-inline" aria-labelledby={`${id}-add-title`}>
      <h2 id={`${id}-add-title`} className="vocab-sr-only">添加正确词</h2>
      <form onSubmit={submitWord} className="vocab-add-form">
        <label className="field"><span className="vocab-sr-only">正确词</span><input ref={addInput} value={newWord} onChange={(event) => { setNewWord(event.target.value); if (error?.action === "add") setError(null); }} onKeyDown={(event) => { if (event.key === "Escape") setAddOpen(false); if (event.key === "Enter" && event.nativeEvent.isComposing) event.preventDefault(); }} placeholder="填写正确写法，例如 WithType、Claude、项目名称（最多 40 字）" maxLength={80} disabled={disabled} aria-invalid={error?.action === "add" || undefined} autoComplete="off" /></label>
        <button type="submit" className="button primary" disabled={disabled || !newWord.trim() || !onAddWord}>{busy === "add" ? "保存中…" : "保存"}</button>
        <button type="button" className="button quiet" onClick={() => setAddOpen(false)}>取消</button>
      </form>{showError("add")}
    </section>}
    {importOpen && <section id={`${id}-import`} className="panel vocab-import" aria-labelledby={`${id}-import-title`}>
      <div className="vocab-section-heading"><h3 id={`${id}-import-title`}>导入 CSV 词条</h3><button type="button" className="icon-button" aria-label="关闭 CSV 导入" disabled={Boolean(busy)} onClick={() => setImportOpen(false)}><X size={17} /></button></div>
      <p className="vocab-description">一列填写正确词；两列按「误写、正确写法」导入明确替换。也支持本应用导出的 CSV 文件。重复和无效词条会跳过。</p>
      <div className="vocab-import-file"><input className="vocab-sr-only" ref={fileInput} type="file" accept=".csv,text/csv" onChange={readFile} tabIndex={-1} /><button type="button" className="button secondary" disabled={disabled} onClick={() => fileInput.current?.click()}>{busy === "read" ? "正在读取…" : "选择 CSV 文件"}</button><span>{fileName || "UTF-8 编码，最大 1 MB、1,000 行"}</span></div>
      <label className="field"><span>或粘贴 CSV 内容</span><textarea value={csvText} rows={4} maxLength={IMPORT_BYTES} disabled={disabled} placeholder={'正确词\nWithType\n徐翔'} onChange={(event) => { setCsvText(event.target.value); setFileName(""); setPreviewVisible(false); if (error?.action === "import") setError(null); }} /></label>
      {!preview && <button type="button" className="button secondary vocab-preview-button" disabled={disabled || !csvText.trim()} onClick={() => { setPreviewVisible(true); setError(null); }}>预览词条</button>}
      {preview && <div className="vocab-import-preview">
        <p role="status" className="vocab-preview-summary">可新增 <strong>{preview.validCount}</strong> · 重复 {preview.duplicateCount} · 无效 {preview.invalidCount} · 超出容量 {preview.overflowCount}</p>
        {preview.errors?.length > 0 && <div role="alert">{preview.errors.map((message, index) => <p key={index} className="vocab-error">{typeof message === "string" ? message : message.reason || message.message}</p>)}</div>}
        {preview.rows?.length > 0 && <div className="vocab-preview-scroll"><table><caption className="vocab-sr-only">CSV 导入预览，显示前 15 条</caption><thead><tr><th scope="col">行</th><th scope="col">词条</th><th scope="col">结果</th></tr></thead><tbody>{preview.rows.slice(0, 15).map((item, index) => <tr key={`${item.line}-${index}`}><td>{item.line}</td><td><span>{item.kind === "hotword" ? item.target : `${item.variant || ""} → ${item.target}`}</span>{item.reason && <small>{item.reason}</small>}</td><td>{rowStatus[item.status] || item.status}</td></tr>)}</tbody></table></div>}
        {preview.rows?.length > 15 && <p className="vocab-description">仅展示前 15 条；统计包含全部 {preview.rows.length} 条。</p>}
        <div className="vocab-import-apply"><p className="vocab-description">确认后仅导入可新增词条，已有内容保留。</p><button type="button" className="button primary" disabled={disabled || !preview.canImport || !onImportWords} onClick={async () => {
          if (await perform("import", () => onImportWords(preview.entriesToAdd), "已完成导入，可在列表中查看。")) { setCsvText(""); setFileName(""); setPreviewVisible(false); setImportOpen(false); }
        }}>{busy === "import" ? "正在导入…" : `确认导入 ${preview.validCount} 条`}</button></div>
      </div>}{showError("import")}
    </section>}
    <div className="vocab-toolbar">
      <div className="segmented-tabs" role="group" aria-label="按来源筛选词条">
        {sourceTabs.map(([value, label]) => (
          <button key={value} type="button" className={source === value ? "active" : ""} aria-pressed={source === value} onClick={() => { setSource(value); setPage(1); }}>{label}</button>
        ))}
      </div>
      <div className="vocab-toolbar-right">
        <select className="vocab-kind-select" aria-label="按类型筛选" value={kind} onChange={(event) => { setKind(event.target.value); setPage(1); }}><option value="all">全部类型</option><option value="hotword">正确词 ({hotwordCount})</option><option value="replacement">明确替换 ({entries.length - hotwordCount})</option></select>
        <label className="compact-search"><MagnifyingGlass size={15} aria-hidden="true" /><input type="search" value={query} placeholder="搜索词条…" aria-label="搜索词条或误写" onChange={(event) => { setQuery(event.target.value); setPage(1); }} /></label>
      </div>
    </div>
    <section className="panel vocab-library" aria-labelledby={`${id}-library-title`}>
      <h2 id={`${id}-library-title`} className="vocab-sr-only">已保存词条</h2>
      {filtered.length ? <ul className="vocab-entry-list">{visibleRows.map((item) => {
        const key = correctionKey(item);
        const isEditing = editingKey === key;
        return <li className="vocab-entry" key={key}>
          {isEditing ? <form className="vocab-edit-form" onSubmit={(event) => saveEdit(event, item)}><label className="field"><span className="vocab-sr-only">修改正确词 {item.target}</span><input value={editedWord} maxLength={80} autoFocus disabled={disabled} onKeyDown={(event) => { if (event.key === "Escape") closeEdit(key); if (event.key === "Enter" && event.nativeEvent.isComposing) event.preventDefault(); }} onChange={(event) => setEditedWord(event.target.value)} aria-invalid={error?.action === "edit" || undefined} /></label><div className="vocab-row-actions"><button type="submit" className="button primary" disabled={disabled || !editedWord.trim()}>{busy === "edit" ? "保存中…" : "保存"}</button><button type="button" className="button secondary" disabled={disabled} onClick={() => closeEdit(key)}>取消</button></div>{showError("edit")}</form>
            : <><div className="vocab-entry-copy"><div>{item.kind === "hotword" ? <strong>{item.target}</strong> : <><strong>{item.target}</strong><span className="vocab-variant"> ← {item.variant}</span></>}{item.kind === "hotword" && item.source === "auto" && item.variant ? <span className="vocab-variant"> ← {item.variant}</span> : null}</div></div><div className="vocab-entry-tail"><span className="vocab-source-tag">{sourceLabel(item)}</span><div className="vocab-row-actions">{item.kind === "hotword" && <button type="button" className="icon-button" ref={(node) => { if (node) editButtons.current.set(key, node); else editButtons.current.delete(key); }} disabled={disabled || !onEditWord} title="修改正确词" aria-label={`修改正确词 ${item.target}`} onClick={() => { setEditingKey(key); setEditedWord(item.target); setError(null); }}><PencilSimple size={16} /></button>}<button type="button" className="icon-button" disabled={disabled} title={item.kind === "hotword" ? "删除，且不再自动学习此词" : "删除这条替换"} aria-label={`删除${item.kind === "hotword" ? "正确词" : "替换"} ${item.target}`} onClick={() => perform("delete", () => onDismiss(item), `已删除「${item.target}」。`)}><Trash size={16} /></button></div></div></>}
        </li>;
      })}</ul> : <div className="vocab-empty"><p>{entries.length ? "没有符合筛选条件的词条。" : "还没有词条。点右上角「添加新词」，或粘贴后在 4 秒内手动改字自动记住。"}</p>{entries.length > 0 && <button type="button" className="button secondary" onClick={() => { setQuery(""); setKind("all"); setSource("all"); setPage(1); }}>清除筛选</button>}</div>}
      {pageCount > 1 && <nav className="vocab-pagination" aria-label="词条分页"><span>第 {currentPage} / {pageCount} 页（{filtered.length} / {entries.length} 条）</span><button type="button" className="button secondary" disabled={currentPage === 1} onClick={() => setPage(currentPage - 1)}>上一页</button><button type="button" className="button secondary" disabled={currentPage === pageCount} onClick={() => setPage(currentPage + 1)}>下一页</button></nav>}
      {showError("delete")}
    </section>
    <section className="panel vocab-behavior" aria-labelledby={`${id}-behavior-title`}>
      <div className="vocab-learning-row"><div><h3 id={`${id}-behavior-title`}>自动学习正确词 · {entries.filter((item) => item.kind === "hotword" && item.source === "auto").length} / {MAX_AUTO_HOTWORDS}</h3><p className="vocab-description">{automaticLearningAvailable ? (capability.learningPermissionGranted === false ? learningReason(capability.learningReason) || "需要在系统设置中授予辅助功能权限，自动学习才会生效。" : "在上屏的文字里改正错词，首次记为热词。同一错词在另一次听写中再次被改正后，自动替换。") : learningReason(capability.learningReason) || "当前环境无法自动观察外部输入框，可在历史记录中纠正或手动添加。"}</p></div><button type="button" className={`toggle ${automaticLearningAvailable && settings.autoLearn ? "on" : ""}`} role="switch" aria-label="自动学习正确词" aria-checked={Boolean(automaticLearningAvailable && settings.autoLearn)} disabled={!ready || !automaticLearningAvailable} onClick={() => setSettings({ ...settings, autoLearn: !settings.autoLearn })}><i /></button></div>
      <div className="vocab-hint-summary"><p className="vocab-description">{capability.asrHintsAvailable ? `${capability.asrLabel || "当前识别服务"}已接入 · 当前选入 ${hints.words.length} / ${hints.limit} 个热词` : `已准备 ${hints.eligibleCount} 个去重热词，将在支持热词的识别与文字整理阶段自动生效。`}</p>
        {hints.words.length > 0 && <details className="vocab-hint-details"><summary>查看生效热词（{hints.words.length}）</summary><ul>{hints.words.map((word) => <li key={word.toLocaleLowerCase()}>{word}</li>)}</ul></details>}
      </div>
    </section>
    <details className="vocab-legacy vocab-rules-fold">
      <summary>明确替换规则（正确写法=误写1|误写2）</summary>
      <div className="panel vocab-manual"><p id={`${id}-rules-help`} className="vocab-description">需要固定替换时再填写，每行一条，同时会作为热词提示。</p>
      <label className="field"><span className="vocab-sr-only">明确替换规则</span><textarea aria-describedby={`${id}-rules-help`} value={settings.vocabulary} disabled={!ready} onChange={(event) => setSettings({ ...settings, vocabulary: event.target.value })} rows={4} placeholder="WithType=with type|威思泰普" /></label></div>
    </details>
    {candidates.length > 0 && <details className="vocab-legacy"><summary>旧版待确认词条（{candidates.length}）</summary><p className="vocab-description">这些候选目前不生效。再次有效纠正时只保存正确词提示；候选 30 天后到期。</p><ul className="vocab-entry-list">{candidates.map((item) => <li className="vocab-entry" key={correctionKey(item)}><div className="vocab-entry-copy"><span>{item.variant} → <strong>{item.target}</strong></span></div><button type="button" className="icon-button" aria-label={`忽略候选 ${item.target}`} disabled={disabled} onClick={() => perform("delete", () => onDismiss(item))}><Trash size={18} /></button></li>)}</ul></details>}
    {notice && <p className="vocab-notice" role="status">{notice}</p>}
  </section>;
}
