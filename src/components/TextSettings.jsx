// 模型配置中的文字处理分区：地址、模型、超时、认证方式、API Key 与连接测试。
//
// 两条约束：
// 1. 密钥只走 save_text_api_key，进系统凭据库。它既不在配置文件里，
//    也不进 localStorage，界面上只在输入框里短暂存在，保存后立刻清空。
// 2. 连接测试发一段真实短文本，而不是 GET /models：私有网关常把 /models 关掉，
//    那样「能连上」会被误报成「连不上」。

import { useEffect, useRef, useState } from "react";
import {
  ArrowClockwise,
  BookOpenText,
  Key,
  LockKey,
  PaperPlaneTilt,
  ShieldCheck,
  Waveform,
} from "@phosphor-icons/react";
import { DEFAULT_SETTINGS } from "../text/settingsMigration.js";

const TIMEOUT_PRESETS = [
  { value: 15000, label: "15 秒" },
  { value: 30000, label: "30 秒" },
  { value: 60000, label: "60 秒" },
  { value: 120000, label: "120 秒" },
];

const AUTH_MODES = [
  { value: "bearer", label: "API 密钥（Bearer）" },
  { value: "none", label: "无需密钥" },
];

function Field({ label, hint, children }) {
  return (
    <label className="field">
      <span>{label}</span>
      {children}
      {hint && <small>{hint}</small>}
    </label>
  );
}

