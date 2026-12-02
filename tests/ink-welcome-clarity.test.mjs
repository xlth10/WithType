import assert from "node:assert/strict";
import { test } from "node:test";
import { createInkWelcome, DURATION, INK_SCALE, PAPER_SCALE } from "../src/ui/inkWelcome.js";

function makeMockCanvas(log = []) {
  const canvas = {
    width: 0,
    height: 0,
    style: {},
    getContext() {
      return {
        imageSmoothingEnabled: false,
        imageSmoothingQuality: "low",
        globalAlpha: 1,
        fillStyle: "",
        strokeStyle: "",
        lineWidth: 1,
        lineCap: "butt",
        font: "",
        textAlign: "left",
        textBaseline: "alphabetic",
        setTransform() {},
        clearRect() {},
        fillRect() {},
        fillText() {},
        beginPath() {},
        ellipse() {},
        fill() {},
        moveTo() {},
        quadraticCurveTo() {},
        bezierCurveTo() {},
        stroke() {},
        save() {},
        restore() {},
        translate() {},
        scale() {},
        createRadialGradient() { return { addColorStop() {} }; },
        measureText(text) { return { width: text.length * 16 }; },
        getImageData(x, y, w, h) {
          const data = new Uint8ClampedArray(w * h * 4);
          // 模拟中心一条横向文字区域带抗锯齿 alpha
          const cy = Math.floor(h / 2);
          for (let py = Math.max(0, cy - 8); py < Math.min(h, cy + 8); py += 1) {
            for (let px = Math.floor(w * 0.25); px < Math.floor(w * 0.75); px += 1) {
              data[(py * w + px) * 4 + 3] = 220;
            }
          }
          return { width: w, height: h, data };
        },
        createImageData(w, h) {
          return { width: w, height: h, data: new Uint8ClampedArray(w * h * 4) };
        },
        putImageData(...args) { log.push({ type: "putImageData", argsCount: args.length, w: args[5], h: args[6] }); },
        drawImage(...args) { log.push({ type: "drawImage", argsCount: args.length }); },
      };
    },
  };
  return canvas;
}

function makeStyle() {
  const props = new Map();
  return {
    setProperty(k, v) { props.set(k, v); },
    removeProperty(k) { props.delete(k); },
    getProperty(k) { return props.get(k); },
  };
}

test("createInkWelcome 不再用 CSS matrix 拉伸 DOM，缓存定格字带并在结尾洁净收场", () => {
  const drawLog = [];
  const prevDoc = globalThis.document;
  const prevDpr = globalThis.devicePixelRatio;
  globalThis.devicePixelRatio = 2;
  globalThis.document = { createElement: () => makeMockCanvas(drawLog) };

  try {
    const world = { clientWidth: 1060, clientHeight: 720, dataset: {}, style: makeStyle() };
    const ui = { inert: true, style: makeStyle() };
    const paper = { style: makeStyle() };
    const ink = makeMockCanvas(drawLog);
    const fibers = makeMockCanvas(drawLog);

    const welcome = createInkWelcome({ world, ui, paper, ink, fibers });
    assert.equal(INK_SCALE, 3);
    assert.equal(PAPER_SCALE, 2);

    welcome.prepare("Welcome, outsider");
    const snap = welcome.snapshot();
    assert.equal(snap.inkScale, 4);
    assert.equal(ink.width, 2120);
    assert.equal(ink.height, 1440);
    assert.equal(ink.style.width, "1060px");

    welcome.seek(1.5);
    assert.equal(world.style.transform, "none");
    assert.ok(drawLog.some((e) => e.type === "putImageData" && e.argsCount === 7));

    const uploadsBeforeSettle = drawLog.filter((e) => e.type === "putImageData").length;
    welcome.seek(2.12);
    welcome.seek(2.35);
    welcome.seek(2.60);
    const uploadsAfterSettle = drawLog.filter((e) => e.type === "putImageData").length;
    assert.equal(uploadsAfterSettle, uploadsBeforeSettle + 1, "定格后应复用缓存字带，不再逐帧上传 ImageData");

    welcome.seek(3.2);
    assert.equal(world.style.transform, "none");
    assert.ok(Number(ui.style.opacity) > 0 && Number(ui.style.opacity) < 1);
    assert.notEqual(ui.style.transform, "none");

    welcome.seek(DURATION);
    assert.equal(world.dataset.finished, "true");
    assert.equal(ui.style.opacity, "1");
    assert.equal(ui.style.transform, "none");
    assert.equal(ui.style.getProperty("--ink-reveal"), undefined);
    assert.equal(ui.inert, false);

    welcome.destroy();
  } finally {
    globalThis.document = prevDoc;
    globalThis.devicePixelRatio = prevDpr;
  }
});
