import assert from "node:assert/strict";
import { test } from "node:test";
import { connectOverlay, OVERLAY_DISMISS_DELAYS } from "../src/voice/overlaySync.js";

test("HUD subscribes before recovering a state emitted while its page was loading", async () => {
  const order = [], states = [];
  const connection = connectOverlay({
    listen: async (_event, _handler) => { order.push("listen"); return () => {}; },
    invoke: async () => { order.push("snapshot"); return { state: "recording", intent: "dictation", phase: "record", countdown: 42 }; },
    onState: (state) => states.push(state),
    onLevel: () => {},
  });
  await connection.ready;
  assert.equal(order.at(-1), "snapshot");
  assert.equal(order.filter((step) => step === "listen").length, 2);
  assert.deepEqual(states, [{ state: "recording", intent: "dictation", phase: "record", countdown: 42 }]);
  connection.dispose();
});

test("a live HUD event wins over an older snapshot that arrives later", async () => {
  let update, resolveSnapshot;
  const states = [];
  const connection = connectOverlay({
    listen: async (event, handler) => { if (event === "dictation-state") update = handler; return () => {}; },
    invoke: () => new Promise((resolve) => { resolveSnapshot = resolve; }),
    onState: (state) => states.push(state.state),
    onLevel: () => {},
  });
  await new Promise((resolve) => setImmediate(resolve));
  update({ payload: { state: "processing" } });
  resolveSnapshot({ state: "recording" });
  await connection.ready;
  assert.deepEqual(states, ["processing"]);
  connection.dispose();
});

test("unmount during listener registration releases listeners and prevents late updates", async () => {
  const registrations = [], states = [], released = [];
  const connection = connectOverlay({
    listen: (event) => new Promise((resolve) => registrations.push(() => resolve(() => released.push(event)))),
    invoke: async () => { throw new Error("disposed HUD must not request a snapshot"); },
    onState: (state) => states.push(state),
    onLevel: () => {},
  });
  connection.dispose();
  for (const register of registrations) register();
  await connection.ready;
  assert.deepEqual(states, []);
  assert.deepEqual(released.sort(), ["dictation-level", "dictation-state"]);
});

for (const [state, delay] of Object.entries(OVERLAY_DISMISS_DELAYS)) {
  test(`HUD dismisses ${state} feedback even when its main window stays hidden`, async (t) => {
    t.mock.timers.enable({ apis: ["setTimeout"] });
    const calls = [];
    const connection = connectOverlay({
      listen: async () => () => {},
      invoke: async (name, args) => {
        calls.push({ name, args });
        if (name === "get_overlay_state") return { state, revision: 7 };
      },
      onState: () => {}, onLevel: () => {},
    });
    await connection.ready;
    assert.equal(calls.length, 1);
    if (delay) t.mock.timers.tick(delay - 1);
    assert.equal(calls.length, 1);
    t.mock.timers.tick(delay ? 1 : 0);
    assert.deepEqual(calls.at(-1), { name: "dismiss_overlay", args: { revision: 7 } });
    connection.dispose();
  });
}

test("old HUD feedback cannot dismiss a new recording or another completion", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  let update;
  const dismissed = [];
  const connection = connectOverlay({
    listen: async (event, handler) => { if (event === "dictation-state") update = handler; return () => {}; },
    invoke: async (name, args) => {
      if (name === "get_overlay_state") return { state: "done", revision: 1 };
      if (name === "dismiss_overlay") dismissed.push(args.revision);
    },
    onState: () => {}, onLevel: () => {},
  });
  await connection.ready;
  t.mock.timers.tick(OVERLAY_DISMISS_DELAYS.done - 1);
  update({ payload: { state: "recording", revision: 2 } });
  t.mock.timers.tick(5000);
  assert.deepEqual(dismissed, []);
  update({ payload: { state: "done", revision: 3 } });
  t.mock.timers.tick(OVERLAY_DISMISS_DELAYS.done - 1);
  assert.deepEqual(dismissed, []);
  update({ payload: { state: "done", revision: 4 } });
  t.mock.timers.tick(OVERLAY_DISMISS_DELAYS.done - 1);
  assert.deepEqual(dismissed, []);
  t.mock.timers.tick(1);
  assert.deepEqual(dismissed, [4]);
  update({ payload: { state: "error", revision: 5 } });
  connection.dispose();
  t.mock.timers.tick(5000);
  assert.deepEqual(dismissed, [4]);
});

test("pending input remains visible until native completion or cancellation", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const calls = [];
  const connection = connectOverlay({
    listen: async () => () => {},
    invoke: async (name) => {
      calls.push(name);
      return { state: "pending", phase: "pending", revision: 12 };
    },
    onState: () => {}, onLevel: () => {},
  });
  await connection.ready;
  t.mock.timers.tick(120000);
  assert.deepEqual(calls, ["get_overlay_state"]);
  connection.dispose();
});
