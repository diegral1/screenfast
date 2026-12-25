import { StudioShader } from './shader.js';
import { FxLayer } from './fx.js';

const clamp = (v, lo = 0, hi = 1) => Math.max(lo, Math.min(hi, v));
const lerp = (a, b, t) => a + (b - a) * t;
const invLerp = (a, b, v) => clamp((v - a) / (b - a));
const smooth = (t) => { const x = clamp(t); return x * x * (3 - 2 * x); };
const easeOutExpo = (t) => { const x = clamp(t); return x === 1 ? 1 : 1 - Math.pow(2, -10 * x); };
const easeOutQuart = (t) => 1 - Math.pow(1 - clamp(t), 4);
const easeOutBack = (t) => { const x = clamp(t), c1 = 1.70158, c3 = c1 + 1; return 1 + c3 * Math.pow(x - 1, 3) + c1 * Math.pow(x - 1, 2); };
const easeInCubic = (t) => { const x = clamp(t); return x * x * x; };
const easeInOutCubic = (t) => { const x = clamp(t); return x < 0.5 ? 4 * x * x * x : 1 - Math.pow(-2 * x + 2, 3) / 2; };

function pulse(t, e, d = 0.25) { const dt = t - e; return (dt < 0 || dt > d * 5) ? 0 : Math.exp(-dt / d); }
function flash(t, e, d = 0.09) { const dt = t - e; return (dt < 0 || dt > d) ? 0 : Math.pow(1 - dt / d, 2.2); }
function band(t, s, e, fi = 0.16, fo = 0.16) {
  return clamp((fi > 0 ? smooth(invLerp(s, s + fi, t)) : (t >= s ? 1 : 0)) * (fo > 0 ? smooth(invLerp(e, e - fo, t)) : (t <= e ? 1 : 0)));
}
function setScene(el, op) {
  if (op <= 0.002) { el.style.opacity = '0'; el.style.visibility = 'hidden'; }
  else { el.style.visibility = 'visible'; el.style.opacity = op.toFixed(4); }
}

function fitViewport() {
  const f = document.getElementById('frame');
  const s = Math.min(window.innerWidth / 1920, window.innerHeight / 1080);
  f.style.transform = `translate(${(window.innerWidth - 1920 * s) * 0.5}px, ${(window.innerHeight - 1080 * s) * 0.5}px) scale(${s})`;
}
window.addEventListener('resize', fitViewport);
fitViewport();

