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

  // Populate clean minimal QR matrix for Phone LAN camera
  const qrEl = document.getElementById('lan-qr');
  [1,1,1,0,1,0,1,1,1, 1,0,1,0,0,0,1,0,1, 1,1,1,0,1,0,1,1,1, 0,0,0,1,0,1,0,0,0, 1,0,1,1,1,0,1,1,0, 0,1,0,0,1,1,0,0,1, 1,1,1,0,1,0,1,0,1, 1,0,1,0,0,1,0,1,0, 1,1,1,0,1,0,1,1,1].forEach((v) => {
    const px = document.createElement('div'); px.className = v ? 'qr-px on' : 'qr-px'; qrEl.appendChild(px);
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
    svg.setAttribute('viewBox', '0 0 512 512'); svg.setAttribute('width', String(sp.sz)); svg.setAttribute('height', String(sp.sz));
    svg.classList.add('float-logo');
    const path = document.createElementNS('http://www.w3.org/2000/svg', 'path');
    path.setAttribute('d', markPathD); path.setAttribute('fill', sp.crimson ? '#ff2c3b' : '#f4f1ee'); path.setAttribute('fill-rule', 'evenodd');
    svg.appendChild(path);
    svg.style.filter = `blur(${sp.blur}px) drop-shadow(0 0 22px rgba(255,32,46,${sp.crimson ? 0.65 : 0.35}))`;
    logoField.appendChild(svg); return svg;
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

  const sGrid = document.getElementById('s-grid'), gridTopLabel = document.getElementById('grid-top-label'), gridBrand = document.getElementById('grid-brand'), gridVal = document.getElementById('grid-val'), gridRatio = document.getElementById('grid-ratio');

  const sRam = document.getElementById('s-ram'), ramTitleHero = document.getElementById('ram-title-hero'), ramBarsWrap = document.getElementById('ram-bars-wrap');
  const ramOsVal = document.getElementById('ram-os-val'), ramRecVal = document.getElementById('ram-rec-val'), ramSfVal = document.getElementById('ram-sf-val');
  const ramOsBar = document.getElementById('ram-os-bar'), ramRecBar = document.getElementById('ram-rec-bar'), ramSfBar = document.getElementById('ram-sf-bar'), ramLaser = document.getElementById('ram-laser-sweep');
  const ramRowOs = document.getElementById('ram-row-os'), ramRowRec = document.getElementById('ram-row-rec'), ramRowSf = document.getElementById('ram-row-sf');

  const sFeat = document.getElementById('s-features'), featCard = document.getElementById('feat-card'), featWorld = document.getElementById('feat-world'), featCursor = document.getElementById('feat-cursor'), featTitle = document.getElementById('feat-title');
  const ovRecord = document.getElementById('ov-record'), recWaves = Array.from(document.querySelectorAll('.rec-waves span'));
  const ovPhone = document.getElementById('ov-phone'), lanPulseDot = document.getElementById('lan-pulse-dot');
  const ovYoutube = document.getElementById('ov-youtube'), ytUrlText = document.getElementById('yt-url-text'), ytClipCard = document.getElementById('yt-clip-card');
  const ovCamTrans = document.getElementById('ov-camtrans'), camMorphBox = document.getElementById('cam-morph-box');
  const ovKeys = document.getElementById('ov-keys'), kc1 = document.getElementById('kc-1'), kc2 = document.getElementById('kc-2');
  const ovCaptions = document.getElementById('ov-captions'), capWords = [0, 1, 2, 3].map((i) => document.getElementById(`cw-${i}`));
  const ovExport = document.getElementById('ov-export'), exportTop = document.getElementById('export-top'), exportTrack = document.getElementById('export-track'), exportVeinFill = document.getElementById('export-vein-fill'), exportPctVal = document.getElementById('export-pct-val');

  const sDot = document.getElementById('s-dot'), heroDot = document.getElementById('hero-dot');
  const sEnd = document.getElementById('s-end'), endWrap = document.getElementById('end-wrap'), endLogoWrap = document.getElementById('end-logo-wrap'), endWordmark = document.getElementById('end-wordmark'), endRule = document.getElementById('end-rule'), endUrl = document.getElementById('end-url');

  const featureCuts = [ev.featRecord, ev.featZoom, ev.featPhone, ev.featYouTube, ev.featCamTrans, ev.featKeys, ev.featCaptions, ev.featExport];
  let lastFeatSrc = '';
  const setFeatImage = (src) => { if (src && src !== lastFeatSrc) { featImg.src = src; lastFeatSrc = src; } };
  const ytSample = 'youtu.be/screenfast-demo';

  window.seek = function (rawT) {
    const t = clamp(rawT, 0, tl.durationSec);
    const frameIdx = Math.round(t * tl.fps);
    const beatPhase = ((t % beatSec) + beatSec) % beatSec;
    const beatEnv = (t >= 3.20 && t < ev.endCrackStart) ? Math.exp(-beatPhase / 0.13) : 0.15;

    let flashSum =
      flash(t, ev.dropImpact, 0.12) * 0.85 +
      flash(t, ev.titleFlash, 0.10) * 0.42 +
      flash(t, ev.uiDropHit, 0.10) * 0.56 +
      flash(t, ev.ramTitleSlam, 0.12) * 0.50 +
      flash(t, ev.dotImpact, 0.14) * 0.85 +
      flash(t, ev.endCrackStart, 0.10) * 0.46;
    for (const fc of featureCuts) flashSum += flash(t, fc, 0.06) * 0.36;
    flashEl.style.opacity = clamp(flashSum * 0.82, 0, 1).toFixed(4);

    const chroma = clamp(
      pulse(t, ev.dropImpact, 0.16) * 0.9 +
      pulse(t, ev.dotImpact, 0.20) * 0.95 +
      pulse(t, ev.endCrackStart, 0.18) * 0.58 +
      featureCuts.reduce((acc, fc) => acc + pulse(t, fc, 0.07) * 0.46, 0),
      0, 1
    );

    let shockAmt = 0, shockRad = 0.2;
    if (t >= ev.dotImpact && t < ev.dotImpact + 0.65) {
      const p = (t - ev.dotImpact) / 0.65; shockAmt = (1 - p) * 0.82; shockRad = 0.08 + p * 0.92;
    }

    // Raymarched ruby drop bookend (Opening Hook + Dot-Slam Impact!)
    let dropWeight = 0, dropY = 1.22, dropStretch = 1.1, dropRadius = 0.21, rippleTime = -1, crownAmp = 0;
    if (t < 3.35) {
      dropWeight = 1 - smooth(invLerp(2.30, 3.20, t));
      if (t < ev.dropImpact) {
        const p = Math.pow(invLerp(0.0, ev.dropImpact, t), 1.85);
        dropY = lerp(1.22, 0.04, p); dropStretch = lerp(1.10, 1.65, p); dropRadius = lerp(0.20, 0.23, p);
      } else {
        const rt = t - ev.dropImpact; dropY = -0.55; rippleTime = rt;
        crownAmp = rt < 0.38 ? Math.sin(clamp(rt / 0.38) * Math.PI) * 1.15 : 0.0;
      }
    } else if (t >= ev.dotImpact && t < ev.dotImpact + 1.05) {
      const rt = t - ev.dotImpact; dropWeight = (1 - smooth(invLerp(0.28, 1.0, rt))) * 0.88;
      dropY = -0.55; rippleTime = rt; crownAmp = rt < 0.32 ? Math.sin(clamp(rt / 0.32) * Math.PI) * 0.95 : 0.0;
    }

    const endCool = t >= ev.endDimStart ? clamp(1 - smooth(invLerp(ev.endDimStart, ev.endBlack, t))) : 1.0;
    const endHalo = (t >= ev.endImpulse && t < ev.endBlack) ? smooth(invLerp(ev.endImpulse, ev.endImpulse + 0.35, t)) * endCool : 0;
    const studioGlow = (t >= 3.0 ? 1.0 : smooth(invLerp(1.6, 3.0, t))) * endCool;

    gl.render({ time: t, dropWeight, dropY, dropStretch, dropRadius, rippleTime, crownAmp, studioGlow, beatPulse: beatEnv * endCool, shockAmt, shockRad, chroma, endHalo, fogShift: Math.sin(t * 0.25) });

    const horizonOp =
      (t >= 1.7 && t < ev.gridEnter) ? (t < 3.2 ? smooth(invLerp(1.7, 2.8, t)) * 0.45 : 0.65) :
      (t >= ev.featRecord && t < ev.featExport) ? 0.56 :
      (t >= ev.dotFallStart && t < ev.endBlack) ? 0.56 * endCool : 0;
    horizon.style.opacity = horizonOp.toFixed(4);
    horizon.style.top = (t >= ev.endImpulse ? 768 : 832) + 'px';
    horizon.style.transform = `translateX(-50%) scaleX(${easeOutExpo(invLerp(1.7, 3.1, t)).toFixed(4)})`;

    fx.clear();
    fx.drawEmbers(t, clamp(pulse(t, ev.dropImpact, 0.4) * 1.4 + pulse(t, ev.dotImpact, 0.6) * 2.0, 0, 2.4), (t < 0.4 ? t / 0.4 : 0.85) * endCool);

    // 1. HOOK (radial lightning ONLY here!)
    const opHook = band(t, 0.0, 3.36, 0.01, 0.28);
    setScene(sHook, opHook);
    if (opHook > 0.002) {
      if (t >= ev.dropImpact && t < ev.dropImpact + 0.55) {
        const lp = 1 - (t - ev.dropImpact) / 0.55, sb = 100 + Math.floor((t - ev.dropImpact) * 24);
        fx.drawBolt(960, 595, 220, 120, sb, lp, 1.15, 95);
        fx.drawBolt(960, 595, 1700, 110, sb + 17, lp, 1.15, 95);
        fx.drawBolt(960, 595, 340, 920, sb + 31, lp * 0.85, 0.8, 70);
        fx.drawBolt(960, 595, 1580, 930, sb + 47, lp * 0.85, 0.8, 70);
        fx.drawShockRing(960, 595, 40 + (1 - lp) * 620, 2.6 * lp, lp * 0.7);
      }
      const fIn = easeOutExpo(invLerp(ev.frameDrawStart, ev.frameDrawStart + 0.52, t));
      hookFrame.style.opacity = clamp(fIn * (1 - smooth(invLerp(3.05, 3.36, t)))).toFixed(4);
      hookFrame.style.transform = `translate(-50%,-50%) scale(${lerp(0.84, 1.0, fIn).toFixed(4)})`;
      const tIn = easeOutQuart(invLerp(ev.titleFlash, ev.titleFlash + 0.28, t));
      hookTitle.style.opacity = (tIn * (1 - smooth(invLerp(2.75, 3.10, t)))).toFixed(4);
      hookTitle.style.transform = `translate(-50%,-50%) scale(${lerp(1.16, 1.0, tIn).toFixed(4)})`;
    }

    // 2. UI REVEAL (NO horizontal lightning!)
    const opUi = band(t, 3.06, 6.00, 0.24, 0.24);
    setScene(sUi, opUi);
    if (opUi > 0.002) {
      const lt = t - 3.20, enter = easeOutExpo(invLerp(3.06, 3.68, t)), exit = smooth(invLerp(5.55, 6.00, t));
      uiCard.style.transform = `translateY(${lerp(62, 18, enter) - exit * 100}px) scale(${(lerp(0.88, 1.0, enter) * lerp(1.0, 0.78, exit)).toFixed(4)}) rotateX(${(lerp(18, 4.5, enter) + Math.sin(t * 0.9) * 1.3 + exit * 16).toFixed(2)}deg) rotateY(${(lerp(-10, -3, enter) + (t >= ev.uiSwap ? lerp(0, 6, easeOutQuart(invLerp(ev.uiSwap, ev.uiSwap + 0.45, t))) : 0)).toFixed(2)}deg)`;
      uiImgB.style.opacity = smooth(invLerp(ev.uiSwap - 0.1, ev.uiSwap + 0.18, t)).toFixed(4);
      uiSheen.style.transform = `translateX(${lerp(-110, 140, clamp(lt / 2.2)).toFixed(1)}%)`;
      uiPlayhead.style.left = `${lerp(14, 78, clamp(lt / 2.6)).toFixed(2)}%`;
      uiW.forEach((el, i) => {
        const k = easeOutBack(invLerp(3.38 + i * 0.50, 3.68 + i * 0.50, t));
        el.style.opacity = clamp(k).toFixed(4); el.style.transform = `translateY(${lerp(22, 0, clamp(k)).toFixed(1)}px)`;
      });
    }

    // 3. TRUE 3D VECTOR SIZE GRID -> SINGLE RECTANGLE FLIES INTO & SWALLOWS THE CAMERA!
    const opGrid = band(t, ev.gridEnter - 0.12, ev.gridEatEnd + 0.08, 0.22, 0.08);
    setScene(sGrid, opGrid);
    if (opGrid > 0.002) {
      let litCount = 0, brand = 'OpenScreen', val = 0, isCollapsing = false, collapseProg = 0, eatProg = 0;
      if (t < ev.gridRecordly) {
        const p = easeOutExpo(invLerp(ev.gridOpenScreen, ev.gridOpenScreen + 0.95, t));
        litCount = Math.round(336 * p); val = sz.openscreen * p; brand = 'OpenScreen';
      } else if (t < ev.gridCollapse) {
        const p = easeInOutCubic(invLerp(ev.gridRecordly, ev.gridRecordly + 0.65, t));
        litCount = Math.round(lerp(336, 257, p)); val = lerp(sz.openscreen, sz.recordly, p); brand = 'Recordly';
      } else {
        isCollapsing = true; brand = 'ScreenFast';
        collapseProg = clamp(invLerp(ev.gridCollapse, ev.gridSingleHold, t));
        val = lerp(sz.recordly, sz.screenfast, easeOutExpo(collapseProg));
        eatProg = clamp(invLerp(ev.gridEatStart, ev.gridEatEnd, t));
      }

      // Draw crisp razor-sharp 3D vector grid on Canvas2D (ZERO pixelation!)
      fx.draw3DSizeGrid({ t, opacity: opGrid, litCount, isCollapsing, collapseProg, eatProg });

      gridBrand.textContent = brand;
      gridVal.textContent = val.toFixed(1);
      const labelOut = 1 - smooth(invLerp(ev.gridEatStart - 0.05, ev.gridEatStart + 0.25, t));
      gridTopLabel.style.opacity = labelOut.toFixed(4);
      gridRatio.style.opacity = isCollapsing ? (smooth(invLerp(ev.gridSingleHold - 0.2, ev.gridSingleHold + 0.2, t)) * labelOut).toFixed(4) : '0';
    }

    // 4. AFTER EFFECTS KINETIC FULL-SCREEN RAM TITLE -> SMOOTH ZOOM-OUT -> BARS! (NO horizontal lightning!)
    const opRam = band(t, ev.ramTitleSlam - 0.06, ev.featRecord + 0.12, 0.14, 0.18);
    setScene(sRam, opRam);
    if (opRam > 0.002) {
      // Phase A: Full-screen title slams edge-to-edge -> Phase B: smooth zoom-out to clean header!
      const slamIn = easeOutExpo(invLerp(ev.ramTitleSlam, ev.ramTitleSlam + 0.42, t));
      const zoomOut = easeInOutCubic(invLerp(ev.ramZoomOutStart, ev.ramZoomOutStart + 0.58, t));
      const titleScale = lerp(1.62, 1.18, slamIn) * lerp(1.0, 0.48, zoomOut);
      const titleY = lerp(0, -295, zoomOut);
      const tracking = lerp(0.08, -0.02, slamIn);
      ramTitleHero.style.opacity = clamp(slamIn).toFixed(4);
      ramTitleHero.style.transform = `translate(-50%, calc(-50% + ${titleY.toFixed(1)}px)) scale(${titleScale.toFixed(4)})`;
      ramTitleHero.style.letterSpacing = `${tracking.toFixed(4)}em`;

      // Smooth bars glide up as title zooms out!
      const bIn = easeOutExpo(invLerp(ev.ramBarsReveal - 0.08, ev.ramBarsReveal + 0.45, t));
      ramBarsWrap.style.opacity = bIn.toFixed(4);
      ramBarsWrap.style.transform = `translate(-50%, calc(-50% + ${lerp(56, 0, bIn).toFixed(1)}px)) scale(${lerp(0.94, 1.0, bIn).toFixed(4)})`;

      const rOs = easeOutExpo(invLerp(ev.ramBarsReveal, ev.ramBarsReveal + 0.65, t));
      const rRec = easeOutExpo(invLerp(ev.ramBarsReveal + 0.12, ev.ramBarsReveal + 0.78, t));
      const rSf = easeOutExpo(invLerp(ev.ramBarsReveal + 0.28, ev.ramBarsReveal + 0.92, t));
      const maxRam = Math.max(rm.openscreen, rm.recordly, rm.screenfast, 1);
      ramOsBar.style.width = `${(rm.openscreen / maxRam * 100 * rOs).toFixed(2)}%`;
      ramRecBar.style.width = `${(rm.recordly / maxRam * 100 * rRec).toFixed(2)}%`;
      ramSfBar.style.width = `${(Math.max(4.0, rm.screenfast / maxRam * 100) * rSf).toFixed(2)}%`;
      ramOsVal.textContent = Math.round(rm.openscreen * rOs);
      ramRecVal.textContent = Math.round(rm.recordly * rRec);
      ramSfVal.textContent = Math.round(rm.screenfast * rSf);

      const spot = smooth(invLerp(ev.ramLaserHit, ev.ramLaserHit + 0.22, t));
      ramRowOs.style.opacity = lerp(1.0, 0.38, spot).toFixed(4);
      ramRowRec.style.opacity = lerp(1.0, 0.38, spot).toFixed(4);
      ramRowSf.style.transform = `scale(${lerp(1.0, 1.03, spot).toFixed(4)})`;
      // Clean sleek laser glint sweep across ScreenFast bar (NO horizontal lightning!)
      const sweepP = invLerp(ev.ramLaserHit - 0.08, ev.ramLaserHit + 0.45, t);
      ramLaser.style.left = `${lerp(-200, 1280, sweepP).toFixed(1)}px`;
    }

    // 5. ACCELERATING 8-FEATURE MONTAGE — EXCLUSIVE HOME OF HORIZONTAL RED LIGHTNING!
    const opFeat = band(t, ev.featRecord - 0.10, ev.dotZoomStart + 0.08, 0.14, 0.10);
    setScene(sFeat, opFeat);
    if (opFeat > 0.002) {
      featureCuts.forEach((fc, idx) => {
        const dt = t - fc;
        if (dt >= 0 && dt < 0.16) {
          const a = (1 - dt / 0.16) * 0.90, yL = idx % 2 === 0 ? 480 : 540;
          fx.drawBolt(160, yL + (idx % 2 ? 38 : -38), 1760, yL + (idx % 2 ? -38 : 38), 1900 + idx * 97 + Math.floor(dt * 40), a, 0.85, 58);
        }
      });

      ovRecord.style.opacity = '0'; ovPhone.style.opacity = '0'; ovYoutube.style.opacity = '0';
      ovCamTrans.style.opacity = '0'; ovKeys.style.opacity = '0'; ovCaptions.style.opacity = '0'; ovExport.style.opacity = '0';
      featCursor.style.opacity = '0'; featWorld.style.transform = ''; featImg.style.transform = '';
      featImg.style.filter = 'contrast(1.09) saturate(0.80) brightness(1.12)';
      featCard.style.opacity = '1'; featCard.style.borderRadius = '22px';
      featCard.style.transform = 'perspective(1600px) rotateX(2deg) rotateY(-2deg) scale(1)';
      exportTop.style.opacity = '1'; exportTrack.style.transform = 'scaleX(1)';

      if (t < ev.featZoom) {
        // 1. RECORD (1.45s)
        setFeatImage(fm.record); featTitle.textContent = 'Record.'; ovRecord.style.opacity = '1';
        recWaves.forEach((bar, i) => { bar.style.height = `${(18 + Math.abs(Math.sin(t * 14 + i * 0.9)) * 46).toFixed(1)}px`; });
      } else if (t < ev.featPhone) {
        // 2. AUTO-ZOOM (1.25s)
        setFeatImage(fm.autoZoom); featTitle.textContent = 'Auto-zoom.';
        const lt = t - ev.featZoom, clickT = ev.zoomClick - ev.featZoom;
        const targetX = 560, targetY = 305, mp = easeInOutCubic(clamp(lt / clickT));
        const mx = lerp(240, targetX, mp), my = lerp(190, targetY, mp);
        const camZ = lerp(1.0, 2.05, easeInOutCubic(clamp((lt - clickT) / 0.52)));
        const vw = 1280, vh = 720;
        const tx = clamp(vw * 0.5 - targetX * camZ, vw - vw * camZ, 0), ty = clamp(vh * 0.5 - targetY * camZ, vh - vh * camZ, 0);
        featWorld.style.transform = `translate(${tx.toFixed(2)}px, ${ty.toFixed(2)}px) scale(${camZ.toFixed(4)})`;
        const cx = clamp(mx * camZ + tx, 20, vw - 20), cy = clamp(my * camZ + ty, 20, vh - 20);
        featCursor.style.opacity = '1'; featCursor.style.transform = `translate(${cx.toFixed(1)}px, ${cy.toFixed(1)}px)`;
        if (t >= ev.zoomClick && t < ev.zoomClick + 0.45) {
          const p = (t - ev.zoomClick) / 0.45;
          fx.drawShockRing(320 + cx, 138 + cy, 10 + (1 - Math.pow(1 - p, 3)) * 96, 2.6 * (1 - p), (1 - p) * 0.85);
        }
      } else if (t < ev.featYouTube) {
        // 3. PHONE LAN CAMERA (1.10s)
        setFeatImage(fm.phoneLan); featTitle.textContent = 'Phone LAN camera.'; ovPhone.style.opacity = '1';
        const u = ((t - ev.featPhone) * 2.2) % 1;
        lanPulseDot.setAttribute('cx', lerp(30, 190, u).toFixed(1));
        lanPulseDot.setAttribute('cy', (lerp(150, 120, u) - Math.sin(u * Math.PI) * 52).toFixed(1));
      } else if (t < ev.featCamTrans) {
        // 4. IMPORT FROM YOUTUBE (0.98s)
        setFeatImage(fm.youtube); featTitle.textContent = 'Import from YouTube.';
        featImg.style.filter = 'blur(8px) brightness(0.32)';
        ovYoutube.style.opacity = '1';
        const lt = t - ev.featYouTube;
        const chars = Math.min(ytSample.length, Math.floor((lt / 0.46) * ytSample.length));
        ytUrlText.textContent = ytSample.slice(0, chars);
        const snap = easeOutBack(invLerp(0.46, 0.72, lt));
        ytClipCard.style.opacity = clamp(snap).toFixed(4);
        ytClipCard.style.transform = `translateY(${lerp(28, 0, clamp(snap)).toFixed(1)}px) scale(${lerp(0.88, 1.0, clamp(snap)).toFixed(3)})`;
      } else if (t < ev.featKeys) {
        // 5. CAM TRANSITIONS (0.88s — smooth fullscreen webcam <-> circular corner PIP morph!)
        setFeatImage(fm.camTrans); featTitle.textContent = 'Cam transitions.';
        ovCamTrans.style.opacity = '1';
        const lt = t - ev.featCamTrans;
        const m = easeInOutCubic(clamp(lt / 0.54)); // 0 = fullscreen -> 1 = circular corner PIP!
        camMorphBox.style.left = `${lerp(0, 990, m).toFixed(1)}px`;
        camMorphBox.style.top = `${lerp(0, 430, m).toFixed(1)}px`;
        camMorphBox.style.width = `${lerp(1280, 232, m).toFixed(1)}px`;
        camMorphBox.style.height = `${lerp(720, 232, m).toFixed(1)}px`;
        camMorphBox.style.borderRadius = `${lerp(22, 116, m).toFixed(1)}px`;
      } else if (t < ev.featCaptions) {
        // 6. KEYSTROKES (0.78s)
        setFeatImage(fm.keystrokes); featTitle.textContent = 'Keystrokes.';
        featImg.style.filter = 'blur(10px) saturate(0.45) brightness(0.36)'; ovKeys.style.opacity = '1';
        const a1 = t < ev.featKeys + 0.42;
        const k1 = easeOutBack(invLerp(ev.featKeys, ev.featKeys + 0.12, t));
        const k2 = easeOutBack(invLerp(ev.featKeys + 0.42, ev.featKeys + 0.54, t));
        kc1.style.opacity = a1 ? clamp(k1).toFixed(4) : '0'; kc1.style.transform = `scale(${lerp(0.84, 1.0, clamp(k1)).toFixed(4)})`;
        kc2.style.opacity = !a1 ? clamp(k2).toFixed(4) : '0'; kc2.style.transform = `scale(${lerp(0.84, 1.0, clamp(k2)).toFixed(4)})`;
      } else if (t < ev.featExport) {
        // 7. LOCAL HEX CAPTIONS (0.72s)
        setFeatImage(fm.captions); featTitle.textContent = 'Local Hex captions.';
        featImg.style.filter = 'blur(10px) saturate(0.45) brightness(0.36)'; ovCaptions.style.opacity = '1';
        const wt = [20.78, 20.92, 21.06, 21.20];
        capWords.forEach((el, i) => {
          el.classList.toggle('active', t >= wt[i]);
          const pop = pulse(t, wt[i], 0.11);
          el.style.transform = `translateY(${(-pop * 10).toFixed(1)}px) scale(${(1 + pop * 0.08).toFixed(4)})`;
        });
      } else {
        // 8. EXPORT (vein bar -> retracts cleanly into dot!)
        featCard.style.opacity = '0'; featTitle.textContent = ''; ovExport.style.opacity = '1';
        const ep = easeInOutCubic(invLerp(ev.featExport, ev.exportComplete, t));
        exportVeinFill.style.width = `${(ep * 100).toFixed(2)}%`;
        exportPctVal.textContent = Math.min(100, Math.round(ep * 100));
        const ret = smooth(invLerp(ev.exportComplete, ev.dotZoomStart, t));
        exportTop.style.opacity = (1 - ret).toFixed(4);
        exportTrack.style.transform = `scaleX(${(1 - ret).toFixed(4)})`;
      }
    }

    // 6. DOT DETACH -> FLOOR SLAM
    const opDot = (t >= ev.exportComplete && t < ev.dotImpact + 0.04) ? 1 : 0;
    setScene(sDot, opDot);
    if (opDot > 0) {
      let x = 1570, y = 556, sc = 1.0, sy = 1.0;
      if (t < ev.dotZoomStart) { x = 1570; y = 556; }
      else if (t < ev.dotFallStart) {
        const p = easeInOutCubic(invLerp(ev.dotZoomStart, ev.dotFallStart, t));
        x = lerp(1570, 960, p); y = lerp(556, 210, p); sc = lerp(1.0, 2.8, p); sy = lerp(1.0, 1.06, p);
      } else {
        const p = easeInCubic(invLerp(ev.dotFallStart, ev.dotImpact, t));
        x = 960; y = lerp(210, 768, p); sc = lerp(2.8, 2.2, p); sy = lerp(1.06, 1.72, p);
      }
      heroDot.style.left = `${x.toFixed(1)}px`; heroDot.style.top = `${y.toFixed(1)}px`;
      heroDot.style.transform = `scale(${sc.toFixed(3)}, ${(sc * sy).toFixed(3)})`;
    }

    // 7. ZERO-G END CARD -> REFINED DARK CRACK BLACKOUT
    const opEnd = (t >= ev.endImpulse && t < ev.endBlack) ? 1 : 0;
    setScene(sEnd, opEnd);
    if (opEnd > 0) {
      const dt = t - ev.endImpulse, crackDt = t - ev.endCrackStart;
      const impulse = easeOutBack(clamp(dt / 0.56)), driftY = Math.sin(dt * 1.45) * 8 - dt * 10;
      const joltX = crackDt > 0 ? Math.sin(frameIdx * 6.5) * 8 * Math.exp(-crackDt / 0.25) : 0;
      const joltY = crackDt > 0 ? Math.cos(frameIdx * 8.1) * 6 * Math.exp(-crackDt / 0.25) : 0;
      endWrap.style.opacity = endCool.toFixed(4);
      endWrap.style.transform = `translate(${joltX.toFixed(1)}px, ${(driftY + joltY).toFixed(1)}px) scale(${(lerp(0.84, 1.0, clamp(impulse)) + dt * 0.012).toFixed(4)})`;
      endLogoWrap.style.transform = `translateY(${lerp(88, 0, clamp(impulse)).toFixed(1)}px) scale(${lerp(0.65, 1.0, clamp(impulse)).toFixed(4)})`;
      endWordmark.style.transform = `translateY(${lerp(40, 0, easeOutQuart(clamp(dt / 0.52))).toFixed(1)}px)`;
      endRule.style.transform = `scaleX(${easeOutExpo(invLerp(0.15, 0.72, dt)).toFixed(4)})`;
      endUrl.style.opacity = smooth(invLerp(0.32, 0.78, dt)).toFixed(4);
      floatEls.forEach((el, idx) => {
        const sp = floatSpecs[idx];
        const rise = (1 - Math.exp(-dt * 1.85)) * (sp.vy * 1.15) - dt * 26;
        el.style.transform = `translate(${(sp.x + sp.vx * (1 - Math.exp(-dt * 1.6)) * 1.8 + Math.sin(dt * 1.1 + idx) * 16).toFixed(1)}px, ${(sp.y + rise).toFixed(1)}px) rotate(${(sp.rot0 + sp.vrot * dt * 0.72).toFixed(1)}deg)`;
        el.style.opacity = (smooth(invLerp(0.0, 0.35, dt)) * sp.alpha * endCool).toFixed(4);
      });
      if (dt < 0.48) { const inten = Math.exp(-dt / 0.14); fx.drawShockRing(960, 768, 24 + dt * 1240, 3.4 * inten, inten * 0.85); }
      if (crackDt > 0) {
        const boltInt = Math.exp(-crackDt / 0.24) * 0.90, sd = 5100 + Math.floor(crackDt * 24);
        if (boltInt > 0.04) {
          fx.drawBolt(960, 520, 120, 80, sd, boltInt, 1.05, 78);
          fx.drawBolt(960, 520, 1800, 120, sd + 11, boltInt, 1.05, 78);
          fx.drawBolt(960, 520, 160, 980, sd + 23, boltInt * 0.82, 0.92, 72);
          fx.drawBolt(960, 520, 1780, 980, sd + 37, boltInt * 0.82, 0.92, 72);
        }
        fx.drawGlassCracks(crackDt, 1 - smooth(invLerp(ev.endDimStart + 0.15, ev.endBlack, t)));
      }
    }

    fadeEl.style.opacity = t >= ev.endDimStart ? smooth(invLerp(ev.endDimStart, ev.endBlack, t)).toFixed(4) : '0';
    return true;
  };

  window.__ready = true; window.__timeline = tl; window.__data = data;
  window.seek(0);
}

init().catch((err) => { window.__initError = err.message || String(err); console.error(err); });
