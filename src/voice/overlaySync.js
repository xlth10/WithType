export const OVERLAY_DISMISS_DELAYS = Object.freeze({ idle: 0, done: 180, error: 1800, learned: 1600 });

export function connectOverlay({ listen, invoke, onState, onLevel }) {
  let disposed = false;
  let receivedState = false;
  let dismissTimer;
  const unlisten = [];
  const applyState = (payload) => {
    clearTimeout(dismissTimer);
    onState(payload);
    const delay = OVERLAY_DISMISS_DELAYS[payload.state];
    if (delay !== undefined && Number.isSafeInteger(payload.revision)) {
      // This view stays visible while feedback plays; the hidden controller's timers may pause.
      dismissTimer = setTimeout(() => {
        void invoke("dismiss_overlay", { revision: payload.revision }).catch(() => {});
      }, delay);
    }
  };
  const ready = Promise.all([
    listen("dictation-state", (event) => {
      receivedState = true;
      if (!disposed) applyState(event.payload || {});
    }),
    listen("dictation-level", (event) => { if (!disposed) onLevel(event.payload); }),
  ].map(async (registration) => {
    const release = await registration;
    if (disposed) release();
    else unlisten.push(release);
  })).then(async () => {
    if (disposed) return;
    const snapshot = await invoke("get_overlay_state", {});
    if (!disposed && !receivedState && snapshot) applyState(snapshot);
  });
  return {
    ready,
    dispose() { disposed = true; clearTimeout(dismissTimer); for (const release of unlisten.splice(0)) release(); },
  };
}