export function TextSettings({ settings, setSettings, invoke, onNotice, previewMode = false }) {
  const [key, setKey] = useState("");
  const [testing, setTesting] = useState(false);
  const [savingKey, setSavingKey] = useState(false);
  const [result, setResult] = useState(null);

  const signature = JSON.stringify([settings.textEndpoint, settings.textModel, settings.textTimeoutMs, settings.textAuthMode]);
  const signatureRef = useRef(signature);
  signatureRef.current = signature;
  useEffect(() => { setResult(null); }, [signature]);
  const patch = (changes) => setSettings((current) => ({ ...current, ...changes }));

  const saveKey = async () => {
    if (!key.trim()) {
      onNotice({ text: "请先填写文字 API 密钥", ok: false });
      return;
    }
    setSavingKey(true);
    try {
      await invoke("save_text_api_key", { key });
      setKey("");
      setResult(null);
      onNotice({ text: "文字密钥已安全保存到本机", ok: true });
    } catch (error) {
      onNotice({ text: String(error && error.message ? error.message : error), ok: false });
    } finally {
      setSavingKey(false);
    }
  };

  const testConnection = async () => {
    if (previewMode) {
      setResult({ ok: null, message: "浏览器预览没有发起连接请求。请在桌面应用中测试文字服务。" });
      return;
    }
    const testedSignature = signature;
    setTesting(true);
    setResult(null);
    try {
      const reply = await invoke(
        "test_text_connection",
        {
          endpoint: settings.textEndpoint,
          model: settings.textModel,
          timeoutMs: settings.textTimeoutMs,
          authMode: settings.textAuthMode,
        },
        () => "ok（浏览器预览：未真正发起请求）",
      );
      if (signatureRef.current === testedSignature) setResult({ ok: true, message: String(reply || "") });
    } catch (error) {
      if (signatureRef.current === testedSignature) setResult({ ok: false, message: String(error && error.message ? error.message : error) });
    } finally {
      setTesting(false);
    }
  };

  return (
    <section className="model-section" id="text-model" aria-labelledby="text-model-heading">
      <header className="model-section-heading">
        <div>
          <h2 id="text-model-heading">文字处理</h2>
        </div>
        <div className={`connection-badge ${result?.ok ? "success" : ""}`}>
          {result?.ok ? "测试通过" : result?.ok === false ? "测试未通过" : "尚未测试"}
        </div>
      </header>

      <div className="panel form-panel">
        <div className="panel-title">
          <div className="icon-tile"><BookOpenText size={22} weight="bold" /></div>
          <div>
            <h3>OpenAI 兼容文字接口</h3>
          </div>
        </div>
        <div className="form-grid">
          <Field label="服务地址" hint="通常填写到 /v1；留空时不启用文字服务。">
            <input
              value={settings.textEndpoint}
              placeholder={DEFAULT_SETTINGS.textEndpoint || "http://10.0.0.9:8000/v1"}
              onChange={(event) => patch({ textEndpoint: event.target.value })}
            />
          </Field>
          <Field label="模型名称" hint="填写服务提供的模型名称；留空时不启用文字服务。">
            <input
              value={settings.textModel}
              onChange={(event) => patch({ textModel: event.target.value })}
            />
          </Field>
          <Field label="认证方式">
            <select
              value={settings.textAuthMode}
              onChange={(event) => patch({ textAuthMode: event.target.value })}
            >
              {AUTH_MODES.map((mode) => (
                <option key={mode.value} value={mode.value}>{mode.label}</option>
              ))}
            </select>
          </Field>
          <Field label="API 密钥" hint="已有密钥时留空即可；替换密钥后点击保存。">
            <div className="input-with-icon">
              <Key size={18} />
              <input
                type="password"
                value={key}
                placeholder="已有密钥可留空"
                onChange={(event) => setKey(event.target.value)}
                disabled={settings.textAuthMode === "none"}
              />
            </div>
          </Field>
        </div>
        <details className="advanced-fold">
          <summary>高级选项：快速模型、备用模型、等待预算与流式整理</summary>
          <div className="form-grid">
            <Field label="快速模型（可选）" hint="语音整理和翻译优先使用；随心问与模板使用主模型。留空时使用主模型。">
              <input value={settings.textFastModel || ""} onChange={(event) => patch({ textFastModel: event.target.value })} />
            </Field>
            <Field label="备用模型（可选）" hint="用逗号分隔。失败时按顺序尝试，共享本次整理的总等待预算。">
              <input value={settings.textFallbackModels || ""} onChange={(event) => patch({ textFallbackModels: event.target.value })} />
            </Field>
            <Field label="本次整理总等待预算" hint="包括分段处理与备用模型；耗尽后普通口述保留原文。">
              <select
                value={settings.textTimeoutMs}
                onChange={(event) => patch({ textTimeoutMs: Number(event.target.value) })}
              >
                {TIMEOUT_PRESETS.map((preset) => (
                  <option key={preset.value} value={preset.value}>{preset.label}</option>
                ))}
              </select>
            </Field>
            <Field label="流式预览" hint="显示实时生成进展；服务不支持时回退完整响应。">
              <select value={settings.textStreaming === false ? "off" : "on"} onChange={(event) => patch({ textStreaming: event.target.value === "on" })}>
                <option value="on">开启</option><option value="off">关闭</option>
              </select>
            </Field>
            <Field label="根据当前应用微调风格" hint="在本地识别应用类别，仅向文字模型提供通用风格提示。">
              <select value={settings.textContextAware === false ? "off" : "on"} onChange={(event) => patch({ textContextAware: event.target.value === "on" })}>
                <option value="on">开启</option><option value="off">关闭</option>
              </select>
            </Field>
            <Field label="录音期间提前整理" hint="仅语音输入的自动整理模式生效，会增加文字请求。">
              <select value={settings.textIncremental ? "on" : "off"} onChange={(event) => patch({ textIncremental: event.target.value === "on" })}>
                <option value="off">关闭</option><option value="on">开启</option>
              </select>
            </Field>
          </div>
        </details>
        <div className="form-actions">
          <button
            className="button secondary"
            onClick={testConnection}
            disabled={testing || savingKey || !settings.textEndpoint.trim() || !settings.textModel.trim()}
          >
            {testing ? <ArrowClockwise className="spin" size={18} /> : <PaperPlaneTilt size={18} />}
            {testing ? "正在测试…" : "测试文字服务"}
          </button>
          <button
            className="button primary"
            onClick={saveKey}
            disabled={savingKey || testing || settings.textAuthMode === "none" || !key.trim() || previewMode}
          >
            <LockKey size={18} weight="fill" />
            {savingKey ? "正在保存…" : "保存文字密钥"}
          </button>
        </div>
        {result && (
          <p className={`test-result ${result.ok === true ? "success" : result.ok === false ? "error" : ""}`}>
            {result.ok === true ? `返回：${result.message}` : result.message}
          </p>
        )}
      </div>

      <div className="note-card">
        <ShieldCheck size={22} weight="fill" />
        <div>
          <strong>密钥保存</strong>
          <p>
            语音与文字密钥分别存入系统凭据库（macOS 使用钥匙串），不写入配置文件。选择“无需密钥”后不会读取已存密钥；
            服务地址或模型名称留空时，不启用文字服务。
          </p>
        </div>
      </div>

      <div className="note-card">
        <Waveform size={22} />
        <div>
          <strong>文字去向</strong>
          <p>
            整理、提问与翻译会把文字发送到你填写的服务。连接测试也会发送一段测试文字，
            收到有效回复后显示“测试通过”。错误提示不显示密钥。
          </p>
        </div>
      </div>
    </section>
  );
}