async function init() {
  const [data, tl] = await Promise.all([
    fetch('./data.json').then((r) => r.json()),
    fetch('./timeline.json').then((r) => r.json()),
  ]);
  await document.fonts.ready;

  const fm = data.featureMedia || {};
  const uiImgA = document.getElementById('ui-img-a');
  const uiImgB = document.getElementById('ui-img-b');
  const featImg = document.getElementById('feat-img');
  if (fm.uiPrimary) uiImgA.src = fm.uiPrimary;
  if (fm.uiSecondary) uiImgB.src = fm.uiSecondary;
  const imgCache = new Set([uiImgA.src, uiImgB.src, ...Object.values(fm).filter((v) => typeof v === 'string' && v.startsWith('.'))]);
  await Promise.all(Array.from(imgCache).map((src) => new Promise((res) => { const im = new Image(); im.onload = res; im.onerror = res; im.src = src; })));

  // Populate 20x17 = 340 cell size grid (1 cell = 1 MB!)
  const GRID_COLS = 20, GRID_ROWS = 17, GRID_TOTAL = GRID_COLS * GRID_ROWS; // 340
  const mbGrid = document.getElementById('mb-grid');
  const cells = [];
  for (let i = 0; i < GRID_TOTAL; i++) {
    const c = document.createElement('div');
    c.className = 'g-cell';
    mbGrid.appendChild(c);
    cells.push(c);
  }
  // Exact 3 center cells representing ScreenFast 2.8 MB!
  const CENTER_ROW = 8;
  const sfCells = new Set([CENTER_ROW * GRID_COLS + 9, CENTER_ROW * GRID_COLS + 10, CENTER_ROW * GRID_COLS + 11]);
  const centerIdx = CENTER_ROW * GRID_COLS + 10;

  // Populate clean minimal 9x9 QR matrix inside Phone LAN Camera mockup
  const qrEl = document.getElementById('lan-qr');
  const qrPattern = [
    1,1,1,0,1,0,1,1,1,
    1,0,1,0,0,0,1,0,1,
    1,1,1,0,1,0,1,1,1,
    0,0,0,1,0,1,0,0,0,
    1,0,1,1,1,0,1,1,0,
    0,1,0,0,1,1,0,0,1,
    1,1,1,0,1,0,1,0,1,
    1,0,1,0,0,1,0,1,0,
    1,1,1,0,1,0,1,1,1,
  ];
  qrPattern.forEach((v) => {
    const px = document.createElement('div');
    px.className = v ? 'qr-px on' : 'qr-px';
    qrEl.appendChild(px);
  });

  // Zero-G floating ScreenFast SVG constellation
  const markPathD = document.getElementById('sf-mark-path').getAttribute('d');
  const logoField = document.getElementById('logo-field');
  const floatSpecs = [
    { x: 180,  y: 790, sz: 112, vx: -28, vy: -310, rot0: -18, vrot: -14, alpha: 0.72, blur: 0.5, crimson: true },
    { x: 1710, y: 750, sz: 126, vx:  34, vy: -345, rot0:  22, vrot:  18, alpha: 0.76, blur: 0.5, crimson: true },
    { x: 350,  y: 920, sz:  74, vx: -14, vy: -280, rot0:  14, vrot: -24, alpha: 0.42, blur: 2.5, crimson: false },
    { x: 1550, y: 900, sz:  82, vx:  22, vy: -295, rot0: -26, vrot:  20, alpha: 0.46, blur: 2.0, crimson: true },
    { x: 520,  y: 960, sz:  52, vx: -20, vy: -390, rot0:  32, vrot:  28, alpha: 0.34, blur: 4.0, crimson: false },
    { x: 1380, y: 980, sz:  58, vx:  16, vy: -375, rot0: -12, vrot: -26, alpha: 0.36, blur: 3.5, crimson: false },
    { x: 110,  y: 620, sz:  64, vx: -36, vy: -205, rot0: -38, vrot:  16, alpha: 0.30, blur: 4.5, crimson: true },
    { x: 1810, y: 600, sz:  68, vx:  32, vy: -225, rot0:  28, vrot: -18, alpha: 0.32, blur: 4.0, crimson: true },
    { x: 640,  y: 860, sz:  44, vx: -18, vy: -460, rot0:  42, vrot: -32, alpha: 0.28, blur: 3.0, crimson: true },
    { x: 1260, y: 880, sz:  46, vx:  24, vy: -440, rot0: -36, vrot:  30, alpha: 0.28, blur: 3.0, crimson: false },
    { x: 280,  y: 820, sz:  90, vx: -42, vy: -240, rot0:  10, vrot:  12, alpha: 0.24, blur: 6.0, crimson: false },
    { x: 1640, y: 830, sz:  96, vx:  40, vy: -260, rot0: -14, vrot: -12, alpha: 0.26, blur: 6.0, crimson: true },
  ];
  const floatEls = floatSpecs.map((sp) => {
    const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
    svg.setAttribute('viewBox', '0 0 512 512');
    svg.setAttribute('width', String(sp.sz));
    svg.setAttribute('height', String(sp.sz));
    svg.classList.add('float-logo');
    const path = document.createElementNS('http://www.w3.org/2000/svg', 'path');
    path.setAttribute('d', markPathD);
    path.setAttribute('fill', sp.crimson ? '#ff2c3b' : '#f4f1ee');
    path.setAttribute('fill-rule', 'evenodd');
    svg.appendChild(path);
    svg.style.filter = `blur(${sp.blur}px) drop-shadow(0 0 22px rgba(255,32,46,${sp.crimson ? 0.65 : 0.35}))`;
    logoField.appendChild(svg);
    return svg;
  });

  const sz = data.sizeMb, rm = data.ramMb, ev = tl.events, beatSec = tl.beatSec;
  document.getElementById('grid-ratio').textContent = `${Math.round(sz.openscreen / sz.screenfast)}× smaller`;
  document.getElementById('end-url').textContent = data.brand.url;

  const gl = new StudioShader(document.getElementById('gl-canvas'));
  const fx = new FxLayer(document.getElementById('fx-canvas'));

  // DOM refs
  const horizon = document.getElementById('horizon-line');
  const flashEl = document.getElementById('flash-overlay');
  const fadeEl = document.getElementById('fade-overlay');
  const sHook = document.getElementById('s-hook'), hookFrame = document.getElementById('hook-frame'), hookTitle = document.getElementById('hook-title');
  const sUi = document.getElementById('s-ui'), uiCard = document.getElementById('ui-card'), uiPlayhead = document.getElementById('ui-playhead'), uiSheen = document.querySelector('.ui-sheen');
  const uiW = [1, 2, 3].map((i) => document.getElementById(`ui-word-${i}`));

  const sGrid = document.getElementById('s-grid'), gridWorld = document.getElementById('grid-world');
  const gridBrand = document.getElementById('grid-brand'), gridVal = document.getElementById('grid-val'), gridRatio = document.getElementById('grid-ratio');

  const sRam = document.getElementById('s-ram');
  const ramOsVal = document.getElementById('ram-os-val'), ramRecVal = document.getElementById('ram-rec-val'), ramSfVal = document.getElementById('ram-sf-val');
  const ramOsBar = document.getElementById('ram-os-bar'), ramRecBar = document.getElementById('ram-rec-bar'), ramSfBar = document.getElementById('ram-sf-bar');
  const ramRowOs = document.getElementById('ram-row-os'), ramRowRec = document.getElementById('ram-row-rec'), ramRowSf = document.getElementById('ram-row-sf');

  const sFeat = document.getElementById('s-features'), featCard = document.getElementById('feat-card'), featChrome = document.getElementById('feat-chrome');
  const featWorld = document.getElementById('feat-world'), featCursor = document.getElementById('feat-cursor'), featTitle = document.getElementById('feat-title');
  const ovRecord = document.getElementById('ov-record'), recWaves = Array.from(document.querySelectorAll('.rec-waves span'));
  const ovPhone = document.getElementById('ov-phone'), lanPulseDot = document.getElementById('lan-pulse-dot');
  const ovKeys = document.getElementById('ov-keys'), kc1 = document.getElementById('kc-1'), kc2 = document.getElementById('kc-2');
  const ovCaptions = document.getElementById('ov-captions'), capWords = [0, 1, 2, 3].map((i) => document.getElementById(`cw-${i}`));
  const ovExport = document.getElementById('ov-export'), exportTop = document.getElementById('export-top'), exportTrack = document.getElementById('export-track'), exportVeinFill = document.getElementById('export-vein-fill'), exportPctVal = document.getElementById('export-pct-val');

  const sDot = document.getElementById('s-dot'), heroDot = document.getElementById('hero-dot');
  const sEnd = document.getElementById('s-end'), endWrap = document.getElementById('end-wrap'), endLogoWrap = document.getElementById('end-logo-wrap'), endWordmark = document.getElementById('end-wordmark'), endRule = document.getElementById('end-rule'), endUrl = document.getElementById('end-url');

  const featureCuts = [ev.featRecord, ev.featZoom, ev.featPhone, ev.featKeys, ev.featCaptions, ev.featFrames, ev.featExport];
  let lastFeatSrc = '';
  const setFeatImage = (src) => { if (src && src !== lastFeatSrc) { featImg.src = src; lastFeatSrc = src; } };

  window.seek = function (rawT) {
    const t = clamp(rawT, 0, tl.durationSec);
    const frameIdx = Math.round(t * tl.fps);
    const beatPhase = ((t % beatSec) + beatSec) % beatSec;
    const beatEnv = (t >= 3.3333 && t < ev.endCrackStart) ? Math.exp(-beatPhase / 0.13) : 0.15;

    // Restrained optical flashes (zero over-bright harsh strobing at the end!)
    let flashSum =
      flash(t, ev.dropImpact, 0.12) * 0.85 +
      flash(t, ev.titleFlash, 0.10) * 0.42 +
      flash(t, ev.uiDropHit, 0.12) * 0.65 +
      flash(t, ev.gridLightning, 0.14) * 0.90 +
      flash(t, ev.ramSlashHit, 0.08) * 0.32 +
      flash(t, ev.dotImpact, 0.14) * 0.85 +
      flash(t, ev.endCrackStart, 0.10) * 0.48;
    for (const fc of featureCuts) flashSum += flash(t, fc, 0.06) * 0.38;
    flashEl.style.opacity = clamp(flashSum * 0.82, 0, 1).toFixed(4);

    const chroma = clamp(
      pulse(t, ev.dropImpact, 0.16) * 0.9 +
      pulse(t, ev.gridLightning, 0.18) * 0.9 +
      pulse(t, ev.dotImpact, 0.20) * 0.95 +
      pulse(t, ev.endCrackStart, 0.18) * 0.6 +
      featureCuts.reduce((acc, fc) => acc + pulse(t, fc, 0.07) * 0.45, 0),
      0, 1
    );

    let shockAmt = 0, shockRad = 0.2;
    if (t >= ev.dotImpact && t < ev.dotImpact + 0.65) {
      const p = (t - ev.dotImpact) / 0.65; shockAmt = (1 - p) * 0.82; shockRad = 0.08 + p * 0.92;
    }

    // Raymarched blood drop bookend: Opening (0.0 -> 3.4s) AND Dot-Slam Impact Ripple (24.0 -> 25.4s)!
    let dropWeight = 0, dropY = 1.22, dropStretch = 1.1, dropRadius = 0.21, rippleTime = -1, crownAmp = 0;
    if (t < 3.45) {
      dropWeight = 1 - smooth(invLerp(2.35, 3.35, t));
      if (t < ev.dropImpact) {
        const p = Math.pow(invLerp(0.0, ev.dropImpact, t), 1.85);
        dropY = lerp(1.22, 0.04, p); dropStretch = lerp(1.10, 1.65, p); dropRadius = lerp(0.20, 0.23, p);
      } else {
        const rt = t - ev.dropImpact; dropY = -0.55; rippleTime = rt;
        crownAmp = rt < 0.38 ? Math.sin(clamp(rt / 0.38) * Math.PI) * 1.15 : 0.0;
      }
    } else if (t >= ev.dotImpact && t < ev.dotImpact + 1.05) {
      const rt = t - ev.dotImpact;
      dropWeight = (1 - smooth(invLerp(0.28, 1.0, rt))) * 0.88;
      dropY = -0.55; rippleTime = rt;
      crownAmp = rt < 0.32 ? Math.sin(clamp(rt / 0.32) * Math.PI) * 0.95 : 0.0;
    }

    // Smooth global studio dimming during final crack blackout (NO red glowing behind black stickers!)
    const endCool = t >= ev.endDimStart ? clamp(1 - smooth(invLerp(ev.endDimStart, ev.endBlack, t))) : 1.0;
    const endHalo = (t >= ev.endImpulse && t < ev.endBlack) ? smooth(invLerp(ev.endImpulse, ev.endImpulse + 0.35, t)) * endCool : 0;
    const studioGlow = (t >= 3.0 ? 1.0 : smooth(invLerp(1.6, 3.0, t))) * endCool;

    gl.render({
      time: t, dropWeight, dropY, dropStretch, dropRadius, rippleTime, crownAmp,
      studioGlow, beatPulse: beatEnv * endCool, shockAmt, shockRad, chroma, endHalo, fogShift: Math.sin(t * 0.25),
    });

    const horizonOp =
      (t >= 1.7 && t < ev.featExport) ? (t < 3.3 ? smooth(invLerp(1.7, 2.8, t)) * 0.45 : 0.68) :
      (t >= ev.dotFallStart && t < ev.endBlack) ? 0.56 * endCool : 0;
    horizon.style.opacity = horizonOp.toFixed(4);
    horizon.style.top = (t >= ev.endImpulse ? 768 : 832) + 'px';
    horizon.style.transform = `translateX(-50%) scaleX(${easeOutExpo(invLerp(1.7, 3.1, t)).toFixed(4)})`;

    fx.clear();
    const emberSurge = clamp(pulse(t, ev.dropImpact, 0.4) * 1.4 + pulse(t, ev.dotImpact, 0.6) * 2.0, 0, 2.4);
    fx.drawEmbers(t, emberSurge, (t < 0.4 ? t / 0.4 : 0.9) * endCool);

    // 1. HOOK
    const opHook = band(t, 0.0, 3.50, 0.01, 0.32);
    setScene(sHook, opHook);
    if (opHook > 0.002) {
      if (t >= ev.dropImpact && t < ev.dropImpact + 0.55) {
        const lp = 1 - (t - ev.dropImpact) / 0.55;
        const sb = 100 + Math.floor((t - ev.dropImpact) * 24);
        fx.drawBolt(960, 595, 220, 120, sb, lp, 1.15, 95);
        fx.drawBolt(960, 595, 1700, 110, sb + 17, lp, 1.15, 95);
        fx.drawBolt(960, 595, 340, 920, sb + 31, lp * 0.85, 0.8, 70);
        fx.drawBolt(960, 595, 1580, 930, sb + 47, lp * 0.85, 0.8, 70);
        fx.drawShockRing(960, 595, 40 + (1 - lp) * 620, 2.6 * lp, lp * 0.7);
      }
      const fIn = easeOutExpo(invLerp(ev.frameDrawStart, ev.frameDrawStart + 0.55, t));
      hookFrame.style.opacity = clamp(fIn * (1 - smooth(invLerp(3.2, 3.5, t)))).toFixed(4);
      hookFrame.style.transform = `translate(-50%,-50%) scale(${lerp(0.84, 1.0, fIn).toFixed(4)})`;
      const tIn = easeOutQuart(invLerp(ev.titleFlash, ev.titleFlash + 0.28, t));
      const tOut = 1 - smooth(invLerp(2.85, 3.22, t));
      hookTitle.style.opacity = (tIn * tOut).toFixed(4);
      hookTitle.style.transform = `translate(-50%,-50%) scale(${lerp(1.16, 1.0, tIn).toFixed(4)})`;
    }

    // 2. UI REVEAL
    const opUi = band(t, 3.18, 6.40, 0.26, 0.25);
    setScene(sUi, opUi);
    if (opUi > 0.002) {
      const lt = t - 3.3333;
      const enter = easeOutExpo(invLerp(3.18, 3.80, t));
      const exit = smooth(invLerp(5.95, 6.40, t));
      const tiltX = lerp(18, 4.5, enter) + Math.sin(t * 0.9) * 1.3 + exit * 16;
      const tiltY = lerp(-10, -3, enter) + (t >= ev.uiSwap ? lerp(0, 6, easeOutQuart(invLerp(ev.uiSwap, ev.uiSwap + 0.5, t))) : 0);
      uiCard.style.transform = `translateY(${lerp(62, 18, enter) - exit * 100}px) scale(${(lerp(0.88, 1.0, enter) * lerp(1.0, 0.78, exit)).toFixed(4)}) rotateX(${tiltX.toFixed(2)}deg) rotateY(${tiltY.toFixed(2)}deg)`;
      uiImgB.style.opacity = smooth(invLerp(ev.uiSwap - 0.1, ev.uiSwap + 0.18, t)).toFixed(4);
      uiSheen.style.transform = `translateX(${lerp(-110, 140, clamp(lt / 2.2)).toFixed(1)}%)`;
      uiPlayhead.style.left = `${lerp(14, 78, clamp(lt / 2.9)).toFixed(2)}%`;
      uiW.forEach((el, i) => {
        const k = easeOutBack(invLerp(3.52 + i * 0.55, 3.84 + i * 0.55, t));
        el.style.opacity = clamp(k).toFixed(4);
        el.style.transform = `translateY(${lerp(22, 0, clamp(k)).toFixed(1)}px)`;
      });
    }

    // 3. 340-CELL MB SIZE GRID -> LIGHTNING -> 3 TINY CELLS -> PORTAL ZOOM!
    const opGrid = band(t, ev.gridEnter - 0.12, ev.gridZoomEnd + 0.15, 0.22, 0.18);
    setScene(sGrid, opGrid);
    if (opGrid > 0.002) {
      let targetCount = 0;
      let brand = 'OpenScreen';
      let displayVal = 0;
      let isSf = false;

      if (t < ev.gridRecordly) {
        const p = easeOutExpo(invLerp(ev.gridOpenScreen, ev.gridOpenScreen + 0.95, t));
        targetCount = Math.round(336 * p);
        displayVal = sz.openscreen * p;
        brand = 'OpenScreen';
      } else if (t < ev.gridLightning) {
        const p = easeInOutCubic(invLerp(ev.gridRecordly, ev.gridRecordly + 0.65, t));
        targetCount = Math.round(lerp(336, 257, p));
        displayVal = lerp(sz.openscreen, sz.recordly, p);
        brand = 'Recordly';
      } else {
        isSf = true;
        brand = 'ScreenFast';
        const p = easeOutExpo(invLerp(ev.gridLightning, ev.gridLightning + 0.34, t));
        targetCount = Math.round(lerp(257, 3, p));
        displayVal = lerp(sz.recordly, sz.screenfast, p);
      }

      gridBrand.textContent = brand;
      gridVal.textContent = displayVal.toFixed(1);
      gridRatio.style.opacity = isSf ? (smooth(invLerp(ev.gridLightning + 0.22, ev.gridLightning + 0.55, t)) * (1 - smooth(invLerp(ev.gridZoomStart, ev.gridZoomStart + 0.25, t)))).toFixed(4) : '0';

      // Light exact count (draining radially from edges inward when ScreenFast hits!)
      for (let i = 0; i < GRID_TOTAL; i++) {
        const c = cells[i];
        if (isSf && sfCells.has(i)) {
          c.className = 'g-cell sf-lit';
          c.style.opacity = '1';
        } else if (isSf) {
          const distFromCenter = Math.abs(i - centerIdx);
          const lit = distFromCenter < targetCount * 0.5;
          c.className = lit ? 'g-cell lit' : 'g-cell';
          c.style.opacity = lit ? '0.9' : '1';
        } else {
          // Fill from bottom-left up (intuitive volume fill!)
          const lit = i < targetCount;
          c.className = lit ? 'g-cell lit' : 'g-cell';
          c.style.opacity = '1';
        }
      }

      // Crisp horizontal red lightning slash triggering the dramatic drain to 3 cells!
      if (t >= ev.gridLightning && t < ev.gridLightning + 0.34) {
        const dt = t - ev.gridLightning;
        const a = 1 - dt / 0.34;
        fx.drawBolt(380, 560, 1540, 560, 740 + Math.floor(dt * 36), a * 1.15, 1.1, 48);
        fx.drawShockRing(960, 560, 20 + dt * 960, 2.8 * a, a * 0.72);
      }

      // Smooth accelerating PORTAL ZOOM straight INTO the glowing center ScreenFast cell!
      const zp = easeInCubic(invLerp(ev.gridZoomStart, ev.gridZoomEnd, t));
      const zScale = lerp(1.0, 28.0, zp);
      const labelFade = 1 - smooth(invLerp(ev.gridZoomStart - 0.05, ev.gridZoomStart + 0.25, t));
      document.getElementById('grid-top-label').style.opacity = labelFade.toFixed(4);
      gridWorld.style.transform = `scale(${zScale.toFixed(3)})`;
      gridWorld.style.opacity = (1 - smooth(invLerp(ev.gridZoomEnd - 0.28, ev.gridZoomEnd + 0.05, t))).toFixed(4);
    }

    // 4. CLEAN RAM BARS (11.88 - 14.58s)
    const opRam = band(t, ev.ramReveal - 0.14, ev.featRecord + 0.10, 0.24, 0.18);
    setScene(sRam, opRam);
    if (opRam > 0.002) {
      const rOs = easeOutExpo(invLerp(ev.ramReveal + 0.05, ev.ramReveal + 0.78, t));
      const rRec = easeOutExpo(invLerp(ev.ramReveal + 0.20, ev.ramReveal + 0.92, t));
      const rSf = easeOutExpo(invLerp(ev.ramReveal + 0.42, ev.ramReveal + 1.25, t));
      const maxRam = Math.max(rm.openscreen, rm.recordly, rm.screenfast, 1);
      ramOsBar.style.width = `${(rm.openscreen / maxRam * 100 * rOs).toFixed(2)}%`;
      ramRecBar.style.width = `${(rm.recordly / maxRam * 100 * rRec).toFixed(2)}%`;
      ramSfBar.style.width = `${(Math.max(3.8, rm.screenfast / maxRam * 100) * rSf).toFixed(2)}%`;
      ramOsVal.textContent = Math.round(rm.openscreen * rOs);
      ramRecVal.textContent = Math.round(rm.recordly * rRec);
      ramSfVal.textContent = Math.round(rm.screenfast * rSf);
      const spot = smooth(invLerp(ev.ramSlashHit, ev.ramSlashHit + 0.22, t));
      ramRowOs.style.opacity = lerp(1.0, 0.38, spot).toFixed(4);
      ramRowRec.style.opacity = lerp(1.0, 0.38, spot).toFixed(4);
      ramRowSf.style.transform = `scale(${lerp(1.0, 1.03, spot).toFixed(4)})`;
      if (t >= ev.ramSlashHit && t < ev.ramSlashHit + 0.28) {
        const dt = t - ev.ramSlashHit;
        fx.drawBolt(320, 725, 1600, 725, 820 + Math.floor(dt * 30), (1 - dt / 0.28) * 0.9, 0.72, 24);
      }
    }

    // 5. ACCELERATING 7-FEATURE MONTAGE (14.58 - 22.65s)
    const opFeat = band(t, ev.featRecord - 0.10, ev.dotZoomStart + 0.08, 0.16, 0.10);
    setScene(sFeat, opFeat);
    if (opFeat > 0.002) {
      featureCuts.forEach((fc, idx) => {
        const dt = t - fc;
        if (dt >= 0 && dt < 0.16) {
          const a = (1 - dt / 0.16) * 0.88;
          const yL = idx % 2 === 0 ? 480 : 540;
          fx.drawBolt(160, yL + (idx % 2 ? 38 : -38), 1760, yL + (idx % 2 ? -38 : 38), 1900 + idx * 97 + Math.floor(dt * 40), a, 0.85, 58);
        }
      });

      ovRecord.style.opacity = '0'; ovPhone.style.opacity = '0';
      ovKeys.style.opacity = '0'; ovCaptions.style.opacity = '0'; ovExport.style.opacity = '0';
      featCursor.style.opacity = '0'; featChrome.style.opacity = '0';
      featWorld.style.transform = ''; featImg.style.transform = '';
      featImg.style.filter = 'contrast(1.09) saturate(0.80) brightness(1.12)';
      featCard.style.opacity = '1'; featCard.style.borderRadius = '22px';
      featCard.style.transform = 'perspective(1600px) rotateX(2deg) rotateY(-2deg) scale(1)';
      exportTop.style.opacity = '1'; exportTrack.style.opacity = '1'; exportTrack.style.transform = 'scaleX(1)';

      if (t < ev.featZoom) {
        // 1. RECORD (1.50s)
        setFeatImage(fm.record); featTitle.textContent = 'Record.';
        const lt = t - ev.featRecord; ovRecord.style.opacity = '1';
        featCard.style.transform = `perspective(1600px) rotateX(3deg) rotateY(${lerp(-6, -2, easeOutQuart(lt / 0.5)).toFixed(2)}deg) scale(${lerp(0.94, 1.0, easeOutQuart(lt / 0.35)).toFixed(4)})`;
        recWaves.forEach((bar, i) => { bar.style.height = `${(18 + Math.abs(Math.sin(t * 14 + i * 0.9)) * 46).toFixed(1)}px`; });
      } else if (t < ev.featPhone) {
        // 2. AUTO-ZOOM (1.35s — smooth glide -> single click -> buttery zoom!)
        setFeatImage(fm.autoZoom); featTitle.textContent = 'Auto-zoom.';
        const lt = t - ev.featZoom, clickT = ev.zoomClick - ev.featZoom;
        const targetX = 560, targetY = 305, mp = easeInOutCubic(clamp(lt / clickT));
        const mx = lerp(240, targetX, mp), my = lerp(190, targetY, mp);
        const camZ = lerp(1.0, 2.05, easeInOutCubic(clamp((lt - clickT) / 0.55)));
        const vw = 1280, vh = 720;
        const tx = clamp(vw * 0.5 - targetX * camZ, vw - vw * camZ, 0);
        const ty = clamp(vh * 0.5 - targetY * camZ, vh - vh * camZ, 0);
        featWorld.style.transform = `translate(${tx.toFixed(2)}px, ${ty.toFixed(2)}px) scale(${camZ.toFixed(4)})`;
        const cx = clamp(mx * camZ + tx, 20, vw - 20), cy = clamp(my * camZ + ty, 20, vh - 20);
        featCursor.style.opacity = '1';
        featCursor.style.transform = `translate(${cx.toFixed(1)}px, ${cy.toFixed(1)}px) scale(${(t >= ev.zoomClick && t < ev.zoomClick + 0.14 ? 0.86 : 1.0).toFixed(3)})`;
        if (t >= ev.zoomClick && t < ev.zoomClick + 0.5) {
          const p = (t - ev.zoomClick) / 0.5;
          fx.drawShockRing(320 + cx, 138 + cy, 10 + (1 - Math.pow(1 - p, 3)) * 96, 2.6 * (1 - p), (1 - p) * 0.85);
        }
      } else if (t < ev.featKeys) {
        // 3. PHONE LAN CAMERA (1.20s — QR phone beaming wirelessly into webcam PIP!)
        setFeatImage(fm.phoneLan); featTitle.textContent = 'Phone LAN camera.';
        ovPhone.style.opacity = '1';
        const lt = t - ev.featPhone;
        const pulseU = (lt * 2.1) % 1;
        // Traveling crimson-white signal packet along arc from phone -> PIP
        const bx = lerp(30, 190, pulseU), by = lerp(150, 120, pulseU) - Math.sin(pulseU * Math.PI) * 52;
        lanPulseDot.setAttribute('cx', bx.toFixed(1));
        lanPulseDot.setAttribute('cy', by.toFixed(1));
      } else if (t < ev.featCaptions) {
        // 4. KEYSTROKES (1.00s — fast!)
        setFeatImage(fm.keystrokes); featTitle.textContent = 'Keystrokes.';
        featImg.style.filter = 'blur(10px) saturate(0.45) brightness(0.36)';
        ovKeys.style.opacity = '1';
        const a1 = t < ev.featKeys + 0.52;
        const k1 = easeOutBack(invLerp(ev.featKeys, ev.featKeys + 0.14, t));
        const k2 = easeOutBack(invLerp(ev.featKeys + 0.52, ev.featKeys + 0.66, t));
        kc1.style.opacity = a1 ? clamp(k1).toFixed(4) : '0'; kc1.style.transform = `scale(${lerp(0.84, 1.0, clamp(k1)).toFixed(4)})`;
        kc2.style.opacity = !a1 ? clamp(k2).toFixed(4) : '0'; kc2.style.transform = `scale(${lerp(0.84, 1.0, clamp(k2)).toFixed(4)})`;
      } else if (t < ev.featFrames) {
        // 5. LOCAL HEX CAPTIONS (0.90s — faster!)
        setFeatImage(fm.captions); featTitle.textContent = 'Local Hex captions.';
        featImg.style.filter = 'blur(10px) saturate(0.45) brightness(0.36)';
        ovCaptions.style.opacity = '1';
        const wt = [19.68, 19.86, 20.04, 20.22];
        capWords.forEach((el, i) => {
          el.classList.toggle('active', t >= wt[i]);
          const pop = pulse(t, wt[i], 0.12);
          el.style.transform = `translateY(${(-pop * 10).toFixed(1)}px) scale(${(1 + pop * 0.08).toFixed(4)})`;
        });
      } else if (t < ev.featExport) {
        // 6. STUDIO FRAMES (0.78s — blazing fast 3-beat morph!)
        setFeatImage(fm.studioFrames); featTitle.textContent = 'Studio frames.';
        if (t < ev.frameMorph2) { featCard.style.borderRadius = '24px'; featCard.style.transform = 'perspective(1600px) rotateX(2deg) rotateY(-6deg) scale(0.95)'; }
        else if (t < ev.frameMorph3) { featCard.style.borderRadius = '14px'; featChrome.style.opacity = '1'; featImg.style.transform = 'translateY(34px)'; featCard.style.transform = 'perspective(1600px) rotateX(6deg) rotateY(5deg) scale(0.96)'; }
        else { featCard.style.borderRadius = '44px'; featCard.style.transform = 'perspective(1600px) rotateX(0deg) rotateY(0deg) scale(0.98)'; }
      } else {
        // 7. EXPORT (100% vein bar retracts right into the glowing progress dot!)
        featCard.style.opacity = '0'; featTitle.textContent = ''; ovExport.style.opacity = '1';
        const ep = easeInOutCubic(invLerp(ev.featExport, ev.exportComplete, t));
        exportVeinFill.style.width = `${(ep * 100).toFixed(2)}%`;
        exportPctVal.textContent = Math.min(100, Math.round(ep * 100));
        // Retract label & bar line seamlessly into dot at 22.42 -> 22.65
        const ret = smooth(invLerp(ev.exportComplete, ev.dotZoomStart, t));
        exportTop.style.opacity = (1 - ret).toFixed(4);
        exportTrack.style.transform = `scaleX(${(1 - ret).toFixed(4)})`;
      }
    }

    // 6. PROGRESS DOT ZOOMS UP -> RISES -> SLAMS FLOOR! (22.65 - 24.50s)
    const opDot = (t >= ev.exportComplete && t < ev.dotImpact + 0.04) ? 1 : 0;
    setScene(sDot, opDot);
    if (opDot > 0) {
      let x = 1570, y = 556, sc = 1.0, sy = 1.0;
      if (t < ev.dotZoomStart) {
        x = 1570; y = 556; sc = 1.0;
      } else if (t < ev.dotFallStart) {
        // Dot detaches, glides to center, swells into glossy crimson orb & lifts upward!
        const p = easeInOutCubic(invLerp(ev.dotZoomStart, ev.dotFallStart, t));
        x = lerp(1570, 960, p);
        y = lerp(556, 210, p);
        sc = lerp(1.0, 2.8, p);
        sy = lerp(1.0, 1.06, p);
      } else {
        // Accelerates straight down & SLAMS the obsidian floor (y=768)!
        const p = easeInCubic(invLerp(ev.dotFallStart, ev.dotImpact, t));
        x = 960;
        y = lerp(210, 768, p);
        sc = lerp(2.8, 2.2, p);
        sy = lerp(1.06, 1.72, p); // motion teardrop stretch!
      }
      heroDot.style.left = `${x.toFixed(1)}px`;
      heroDot.style.top = `${y.toFixed(1)}px`;
      heroDot.style.transform = `scale(${sc.toFixed(3)}, ${(sc * sy).toFixed(3)})`;
    }

    // 7. IMPULSE ZERO-G END CARD -> REFINED DARK CRACK FADE TO BLACK!
    const opEnd = (t >= ev.endImpulse && t < ev.endBlack) ? 1 : 0;
    setScene(sEnd, opEnd);
    if (opEnd > 0) {
      const dt = t - ev.endImpulse;
      const crackDt = t - ev.endCrackStart;
      const fadeContent = endCool; // content dims naturally WITH the world (zero red behind black!)

      const impulse = easeOutBack(clamp(dt / 0.56));
      const driftY = Math.sin(dt * 1.45) * 8 - dt * 10;
      const joltX = crackDt > 0 ? Math.sin(frameIdx * 6.5) * 8 * Math.exp(-crackDt / 0.25) : 0;
      const joltY = crackDt > 0 ? Math.cos(frameIdx * 8.1) * 6 * Math.exp(-crackDt / 0.25) : 0;

      endWrap.style.opacity = fadeContent.toFixed(4);
      endWrap.style.transform = `translate(${joltX.toFixed(1)}px, ${(driftY + joltY).toFixed(1)}px) scale(${(lerp(0.84, 1.0, clamp(impulse)) + dt * 0.012).toFixed(4)})`;
      endLogoWrap.style.transform = `translateY(${lerp(88, 0, clamp(impulse)).toFixed(1)}px) scale(${lerp(0.65, 1.0, clamp(impulse)).toFixed(4)})`;
      endWordmark.style.transform = `translateY(${lerp(40, 0, easeOutQuart(clamp(dt / 0.52))).toFixed(1)}px)`;
      endRule.style.transform = `scaleX(${easeOutExpo(invLerp(0.15, 0.72, dt)).toFixed(4)})`;
      endUrl.style.opacity = smooth(invLerp(0.32, 0.78, dt)).toFixed(4);

      floatEls.forEach((el, idx) => {
        const sp = floatSpecs[idx];
        const rise = (1 - Math.exp(-dt * 1.85)) * (sp.vy * 1.15) - dt * 26;
        const fxX = sp.x + sp.vx * (1 - Math.exp(-dt * 1.6)) * 1.8 + Math.sin(dt * 1.1 + idx) * 16;
        el.style.transform = `translate(${fxX.toFixed(1)}px, ${(sp.y + rise).toFixed(1)}px) rotate(${(sp.rot0 + sp.vrot * dt * 0.72).toFixed(1)}deg)`;
        el.style.opacity = (smooth(invLerp(0.0, 0.35, dt)) * sp.alpha * fadeContent).toFixed(4);
      });

      if (dt < 0.48) {
        const inten = Math.exp(-dt / 0.14);
        fx.drawShockRing(960, 768, 24 + dt * 1240, 3.4 * inten, inten * 0.85);
      }

      // Delicate incandescent glass cracks spider across the darkening obsidian space (ZERO stickers!)
      if (crackDt > 0) {
        const boltInt = Math.exp(-crackDt / 0.24) * 0.95;
        const sd = 5100 + Math.floor(crackDt * 24);
        if (boltInt > 0.04) {
          fx.drawBolt(960, 520, 120, 80, sd, boltInt, 1.1, 78);
          fx.drawBolt(960, 520, 1800, 120, sd + 11, boltInt, 1.1, 78);
          fx.drawBolt(960, 520, 160, 980, sd + 23, boltInt * 0.85, 0.95, 72);
          fx.drawBolt(960, 520, 1780, 980, sd + 37, boltInt * 0.85, 0.95, 72);
        }
        const crackCool = 1 - smooth(invLerp(ev.endDimStart + 0.15, ev.endBlack, t));
        fx.drawGlassCracks(crackDt, crackCool);
      }
    }

    // Smooth absolute pitch black after endBlack (29.42 -> 30.00s)
    fadeEl.style.opacity = t >= ev.endDimStart ? smooth(invLerp(ev.endDimStart, ev.endBlack, t)).toFixed(4) : '0';
    return true;
  };

  window.__ready = true; window.__timeline = tl; window.__data = data;
  window.seek(0);
}

init().catch((err) => { window.__initError = err.message || String(err); console.error(err); });
