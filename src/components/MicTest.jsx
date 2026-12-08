import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

const TEST_SECONDS = 5;
const EMPTY = { phase: "idle", level: 0 };
const errorView = (error) => ({ ...EMPTY, message: typeof error === "string" ? error : error?.message || "麦克风测试未能完成，请重试。" });

export function MicTest({ deviceId, apple, disabled }) {
  const [view, setView] = useState(EMPTY);
  const active = useRef(null);

  function clear(session) {
    clearInterval(session.timer);
    for (const off of session.listeners.splice(0)) off();
    if (active.current === session) active.current = null;
  }

  function discard(session) {
    clear(session);
    return invoke("cancel_mic_test", { testId: session.id }).catch(() => {});
  }

  useEffect(() => () => {
    if (active.current) void discard(active.current);
  }, []);

  async function stop(session) {
    if (!session || active.current !== session || session.finishing) return;
    session.finishing = true;
    clearInterval(session.timer);
    setView((current) => ({ ...current, phase: "finishing" }));
    try {
      const result = await invoke("stop_mic_test", { testId: session.id });
      if (active.current === session) setView({ ...EMPTY, ...result });
    } catch (error) {
      if (active.current === session) setView(errorView(error));
    } finally {
      if (active.current === session) clear(session);
    }
  }

  async function start() {
    if (active.current || disabled) return;
    const session = { id: crypto.randomUUID(), listeners: [] };
    active.current = session;
    setView({ ...EMPTY, phase: "starting" });
    try {
      const onLevel = ({ payload }) => {
        if (payload?.testId === session.id && active.current === session && !session.finishing) {
          setView((current) => ({ ...current, level: payload.levelRatio, clipping: payload.clipping }));
        }
      };
      const onCancel = ({ payload }) => {
        if (payload === session.id && active.current === session) {
          clear(session);
          setView({ ...EMPTY, message: "已停止麦克风测试。" });
        }
      };
      for (const [event, handler] of [["mic-test-cancelled", onCancel], ["mic-test-level", onLevel]]) {
        const off = await listen(event, handler);
        if (active.current !== session) {
          off();
          return;
        }
        session.listeners.push(off);
      }
      const error = await invoke("start_mic_test", { testId: session.id, deviceId, apple });
      if (active.current !== session) {
        // The settings page may have closed while the driver was opening.
        await discard(session);
        return;
      }
      if (error) {
        clear(session);
        setView({ ...EMPTY, ...error });
        return;
      }
      const until = performance.now() + TEST_SECONDS * 1000;
      setView((current) => ({ ...current, phase: "running", remaining: TEST_SECONDS }));
      session.timer = setInterval(() => {
        const remaining = Math.ceil((until - performance.now()) / 1000);
        if (remaining <= 0) void stop(session);
        else setView((current) => current.remaining === remaining ? current : { ...current, remaining });
      }, 100);
    } catch (error) {
      if (active.current === session) {
        void discard(session);
        setView(errorView(error));
      }
    }
  }

  const running = view.phase === "running";
  const label = { starting: "正在开启麦克风…", finishing: "正在分析收音…", running: "停止测试" }[view.phase] || "测试麦克风";
  return (
    <div className="mic-test">
      <div className="mic-test-controls">
        <button type="button" className="button secondary" disabled={disabled || (view.phase !== "idle" && !running)} onClick={() => running ? void stop(active.current) : void start()}>
          {label}
        </button>
        {running && <span className="mic-test-countdown">{view.remaining} 秒</span>}
      </div>
      <small>请用平时的音量说一句话，测试音频仅在本机内存中分析。</small>
      {running && (
        <div className="mic-test-meter" role="meter" aria-label="麦克风实时电平" aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(view.level * 100)}>
          <span className="mic-test-range" title="有效收音区间" />
          <span className="mic-test-fill" data-clipping={Boolean(view.clipping)} style={{ width: `${view.level * 100}%` }} />
        </div>
      )}
      {running && <small>绿色标记为有效收音参考区间</small>}
      <div role="status">
        {view.message && <p className={`mic-test-result${view.passed ? " mic-test-passed" : ""}`}>{view.message}</p>}
      </div>
    </div>
  );
}
