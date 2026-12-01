import { useEffect, useRef, useState } from "react";
import { checkMacPermissions, guideMacPermissions } from "../dictation/macPermissions.js";

const names = { microphone: "麦克风", speech: "Apple 语音识别", accessibility: "辅助功能" };
const labels = { authorized: "已授权", notDetermined: "尚未请求", denied: "需要授权", restricted: "系统限制", notNeeded: "当前无需" };

export function MacPermissions({ invoke, locale, apple }) {
  const [state, setState] = useState(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const busyRef = useRef(false);
  useEffect(() => {
    let live = true;
    const refresh = () => {
      if (busyRef.current) return;
      checkMacPermissions({ invoke, locale, apple }).then((value) => { if (live && !busyRef.current) { setState(value); setError(""); } }).catch((failure) => { if (live && !busyRef.current) setError(String(failure?.message || failure)); });
    };
    refresh();
    window.addEventListener("focus", refresh);
    return () => { live = false; window.removeEventListener("focus", refresh); };
  }, [invoke, locale, apple]);
  const guide = async () => {
    if (busyRef.current) return;
    busyRef.current = true; setBusy(true); setError("");
    try { await guideMacPermissions({ invoke, locale, apple, onUpdate: setState }); }
    catch (failure) { setError(String(failure?.message || failure)); }
    finally { busyRef.current = false; setBusy(false); }
  };
  return <section className="panel form-panel mac-permissions" aria-labelledby="mac-permissions-title">
    <div className="mac-permissions-heading"><div><h3 id="mac-permissions-title">系统权限</h3><p>依次检查录音、识别和自动输入所需权限。系统弹窗需要你确认；检查不会录音。</p></div><button type="button" className="button secondary" disabled={busy} onClick={guide}>{busy ? "正在检查…" : "一键检查并授权"}</button></div>
    <ul>{Object.entries(names).map(([key, name]) => <li key={key}><span>{name}</span><span>{state ? labels[state[key]] || "状态未知" : "正在检查…"}</span>{state && state[key] === "denied" && <button type="button" className="button quiet" disabled={busy} onClick={() => invoke("open_macos_privacy_settings", { permission: key }).catch((failure) => setError(String(failure?.message || failure)))}>打开设置</button>}</li>)}</ul>
    <p role="status" aria-live="polite">{error || (state?.accessibility === "denied" ? "辅助功能需在系统设置中由你开启，返回应用后会自动刷新。" : "已授权的项目会跳过；系统限制的项目请检查设备管理设置。")}</p>
  </section>;
}
