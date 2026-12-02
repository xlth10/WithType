import * as motion from "./inkWelcomeMotion.js";
import { inkArrival } from "./inkArrival.js";
import { normalizeWelcomeText, fitWelcomeFontSize } from "./welcome.js";

export const INK_SCALE = 3;
export const PAPER_SCALE = 2;
export const DURATION = motion.DURATION;

/** One renderer for the approved preview and the bundled desktop frontend. */
export function createInkWelcome({ world, ui, paper, ink, fibers }) {
  const ctx = ink.getContext('2d');
  const bandCanvas = document.createElement('canvas');
  const bandCtx = bandCanvas.getContext('2d');
  const raster = document.createElement('canvas');
  const rasterCtx = raster.getContext('2d', { willReadFrequently: true });
  if (!ctx || !bandCtx || !rasterCtx || !fibers.getContext('2d')) throw new Error('Canvas 2D is unavailable');
  const viewport = () => ({ width: Math.max(1, world.clientWidth || innerWidth), height: Math.max(1, world.clientHeight || innerHeight) });
  let W = 0, H = 0, X = 0, Y = 0, dpr = 1, renderScale = INK_SCALE, fiberScale = PAPER_SCALE;
  let cw = 0, bandH = 0, bandAnchor = 0, pw = 0, ph = 0, fontSize = 30, textWidth = 0, dropHeight = 170, field = null;
  let clock = 0, disposed = false, lastSettled = false, preparedKey = '', welcomeText = '';
  const dropAt = (t) => motion.dropAt(t, dropHeight);
  // The front advances through a fixed paper field; deposited ink never stretches with it.
  const liquidAt = (t) => {
    const elapsed = Math.max(0, t - .70);
    const penetration = motion.clamp((Math.sqrt(elapsed + .025) - Math.sqrt(.025)) / (Math.sqrt(.68 + .025) - Math.sqrt(.025)));
    return { elapsed, front: field.budget * penetration, morph: motion.sineInOut(motion.seg(t, 1.24, 2.12)) };
  };
  world.dataset.ready = 'false'; world.dataset.finished = 'false'; world.style.transform = 'none';
  ui.style.opacity = '0'; ui.style.transform = 'none'; ui.inert = true; paper.style.opacity = '1'; ink.style.opacity = '1';

function paperHash(x, y) {
  let n = Math.imul(x, 374761393) + Math.imul(y, 668265263);
  n = Math.imul(n ^ (n >>> 13), 1274126177);
  return ((n ^ (n >>> 16)) >>> 0) / 4294967295;
}
function valueNoise(x, y) {
  const ix = Math.floor(x), iy = Math.floor(y), fx = x - ix, fy = y - iy;
  const u = motion.sineInOut(fx), v = motion.sineInOut(fy);
  return motion.lerp(motion.lerp(paperHash(ix, iy), paperHash(ix + 1, iy), u), motion.lerp(paperHash(ix, iy + 1), paperHash(ix + 1, iy + 1), u), v);
}
function noise(x, y) {
  return .58 * valueNoise(x / 4.7, y / 2.4) + .28 * valueNoise(x / 1.4, y / .8) + .14 * paperHash(Math.floor(x * 3), Math.floor(y * 3));
}
function distance(mask, width, height) {
  const d = new Float32Array(mask.length);
  for (let i = 0; i < d.length; i++) d[i] = mask[i] > .12 ? 0 : 1e4;
  const rt = Math.SQRT2;
  for (let y = 0; y < height; y++) for (let x = 0; x < width; x++) {
    const i = y * width + x; let v = d[i];
    if (x) v = Math.min(v, d[i - 1] + 1);
    if (y) v = Math.min(v, d[i - width] + 1);
    if (x && y) v = Math.min(v, d[i - width - 1] + rt);
    if (y && x + 1 < width) v = Math.min(v, d[i - width + 1] + rt);
    d[i] = v;
  }
  for (let y = height - 1; y >= 0; y--) for (let x = width - 1; x >= 0; x--) {
    const i = y * width + x; let v = d[i];
    if (x + 1 < width) v = Math.min(v, d[i + 1] + 1);
    if (y + 1 < height) v = Math.min(v, d[i + width] + 1);
    if (x + 1 < width && y + 1 < height) v = Math.min(v, d[i + width + 1] + rt);
    if (x && y + 1 < height) v = Math.min(v, d[i + width - 1] + rt);
    d[i] = v;
  }
  return d;
}
function prepare(value) {
  if (disposed) return;
  welcomeText = normalizeWelcomeText(value);
  const size = viewport();
  W = size.width; H = size.height; X = W / 2; Y = H / 2;
  dpr = Math.min(3, Math.max(1, Number(globalThis.devicePixelRatio) || 1));
  renderScale = Math.min(4, Math.max(INK_SCALE, Math.ceil(dpr * 1.75)));
  fiberScale = Math.max(PAPER_SCALE, Math.ceil(dpr));
  const preferredSize = Math.min(30, Math.max(24, W / 28));
  const fontAt = (s) => `420 ${s}px "Typefree UI", "Segoe UI", sans-serif`;
  fontSize = fitWelcomeFontSize(preferredSize, (W - 64) / (2.12 * 1.06), (s) => {
    rasterCtx.font = fontAt(s); return rasterCtx.measureText(welcomeText).width;
  });
  dropHeight = Math.min(170, (H / 2 - 54) / 2 + 24);
  const font = fontAt(fontSize);
  rasterCtx.font = font; textWidth = rasterCtx.measureText(welcomeText).width;
  const key = JSON.stringify([W, H, dpr, welcomeText, fontSize, textWidth]);
  if (field && key === preparedKey) return;
  preparedKey = key; lastSettled = false;
  world.dataset.welcome = welcomeText; world.dataset.fontSize = String(fontSize); world.dataset.textWidth = String(textWidth);
  ink.width = Math.round(W * dpr); ink.height = Math.round(H * dpr);
  ink.style.left = '0px'; ink.style.top = '0px';
  ink.style.width = W + 'px'; ink.style.height = H + 'px';

  // Band-only offscreen buffer covers just the settled glyph + wet halo height around Y.
  cw = Math.ceil(Math.max(240, textWidth + 72));
  bandH = Math.ceil(Math.max(112, fontSize * 3.8));
  bandAnchor = bandH / 2;
  pw = cw * renderScale; ph = bandH * renderScale;
  bandCanvas.width = pw; bandCanvas.height = ph;
  raster.width = pw; raster.height = ph;
  rasterCtx.setTransform(renderScale, 0, 0, renderScale, 0, 0);
  rasterCtx.clearRect(0, 0, cw, bandH);
  rasterCtx.font = font; rasterCtx.textAlign = 'center'; rasterCtx.textBaseline = 'middle';
  rasterCtx.fillStyle = '#000'; rasterCtx.fillText(welcomeText, cw / 2, bandAnchor);
  const pixels = rasterCtx.getImageData(0, 0, pw, ph).data;
  const a = new Float32Array(pw * ph), porosity = new Float32Array(pw * ph), arrival = new Float32Array(pw * ph), arrivalTime = new Float32Array(pw * ph), nucleus = new Float32Array(pw * ph);
  const gridWidth = cw + 1, gridHeight = bandH + 1;
  const travel = inkArrival(gridWidth, gridHeight, cw / 2, bandAnchor, (dx, dy) => .55 + .72 * valueNoise(dx / 15, dy / 9) + .35 * valueNoise(dx / 3, dy / 2));
  const budget = motion.clamp((textWidth * .50 - 9.6) * .30, 20, 52), rootStart = Math.sqrt(.025), rootSpan = Math.sqrt(.705) - rootStart;
  let minX = pw, maxX = 0, minY = ph, maxY = 0;
  let wetTop = ph, wetBottom = 0;
  for (let y = 0; y < ph; y++) for (let x = 0; x < pw; x++) {
    const i = y * pw + x, dx = x / renderScale - cw / 2, dy = y / renderScale - bandAnchor, n = noise(x / renderScale, y / renderScale);
    a[i] = pixels[4 * i + 3] / 255; porosity[i] = n;
    const gx = x / renderScale, gy = y / renderScale, ix = Math.floor(gx), iy = Math.floor(gy), fx = gx - ix, fy = gy - iy;
    arrival[i] = Math.max(0, motion.lerp(motion.lerp(travel[iy * gridWidth + ix], travel[iy * gridWidth + ix + 1], fx), motion.lerp(travel[(iy + 1) * gridWidth + ix], travel[(iy + 1) * gridWidth + ix + 1], fx), fy) + (n - .5) * 1.3);
    arrivalTime[i] = (rootStart + arrival[i] / budget * rootSpan) ** 2 - .025;
    nucleus[i] = Math.exp(-(dx * dx + dy * dy) / (2 * 22 ** 2));
    if (arrival[i] <= budget + 5 || a[i] > .01) {
      if (x < minX) minX = x; if (x + 1 > maxX) maxX = x + 1;
      if (y < minY) minY = y; if (y + 1 > maxY) maxY = y + 1;
      wetTop = Math.min(wetTop, y); wetBottom = Math.max(wetBottom, y + 1);
    }
  }
  const pad = 4 * renderScale;
  const x0 = Math.max(0, (minX < maxX ? minX : 0) - pad), x1 = Math.min(pw, (minX < maxX ? maxX : pw) + pad);
  const y0 = Math.max(0, (minY < maxY ? minY : 0) - pad), y1 = Math.min(ph, (minY < maxY ? maxY : ph) + pad);
  const solid = Float32Array.from(a, (v) => v > .5 ? 1 : 0);
  const outside = distance(solid, pw, ph), inside = distance(Float32Array.from(solid, (v) => 1 - v), pw, ph);
  const sdf = Float32Array.from(outside, (v, i) => (v - inside[i]) / renderScale);
  const image = bandCtx.createImageData(pw, ph);
  const imgData = image.data;
  for (let i = 0; i < pw * ph; i++) { imgData[4 * i] = 40; imgData[4 * i + 1] = 44; imgData[4 * i + 2] = 39; imgData[4 * i + 3] = 0; }
  field = {
    a, porosity, arrival, arrivalTime, nucleus, sdf, budget, image,
    x0, x1, y0, y1,
    top: Math.min(wetTop, Math.floor((bandAnchor - fontSize * 2.1) * renderScale)),
    bottom: Math.min(ph, Math.max(wetBottom, Math.ceil((bandAnchor + fontSize * 2.1) * renderScale))),
  };

  fibers.width = Math.round(W * fiberScale); fibers.height = Math.round(H * fiberScale);
  const g = fibers.getContext('2d'), random = motion.rng(2317);
  g.setTransform(fiberScale, 0, 0, fiberScale, 0, 0); g.lineCap = 'round';
  for (let i = 0; i < Math.ceil(W * H / 560); i++) {
    const x = random() * W, y = random() * H, len = 1 + random() * 7, dy = (random() - .5) * 3;
    g.strokeStyle = `rgba(112,108,87,${.016 + random() * .030})`; g.lineWidth = .22 + random() * .3;
    g.beginPath(); g.moveTo(x, y); g.quadraticCurveTo(x + len * .52, y + dy * .3, x + len, y + dy); g.stroke();
  }
  for (let i = 0; i < 95; i++) {
    const x = random() * W, y = random() * H;
    g.strokeStyle = 'rgba(128,121,95,.026)'; g.lineWidth = .32;
    g.beginPath(); g.moveTo(x, y); g.bezierCurveTo(x + 5, y - 1, x + 10, y + 2, x + 15, y + 1); g.stroke();
  }
}
function drawBead(cx, cy, rx, ry, alpha) {
  ctx.globalAlpha = alpha; ctx.fillStyle = '#282c27'; ctx.beginPath();
  // Initial rx and ry match; the existing fall and impact preserve liquid deformation.
  ctx.ellipse(cx, cy, rx, ry, 0, 0, Math.PI * 2);
  ctx.fill(); ctx.globalAlpha = 1;
}

function drawInkBand(t) {
  if (t >= 2.12 && lastSettled) return;
  lastSettled = t >= 2.12;
  const { a, porosity, arrival, arrivalTime, nucleus, sdf, image, x0, x1, y0, y1 } = field;
  const data = image.data;
  const { elapsed, front, morph } = liquidAt(t);
  const touch = motion.seg(t, .70, .735), settled = t >= 2.12;
  const sharp = motion.cubicInOut(motion.seg(morph, .52, 1));
  const softness = settled ? .11 : motion.lerp(.55, .11, morph);
  const jitter = 1 - .78 * sharp;
  const haloWeight = (1 - morph) * .08;
  const haloDecay = .8 - .43 * morph;
  for (let y = y0; y < y1; y++) {
    const row = y * pw;
    for (let x = x0; x < x1; x++) {
      const i = row + x, pool = arrival[i] - front;
      // The liquid footprint changes topology into the letter footprint, then locks onto
      // native anti-aliased glyph edges for razor-sharp Retina rendering.
      const contour = motion.lerp(pool, sdf[i], morph) + (porosity[i] - .5) * .16 * morph * jitter;
      const core = motion.clamp(.5 - contour / (softness * 2));
      const halo = Math.exp(-Math.max(0, contour) / haloDecay) * haloWeight * (.65 + .35 * porosity[i]);
      const age = Math.max(0, elapsed - arrivalTime[i]);
      const wetDensity = (.58 + .36 * (1 - Math.exp(-age / .07))) * (.76 + .24 * nucleus[i]) - .07 * porosity[i];
      const density = motion.lerp(wetDensity, .97 - .055 * porosity[i], morph);
      const sdfAlpha = touch * Math.max(core * density, halo);
      const crispAlpha = touch * a[i] * (.985 - .025 * porosity[i]);
      const alpha = sharp > 0 ? motion.lerp(sdfAlpha, crispAlpha, sharp * .92) : sdfAlpha;
      data[4 * i + 3] = Math.round(255 * motion.clamp(alpha));
    }
  }
  if (x1 > x0 && y1 > y0) bandCtx.putImageData(image, 0, 0, x0, y0, x1 - x0, y1 - y0);
}

function drawInk(t) {
  ctx.setTransform(1, 0, 0, 1, 0, 0);
  ctx.clearRect(0, 0, ink.width, ink.height);
  const m = motion.view(motion.cameraAt(t, W, H), { W, H });
  ctx.setTransform(m[0] * dpr, m[1] * dpr, m[2] * dpr, m[3] * dpr, m[4] * dpr, m[5] * dpr);
  ctx.imageSmoothingEnabled = true;
  ctx.imageSmoothingQuality = 'high';
  if (t >= .70) {
    drawInkBand(t);
    const exit = motion.cubicInOut(motion.seg(t, 2.70, 3.18));
    const inkOpacity = 1 - exit;
    if (inkOpacity > .001) {
      const liftY = -12 * exit;
      const exitScale = 1 - .015 * exit;
      ctx.save();
      ctx.globalAlpha = inkOpacity;
      ctx.translate(X, Y + liftY);
      if (exitScale !== 1) ctx.scale(exitScale, exitScale);
      ctx.drawImage(bandCanvas, -cw / 2, -bandAnchor, cw, bandH);
      ctx.restore();
    }
  }
  if (t < .82) {
    const p = dropAt(t), absorb = motion.cubicOut(motion.seg(t, .70, .82));
    const hit = motion.impactAt(t);
    const radius = 9.6, op = 1 - motion.seg(t, .70, .80);
    const sh = ctx.createRadialGradient(X, Y + 3, 0, X, Y + 3, 14);
    sh.addColorStop(0, `rgba(40,44,39,${(.02 + .09 * motion.clamp(1 + p.y / dropHeight)) * op})`); sh.addColorStop(1, 'rgba(40,44,39,0)');
    ctx.fillStyle = sh; ctx.save(); ctx.translate(X, Y + 3); ctx.scale(1, .22);
    ctx.translate(-X, -Y - 3); ctx.fillRect(X - 14, Y - 11, 28, 28); ctx.restore();
    const elongation = 1 + .16 * motion.seg(t, .14, .70) ** 2 * (1 - absorb);
    drawBead(X, Y + p.y, radius * hit.sx * (1 + absorb * .20) / Math.sqrt(elongation), radius * hit.sy * (1 - absorb * .82) * elongation, op);
  }
  ctx.setTransform(1, 0, 0, 1, 0, 0);
}

function seek(value) {
  if (disposed) return;
  const numeric = Number(value);
  const t = Number.isNaN(numeric) ? 0 : motion.clamp(numeric, 0, DURATION); clock = t;
  const finished = t >= DURATION;
  world.style.transform = 'none';
  world.dataset.time = t.toFixed(6); world.dataset.duration = String(DURATION);
  world.dataset.finished = String(finished); world.dataset.phase = t < .70 ? 'drop' : t < 1.24 ? 'absorb' : t < 2.12 ? 'form' : t < 2.7 ? 'welcome' : !finished ? 'expand' : 'ready';
  const paperReveal = motion.cubicOut(motion.seg(t, 2.82, 3.44));
  const uiReveal = motion.cubicOut(motion.seg(t, 2.84, DURATION));
  paper.style.opacity = String(finished ? 0 : 1 - paperReveal);
  ink.style.opacity = '1';
  if (finished) {
    ui.style.opacity = '1';
    ui.style.transform = 'none';
    ui.style.removeProperty?.('--ink-reveal');
    ui.inert = false;
  } else {
    ui.style.opacity = String(uiReveal);
    const dy = (1 - uiReveal) * 10;
    const sc = 1 + (1 - uiReveal) * .012;
    ui.style.transform = uiReveal > 0 ? `translate3d(0, ${dy.toFixed(2)}px, 0) scale(${sc.toFixed(4)})` : 'none';
    ui.style.setProperty?.('--ink-reveal', uiReveal.toFixed(4));
    ui.inert = true;
  }
  if (field && !finished) drawInk(t);
}
function snapshot() {
  return { time: clock, width: W, height: H, welcomeText, fontSize, textWidth, dropHeight, inkScale: renderScale, paperScale: fiberScale };
}
function track(t) {
  const matrix = motion.view(motion.cameraAt(t, W, H), { W, H });
  const project = (x, y) => [matrix[0] * x + matrix[4], matrix[3] * y + matrix[5]];
  const box = (x, y, w, h) => { const a = project(x, y), b = project(x + w, y + h); return { x: a[0], y: a[1], w: b[0] - a[0], h: b[1] - a[1] }; };
  const p = dropAt(t), op = 1 - motion.cubicInOut(motion.seg(t, 2.70, 3.18));
  return {
    drop: { ...box(X - 18, Y + p.y - 18, 36, 36), op: t < .82 ? 1 - motion.seg(t, .70, .80) : 0 },
    ink: { ...box(X - cw / 2, Y - bandAnchor + field.top / renderScale, cw, (field.bottom - field.top) / renderScale), op: t >= .70 ? op : 0 },
  };
}
function destroy() {
  if (disposed) return;
  seek(DURATION); disposed = true; field = null;
  for (const canvas of [ink, fibers, bandCanvas, raster]) { canvas.width = 0; canvas.height = 0; }
}
return { prepare, seek, snapshot, track, destroy };
}
