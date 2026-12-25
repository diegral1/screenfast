import { StudioShader } from './shader.js';
import { FxLayer } from './fx.js';

// Easing & math helpers
const clamp = (v, lo = 0, hi = 1) => Math.max(lo, Math.min(hi, v));
const lerp = (a, b, t) => a + (b - a) * t;
const invLerp = (a, b, v) => clamp((v - a) / (b - a));
const smooth = (t) => { const x = clamp(t); return x * x * (3 - 2 * x); };
const easeOutExpo = (t) => { const x = clamp(t); return x === 1 ? 1 : 1 - Math.pow(2, -10 * x); };
const easeOutQuart = (t) => 1 - Math.pow(1 - clamp(t), 4);
const easeOutBack = (t) => {
  const x = clamp(t);
  const c1 = 1.70158;
  const c3 = c1 + 1;
  return 1 + c3 * Math.pow(x - 1, 3) + c1 * Math.pow(x - 1, 2);
};
const easeInCubic = (t) => { const x = clamp(t); return x * x * x; };
const easeInOutCubic = (t) => {
  const x = clamp(t);
  return x < 0.5 ? 4 * x * x * x : 1 - Math.pow(-2 * x + 2, 3) / 2;
};

// Pulse envelope peaking right at eventTime, decaying exponentially
function pulse(t, eventTime, decay = 0.25) {
  const dt = t - eventTime;
  if (dt < 0 || dt > decay * 5) return 0;
  return Math.exp(-dt / decay);
}

// Sharp 2-frame optical flash envelope
function flash(t, eventTime, dur = 0.09) {
  const dt = t - eventTime;
  if (dt < 0 || dt > dur) return 0;
  return Math.pow(1 - dt / dur, 2.2);
}

// Compute scene visibility envelope with smooth crossfades
function band(t, start, end, fadeIn = 0.22, fadeOut = 0.22) {
  const a = fadeIn > 0 ? smooth(invLerp(start, start + fadeIn, t)) : (t >= start ? 1 : 0);
  const b = fadeOut > 0 ? smooth(invLerp(end, end - fadeOut, t)) : (t <= end ? 1 : 0);
  return clamp(a * b);
}

function setScene(el, op) {
  if (op <= 0.002) {
    el.style.opacity = '0';
    el.style.visibility = 'hidden';
  } else {
    el.style.visibility = 'visible';
    el.style.opacity = op.toFixed(4);
  }
}

// Fit #frame to viewport cleanly for interactive browser preview & --preview scaling
function fitViewport() {
  const frame = document.getElementById('frame');
  const scale = Math.min(window.innerWidth / 1920, window.innerHeight / 1080);
  const tx = (window.innerWidth - 1920 * scale) * 0.5;
  const ty = (window.innerHeight - 1080 * scale) * 0.5;
  frame.style.transform = `translate(${tx}px, ${ty}px) scale(${scale})`;
}
window.addEventListener('resize', fitViewport);
fitViewport();

async function init() {
  const [data, timeline] = await Promise.all([
    fetch('./data.json').then((r) => r.json()),
    fetch('./timeline.json').then((r) => r.json()),
  ]);

  // Wait for fonts & UI images before signaling ready
  await document.fonts.ready;
  const imgs = Array.from(document.querySelectorAll('img'));
  await Promise.all(imgs.map((img) => (
    img.complete && img.naturalWidth > 0
      ? Promise.resolve()
      : new Promise((res) => { img.addEventListener('load', res, { once: true }); img.addEventListener('error', res, { once: true }); })
  )));

  // Populate dynamic data-driven text from data.json (editable without touching code!)
  const sz = data.sizeMb;
  const rm = data.ramMb;
  document.getElementById('os-ver').textContent = sz.openscreenVersion || 'v1.5.0';
  document.getElementById('rec-ver').textContent = sz.recordlyVersion || 'v2.0.0';
  document.getElementById('sf-size-val').textContent = sz.screenfast.toFixed(1);
  document.getElementById('size-caption').textContent = sz.caption || 'Linux x64 binary vs AppImage';
  const sizeRatio = Math.round(sz.openscreen / sz.screenfast);
  document.getElementById('size-ratio').textContent = `${sizeRatio}× smaller than OpenScreen`;

  const ramCaption = rm.showPlaceholderNote ? rm.caption : (rm.captionFinal || rm.caption);
  document.getElementById('ram-caption').textContent = ramCaption;
  const ramRatio = Math.max(2, Math.round(rm.openscreen / rm.screenfast));
  document.getElementById('ram-ratio-badge').textContent = `${ramRatio}× LESS RAM`;

  document.getElementById('export-formats').textContent = `${data.export.preset} · ${data.export.formats}`;
  document.getElementById('end-platforms').textContent = `${data.brand.platforms.toUpperCase()} · FREE & OPEN SOURCE`;
  document.getElementById('end-url').textContent = data.brand.url;

  const gl = new StudioShader(document.getElementById('gl-canvas'));
  const fx = new FxLayer(document.getElementById('fx-canvas'));

  // DOM handles
  const ev = timeline.events;
  const beatSec = timeline.beatSec;

  const horizon = document.getElementById('horizon-line');
  const flashEl = document.getElementById('flash-overlay');
  const fadeEl = document.getElementById('fade-overlay');

  const sHook = document.getElementById('s-hook');
  const hookFrame = document.getElementById('hook-frame');
  const hookTitle = document.getElementById('hook-title');
  const hookRecTime = document.getElementById('hook-rec-time');

  const sUi = document.getElementById('s-ui');
  const uiCard = document.getElementById('ui-card');
  const uiImgB = document.getElementById('ui-img-b');
  const uiPlayhead = document.getElementById('ui-playhead');
  const uiSheen = document.querySelector('.ui-sheen');
  const uiW1 = document.getElementById('ui-word-1');
  const uiW2 = document.getElementById('ui-word-2');
  const uiW3 = document.getElementById('ui-word-3');
  const uiMeta = document.getElementById('ui-meta');

  const sSize = document.getElementById('s-size');
  const sizeHeader = document.getElementById('size-header');
  const monolithsWrap = document.getElementById('monoliths');
  const monoOsCol = document.getElementById('mono-os-col');
  const monoRecCol = document.getElementById('mono-rec-col');
  const monoOs = document.getElementById('mono-os');
  const monoRec = document.getElementById('mono-rec');
  const osSizeVal = document.getElementById('os-size-val');
  const recSizeVal = document.getElementById('rec-size-val');
  const cubeStage = document.getElementById('cube-stage');
  const heroCube = document.getElementById('hero-cube');
  const cubeReadout = document.getElementById('cube-readout');

  const sRam = document.getElementById('s-ram');
  const ramOsVal = document.getElementById('ram-os-val');
  const ramRecVal = document.getElementById('ram-rec-val');
  const ramSfVal = document.getElementById('ram-sf-val');
  const ramOsBar = document.getElementById('ram-os-bar');
  const ramRecBar = document.getElementById('ram-rec-bar');
  const ramSfBar = document.getElementById('ram-sf-bar');
  const ramBadge = document.getElementById('ram-ratio-badge');
  const ramRowOs = document.getElementById('ram-row-os');
  const ramRowRec = document.getElementById('ram-row-rec');
  const ramRowSf = document.getElementById('ram-row-sf');

  const sZoom = document.getElementById('s-zoom');
  const zoomWorld = document.getElementById('zoom-world');
  const zoomCursor = document.getElementById('zoom-cursor');
  const zoomLabel = document.getElementById('zoom-label');
  const zt1 = document.getElementById('zt-1');
  const zt2 = document.getElementById('zt-2');
  const zt3 = document.getElementById('zt-3');

  const sKeys = document.getElementById('s-keys');
  const keysGroup = document.getElementById('keys-group');
  const kc1 = document.getElementById('kc-1');
  const kc2 = document.getElementById('kc-2');
  const kc3 = document.getElementById('kc-3');
  const captionsGroup = document.getElementById('captions-group');
  const capWords = [0, 1, 2, 3].map((i) => document.getElementById(`cw-${i}`));
  const keysLabelText = document.getElementById('keys-label-text');
  const keysLabelSub = document.getElementById('keys-label-sub');

  const sExport = document.getElementById('s-export');
  const looksStage = document.getElementById('looks-stage');
  const looksCard = document.getElementById('looks-card');
  const looksChrome = document.getElementById('looks-chrome');
  const looksBackdrop = document.getElementById('looks-backdrop');
  const looksTag = document.getElementById('looks-tag');
  const exportStage = document.getElementById('export-stage');
  const exportVeinFill = document.getElementById('export-vein-fill');
  const exportPctVal = document.getElementById('export-pct-val');
  const exportStatus = document.getElementById('export-status');

  const sEnd = document.getElementById('s-end');
  const endWrap = document.getElementById('end-wrap');
  const endLogoWrap = document.getElementById('end-logo-wrap');
  const endWordmark = document.getElementById('end-wordmark');
  const endRule = document.getElementById('end-rule');
  const endPlatforms = document.getElementById('end-platforms');
  const endUrl = document.getElementById('end-url');

  // Auto-zoom click targets in normalized viewport image coords (1380 x 776)
  // Carefully aimed at the code/terminal/zoom pill inside editor-native.png!
  const zoomTargets = [
    { x: 560, y: 295, zoom: 1.85 }, // line of code in editor
    { x: 760, y: 495, zoom: 2.05 }, // terminal PASS lines
    { x: 650, y: 635, zoom: 1.75 }, // timeline zoom pills
  ];
  const cursorPathAt = (lt) => {
    // Smooth deterministic spline through 4 waypoints across 0..3.33s
    const p0 = [220, 170];
    const p1 = [zoomTargets[0].x, zoomTargets[0].y];
    const p2 = [zoomTargets[1].x, zoomTargets[1].y];
    const p3 = [zoomTargets[2].x, zoomTargets[2].y];
    if (lt < 0.8333) {
      const k = easeInOutCubic(lt / 0.8333);
      return [lerp(p0[0], p1[0], k), lerp(p0[1], p1[1], k) - Math.sin(k * Math.PI) * 40];
    } else if (lt < 1.6667) {
      const k = easeInOutCubic((lt - 0.8333) / 0.8333);
      return [lerp(p1[0], p2[0], k) + Math.sin(k * Math.PI) * 65, lerp(p1[1], p2[1], k)];
    } else if (lt < 2.5) {
      const k = easeInOutCubic((lt - 1.6667) / 0.8333);
      return [lerp(p2[0], p3[0], k) - Math.sin(k * Math.PI) * 48, lerp(p2[1], p3[1], k)];
    } else {
      const k = easeOutQuart((lt - 2.5) / 0.8333);
      return [lerp(p3[0], 690, k), lerp(p3[1], 388, k)];
    }
  };

  // Master deterministic seek function (t in [0, 30.0])
  window.seek = function (rawT) {
    const t = clamp(rawT, 0, timeline.durationSec);
    const frameIdx = Math.round(t * timeline.fps);

    // Beat clock pulse (active heavily after drop hit at 3.3333s until implode at 25.0s)
    const beatPhase = ((t % beatSec) + beatSec) % beatSec;
    const beatEnv = (t >= 3.3333 && t < 25.0)
      ? Math.exp(-beatPhase / 0.13) * (t >= 8.85 && t < 9.15 ? 0.05 : 1.0)
      : (t < 3.3333 ? Math.exp(-beatPhase / 0.22) * 0.25 : 0.1);

    // Optical flashes synced to major lightning/drop events
    const flashSum = clamp(
      flash(t, ev.dropImpact, 0.12) * 0.82 +
      flash(t, ev.titleFlash, 0.11) * 0.45 +
      flash(t, ev.uiDropHit, 0.14) * 0.72 +
      flash(t, ev.towerThunderShatter, 0.16) * 0.96 +
      flash(t, ev.ramSlashHit, 0.09) * 0.35 +
      flash(t, ev.exportComplete, 0.14) * 0.78 +
      flash(t, ev.finalThunder, 0.18) * 0.92,
      0, 1
    );
    flashEl.style.opacity = (flashSum * 0.85).toFixed(4);

    // Global chromatic aberration & shockwave impulses
    const chroma = clamp(
      pulse(t, ev.dropImpact, 0.16) * 0.9 +
      pulse(t, ev.uiDropHit, 0.14) * 0.65 +
      pulse(t, ev.towerThunderShatter, 0.22) * 1.0 +
      pulse(t, ev.ramSlashHit, 0.14) * 0.45 +
      pulse(t, ev.exportComplete, 0.16) * 0.65 +
      pulse(t, ev.finalThunder, 0.24) * 0.95,
      0, 1
    );

    let shockAmt = 0;
    let shockRad = 0.2;
    if (t >= ev.towerThunderShatter && t < ev.towerThunderShatter + 0.65) {
      const p = (t - ev.towerThunderShatter) / 0.65;
      shockAmt = (1 - p) * 0.9;
      shockRad = 0.08 + p * 0.95;
    } else if (t >= ev.finalThunder && t < ev.finalThunder + 0.75) {
      const p = (t - ev.finalThunder) / 0.75;
      shockAmt = (1 - p) * 0.75;
      shockRad = 0.06 + p * 0.98;
    }

    // Raymarched Blood Drop & Obsidian Mirror weights (Opening + Ending Loop)
    let dropWeight = 0;
    let dropY = 2.6;
    let dropStretch = 1.4;
    let dropRadius = 0.24;
    let rippleTime = -1;
    let crownAmp = 0;
    let implode = 0;

    if (t < 3.45) {
      dropWeight = 1 - smooth(invLerp(2.35, 3.35, t));
      if (t < ev.dropImpact) {
        const p = Math.pow(invLerp(0.0, ev.dropImpact, t), 1.85);
        dropY = lerp(1.22, 0.04, p);
        dropStretch = lerp(1.10, 1.65, p);
        dropRadius = lerp(0.20, 0.23, p);
        rippleTime = -1;
        crownAmp = 0;
      } else {
        const rt = t - ev.dropImpact;
        dropY = -0.55; // fully submerged after impact
        dropStretch = 1.0;
        dropRadius = 0.22;
        rippleTime = rt;
        // Dramatic bouncing liquid crown dissolves cleanly before ScreenFast title flash at 1.6667s!
        crownAmp = Math.sin(clamp(rt / 0.38) * Math.PI) * (rt < 0.38 ? 1.15 : 0.0);
      }
    } else if (t >= ev.implodeStart && t < ev.endCardShow + 0.35) {
      // Smooth clean crimson vortex instead of bulbous dark egg during implosion!
      dropWeight = 0;
      rippleTime = -1;
      crownAmp = 0;
      implode = Math.sin(clamp(invLerp(ev.implodeStart, ev.finalThunder, t)) * Math.PI) * 0.95;
    }

    const endHalo = t >= ev.finalThunder ? smooth(invLerp(ev.finalThunder, ev.finalThunder + 0.45, t)) : 0;
    const studioGlow = t >= 3.0 ? 1.0 : smooth(invLerp(1.6, 3.0, t));

    gl.render({
      time: t,
      dropWeight,
      dropY,
      dropStretch,
      dropRadius,
      rippleTime,
      crownAmp,
      studioGlow,
      beatPulse: beatEnv,
      shockAmt,
      shockRad,
      chroma,
      implode,
      endHalo,
      fogShift: Math.sin(t * 0.25),
    });

    // Global horizon line (ties every act into one coherent studio space)
    const horizonOp =
      (t >= 1.7 && t < 24.9) ? (t < 3.3 ? smooth(invLerp(1.7, 2.8, t)) * 0.45 : 0.72) :
      (t >= ev.finalThunder ? smooth(invLerp(ev.finalThunder, ev.finalThunder + 0.4, t)) * 0.52 : 0);
    const horizonScale =
      (t >= 1.7 && t < 24.9) ? easeOutExpo(invLerp(1.7, 3.1, t)) :
      (t >= ev.finalThunder ? easeOutExpo(invLerp(ev.finalThunder, ev.finalThunder + 0.55, t)) : 0);
    horizon.style.opacity = horizonOp.toFixed(4);
    horizon.style.top = (t >= ev.finalThunder ? 758 : 832) + 'px';
    horizon.style.transform = `translateX(-50%) scaleX(${horizonScale.toFixed(4)})`;

    // Clear FX Canvas2D layer
    fx.clear();
    const emberSurge = clamp(
      pulse(t, ev.dropImpact, 0.4) * 1.4 +
      pulse(t, ev.uiDropHit, 0.35) +
      pulse(t, ev.towerThunderShatter, 0.6) * 2.2 +
      pulse(t, ev.finalThunder, 0.7) * 1.8,
      0, 2.5
    );
    fx.drawEmbers(t, emberSurge, t < 0.4 ? t / 0.4 : 0.9);

    // -----------------------------------------------------------------------
    // Scene 1: Hook (0.00 - 3.33s)
    // -----------------------------------------------------------------------
    const opHook = band(t, 0.0, 3.55, 0.01, 0.35);
    setScene(sHook, opHook);
    if (opHook > 0.002) {
      // Lightning erupts at dropImpact (1.25s) and traces frame
      if (t >= ev.dropImpact && t < ev.dropImpact + 0.55) {
        const lp = 1 - (t - ev.dropImpact) / 0.55;
        const flicker = 0.72 + 0.28 * Math.sin(frameIdx * 1.9);
        const seedBase = 100 + Math.floor((t - ev.dropImpact) * 24);
        fx.drawBolt(960, 595, 220, 120, seedBase, lp * flicker, 1.15, 95);
        fx.drawBolt(960, 595, 1700, 110, seedBase + 17, lp * flicker, 1.15, 95);
        fx.drawBolt(960, 595, 340, 920, seedBase + 31, lp * 0.85, 0.8, 70);
        fx.drawBolt(960, 595, 1580, 930, seedBase + 47, lp * 0.85, 0.8, 70);
        fx.drawShockRing(960, 595, 40 + (1 - lp) * 620, 2.6 * lp, lp * 0.7);
      }

      // Rounded screen frame ignites & smoothly expands toward real UI size on transition
      const fIn = easeOutExpo(invLerp(ev.frameDrawStart, ev.frameDrawStart + 0.55, t));
      const fMorph = easeInOutCubic(invLerp(3.0, 3.45, t));
      hookFrame.style.opacity = clamp(fIn * (1 - smooth(invLerp(3.22, 3.55, t)))).toFixed(4);
      const fScale = lerp(0.84, 1.0, fIn) * lerp(1.0, 1.12, fMorph);
      hookFrame.style.transform = `translate(-50%, -50%) scale(${fScale.toFixed(4)})`;
      const secs = Math.floor(Math.max(0, t - ev.frameDrawStart));
      const frames = Math.floor(((Math.max(0, t - ev.frameDrawStart)) % 1) * 60);
      hookRecTime.textContent = `00:00:${String(secs).padStart(2, '0')}:${String(frames).padStart(2, '0')}`;

      // Hero serif ScreenFast flash at titleFlash (1.6667s)
      const tIn = easeOutQuart(invLerp(ev.titleFlash, ev.titleFlash + 0.28, t));
      const tOut = 1 - smooth(invLerp(2.85, 3.25, t));
      hookTitle.style.opacity = (tIn * tOut).toFixed(4);
      const tScale = lerp(1.16, 1.0, tIn) * lerp(1.0, 0.94, 1 - tOut);
      hookTitle.style.transform = `translate(-50%, -50%) scale(${tScale.toFixed(4)})`;
      hookTitle.style.letterSpacing = `${lerp(0.08, -0.02, tIn).toFixed(4)}em`;
    }

    // -----------------------------------------------------------------------
    // Scene 2: Real ScreenFast UI Morph Reveal (3.33 - 6.67s)
    // -----------------------------------------------------------------------
    const opUi = band(t, 3.18, 6.85, 0.28, 0.35);
    setScene(sUi, opUi);
    if (opUi > 0.002) {
      const lt = t - 3.3333;
      const enter = easeOutExpo(invLerp(3.18, 3.85, t));
      const exit = smooth(invLerp(6.3, 6.85, t));
      const tiltX = lerp(18, 5, enter) + Math.sin(t * 0.9) * 1.4 + exit * 22;
      const tiltY = lerp(-10, -3.5, enter) + (t >= ev.uiCut2 ? lerp(0, 7, easeOutQuart(invLerp(ev.uiCut2, ev.uiCut2 + 0.6, t))) : 0);
      const zScale = lerp(0.88, 1.0, enter) * lerp(1.0, 0.72, exit);
      const ty = lerp(64, 18, enter) + lerp(0, -140, exit);
      uiCard.style.transform = `translateY(${ty.toFixed(1)}px) scale(${zScale.toFixed(4)}) rotateX(${tiltX.toFixed(2)}deg) rotateY(${tiltY.toFixed(2)}deg)`;

      // Crossfade editor-native -> editor-04 at uiCut2 (5.0s)
      const swap = smooth(invLerp(ev.uiCut2 - 0.12, ev.uiCut2 + 0.22, t));
      uiImgB.style.opacity = swap.toFixed(4);
      // Light sheen sweep across the bezel
      const sheenX = lerp(-110, 140, clamp((lt + 0.1) / 2.2));
      uiSheen.style.transform = `translateX(${sheenX.toFixed(1)}%)`;
      // Animated crimson timeline playhead sweeping
      const phLeft = lerp(14, 78, clamp(lt / 3.2));
      uiPlayhead.style.left = `${phLeft.toFixed(2)}%`;

      // Quick rhythmic 3-word reveal: Record. Edit. Ship.
      const w1 = easeOutBack(invLerp(3.55, 3.85, t));
      const w2 = easeOutBack(invLerp(4.25, 4.55, t));
      const w3 = easeOutBack(invLerp(5.0, 5.32, t));
      uiW1.style.opacity = clamp(w1).toFixed(4);
      uiW1.style.transform = `translateY(${lerp(22, 0, clamp(w1)).toFixed(1)}px)`;
      uiW2.style.opacity = clamp(w2).toFixed(4);
      uiW2.style.transform = `translateY(${lerp(22, 0, clamp(w2)).toFixed(1)}px)`;
      uiW3.style.opacity = clamp(w3).toFixed(4);
      uiW3.style.transform = `translateY(${lerp(22, 0, clamp(w3)).toFixed(1)}px)`;
      uiMeta.style.opacity = smooth(invLerp(3.6, 4.1, t)).toFixed(4);
    }

    // -----------------------------------------------------------------------
    // Scene 3: Binary Size Monoliths -> Shatter -> 2.8 MB Cube (6.67 - 11.67s)
    // -----------------------------------------------------------------------
    const opSize = band(t, 6.5, 11.88, 0.28, 0.30);
    setScene(sSize, opSize);
    if (opSize > 0.002) {
      const headerHide = (t >= ev.towerThunderShatter - 0.04 && t < ev.cubeLand - 0.1) ? 0 : 1;
      sizeHeader.style.opacity = (smooth(invLerp(6.55, 6.95, t)) * (1 - smooth(invLerp(11.35, 11.75, t))) * headerHide).toFixed(4);

      // Monoliths rise sharply and lock in full values before thunder strike at 8.3333s!
      const osRise = easeOutExpo(invLerp(ev.towerOpenScreen, ev.towerOpenScreen + 0.52, t));
      const recRise = easeOutExpo(invLerp(ev.towerRecordly - 0.22, ev.towerRecordly + 0.28, t));
      const maxH = 480;
      const osH = maxH * osRise;
      const recH = maxH * (sz.recordly / sz.openscreen) * recRise;

      monoOs.style.height = `${osH.toFixed(1)}px`;
      monoRec.style.height = `${recH.toFixed(1)}px`;
      osSizeVal.textContent = (sz.openscreen * osRise).toFixed(1);
      recSizeVal.textContent = (sz.recordly * recRise).toFixed(1);

      const shattered = t >= ev.towerThunderShatter;
      monoOsCol.style.opacity = shattered ? '0' : smooth(invLerp(6.55, 6.8, t)).toFixed(4);
      monoRecCol.style.opacity = shattered ? '0' : smooth(invLerp(ev.towerRecordly - 0.28, ev.towerRecordly - 0.05, t)).toFixed(4);
      monolithsWrap.style.opacity = shattered ? '0' : '1';

      // Colossal lightning strike vaporizes monoliths at 8.3333s!
      if (t >= ev.towerThunderShatter && t < ev.towerThunderShatter + 0.55) {
        const dt = t - ev.towerThunderShatter;
        const intensity = Math.exp(-dt / 0.16);
        const seed = 500 + Math.floor(dt * 30);
        fx.drawBolt(960, -40, 960, 560, seed, intensity * 1.1, 1.55, 105);
        fx.drawBolt(960, 260, 715, 580, seed + 13, intensity, 1.25, 72);
        fx.drawBolt(960, 260, 1205, 620, seed + 29, intensity, 1.25, 72);
        fx.drawShockRing(960, 620, 40 + (dt / 0.55) * 920, 4 * intensity, intensity * 0.85);
      }

      // Polygonal glass shards explode from monolith footprints
      if (t >= ev.towerThunderShatter) {
        fx.drawShards(t - ev.towerThunderShatter);
      }

      // Surviving tiny glowing 2.8 MB hero cube!
      const cubeIn = easeOutBack(invLerp(ev.cubeLand - 0.35, ev.cubeLand + 0.3, t));
      const cubeExit = smooth(invLerp(11.35, 11.82, t));
      cubeStage.style.opacity = (t >= ev.towerThunderShatter + 0.1 ? clamp(cubeIn) * (1 - cubeExit) : 0).toFixed(4);
      const rotY = 38 + (t - ev.cubeLand) * 52;
      const bob = Math.sin(t * 2.8) * 6;
      const cScale = lerp(0.1, 1.0, clamp(cubeIn)) * lerp(1.0, 1.15, pulse(t, ev.cubePulse, 0.25)) * lerp(1.0, 0.4, cubeExit);
      heroCube.style.transform = `translateY(${bob.toFixed(1)}px) scale(${cScale.toFixed(4)}) rotateX(-24deg) rotateY(${rotY.toFixed(2)}deg)`;
      const readIn = easeOutQuart(invLerp(ev.cubeLand - 0.15, ev.cubeLand + 0.38, t));
      cubeReadout.style.opacity = clamp(readIn * (1 - cubeExit)).toFixed(4);
      cubeReadout.style.transform = `translateY(${lerp(28, 0, readIn).toFixed(1)}px)`;
    }

    // -----------------------------------------------------------------------
    // Scene 4: RAM Comparison Bars (11.67 - 15.00s) — driven by data.json.ramMb
    // -----------------------------------------------------------------------
    const opRam = band(t, 11.48, 15.18, 0.28, 0.28);
    setScene(sRam, opRam);
    if (opRam > 0.002) {
      const rOs = easeOutExpo(invLerp(11.75, 12.65, t));
      const rRec = easeOutExpo(invLerp(11.95, 12.85, t));
      const rSf = easeOutExpo(invLerp(12.25, 13.35, t));

      const maxRam = Math.max(rm.openscreen, rm.recordly, rm.screenfast, 1);
      ramOsBar.style.width = `${(rm.openscreen / maxRam * 100 * rOs).toFixed(2)}%`;
      ramRecBar.style.width = `${(rm.recordly / maxRam * 100 * rRec).toFixed(2)}%`;
      // Tiny visually crisp floor so 38 MB still looks like a lethal glowing crimson needle
      const sfPct = Math.max(3.6, rm.screenfast / maxRam * 100);
      ramSfBar.style.width = `${(sfPct * rSf).toFixed(2)}%`;

      ramOsVal.textContent = Math.round(rm.openscreen * rOs);
      ramRecVal.textContent = Math.round(rm.recordly * rRec);
      ramSfVal.textContent = Math.round(rm.screenfast * rSf);

      // Dim competitors slightly after ramSlashHit (13.3333s) to spotlight ScreenFast!
      const spot = smooth(invLerp(ev.ramSlashHit, ev.ramSlashHit + 0.3, t));
      ramRowOs.style.opacity = lerp(1.0, 0.42, spot).toFixed(4);
      ramRowRec.style.opacity = lerp(1.0, 0.42, spot).toFixed(4);
      ramRowSf.style.transform = `scale(${lerp(1.0, 1.03, spot).toFixed(4)})`;
      ramBadge.style.opacity = easeOutQuart(invLerp(ev.ramSlashHit, ev.ramSlashHit + 0.35, t)).toFixed(4);

      if (t >= ev.ramSlashHit && t < ev.ramSlashHit + 0.36) {
        const dt = t - ev.ramSlashHit;
        const intensity = 1 - dt / 0.36;
        fx.drawBolt(340, 742, 1580, 742, 820 + Math.floor(dt * 30), intensity * 0.9, 0.72, 24);
      }
    }

    // -----------------------------------------------------------------------
    // Scene 5: Auto-Zoom & Red Lightning Cursor Trail (15.00 - 18.33s)
    // -----------------------------------------------------------------------
    const opZoom = band(t, 14.88, 18.5, 0.25, 0.26);
    setScene(sZoom, opZoom);
    if (opZoom > 0.002) {
      const lt = t - ev.zoomStart;
      const vw = 1380;
      const vh = 776;
      const cur = cursorPathAt(lt);

      // Camera spring-zoom toward active click cluster
      let camZoom = 1.0;
      let fxX = vw * 0.5;
      let fxY = vh * 0.5;

      const c1 = ev.zoomClick1 - ev.zoomStart;
      const c2 = ev.zoomClick2 - ev.zoomStart;
      const c3 = ev.zoomClick3 - ev.zoomStart;
      if (lt >= c1 && lt < c2) {
        const k = easeOutBack(invLerp(c1, c1 + 0.42, lt));
        camZoom = lerp(1.0, zoomTargets[0].zoom, clamp(k, 0, 1.08));
        fxX = lerp(vw * 0.5, zoomTargets[0].x, clamp(k));
        fxY = lerp(vh * 0.5, zoomTargets[0].y, clamp(k));
      } else if (lt >= c2 && lt < c3) {
        const k = easeOutBack(invLerp(c2, c2 + 0.42, lt));
        camZoom = lerp(zoomTargets[0].zoom, zoomTargets[1].zoom, clamp(k, 0, 1.08));
        fxX = lerp(zoomTargets[0].x, zoomTargets[1].x, clamp(k));
        fxY = lerp(zoomTargets[0].y, zoomTargets[1].y, clamp(k));
      } else if (lt >= c3) {
        const k = easeOutBack(invLerp(c3, c3 + 0.42, lt));
        const back = easeInOutCubic(invLerp(2.75, 3.3, lt));
        camZoom = lerp(lerp(zoomTargets[1].zoom, zoomTargets[2].zoom, clamp(k, 0, 1.08)), 1.0, back);
        fxX = lerp(lerp(zoomTargets[1].x, zoomTargets[2].x, clamp(k)), vw * 0.5, back);
        fxY = lerp(lerp(zoomTargets[1].y, zoomTargets[2].y, clamp(k)), vh * 0.5, back);
      }

      // Clamp world translation so edges stay filled cleanly
      let tx = vw * 0.5 - fxX * camZoom;
      let ty = vh * 0.5 - fxY * camZoom;
      tx = clamp(tx, vw - vw * camZoom, 0);
      ty = clamp(ty, vh - vh * camZoom, 0);
      zoomWorld.style.transform = `translate(${tx.toFixed(2)}px, ${ty.toFixed(2)}px) scale(${camZoom.toFixed(4)})`;

      // Cursor screen coordinates relative to viewport box (centered at 960, 507)
      const vpLeft = (1920 - vw) * 0.5;
      const vpTop = 1080 * 0.47 - vh * 0.5;
      const curViewX = clamp(cur[0] * camZoom + tx, 30, vw - 30);
      const curViewY = clamp(cur[1] * camZoom + ty, 30, vh - 30);
      zoomCursor.style.transform = `translate(${curViewX.toFixed(1)}px, ${curViewY.toFixed(1)}px)`;

      // Target glow rings inside world space
      [zt1, zt2, zt3].forEach((el, idx) => {
        const target = zoomTargets[idx];
        const ct = [ev.zoomClick1, ev.zoomClick2, ev.zoomClick3][idx];
        const a = pulse(t, ct, 0.25);
        el.style.left = `${target.x}px`;
        el.style.top = `${target.y}px`;
        el.style.opacity = (a * 0.9).toFixed(4);
        el.style.transform = `scale(${lerp(0.6, 1.5, 1 - a).toFixed(3)})`;
      });

      // Draw blazing red lightning trail in FX Canvas2D space!
      const trail = [];
      for (let i = 16; i >= 0; i--) {
        const pt = cursorPathAt(Math.max(0, lt - i * 0.022));
        const sx = vpLeft + clamp(pt[0] * camZoom + tx, 0, vw);
        const sy = vpTop + clamp(pt[1] * camZoom + ty, 0, vh);
        trail.push([sx, sy]);
      }
      fx.drawCursorTrail(trail, 1500 + frameIdx, opZoom);

      // Click shock rings synced to click timestamps
      [ev.zoomClick1, ev.zoomClick2, ev.zoomClick3].forEach((ct, idx) => {
        const tg = zoomTargets[idx];
        const rx = vpLeft + clamp(tg.x * camZoom + tx, 0, vw);
        const ry = vpTop + clamp(tg.y * camZoom + ty, 0, vh);
        fx.drawClickRing(rx, ry, t - ct);
      });

      zoomLabel.style.opacity = smooth(invLerp(15.05, 15.45, t)).toFixed(4);
    }

    // -----------------------------------------------------------------------
    // Scene 6: Keystroke HUD & Local Word-Level Captions (18.33 - 21.67s)
    // -----------------------------------------------------------------------
    const opKeys = band(t, 18.2, 21.82, 0.24, 0.25);
    setScene(sKeys, opKeys);
    if (opKeys > 0.002) {
      const capSwitch = smooth(invLerp(ev.captionsStart - 0.14, ev.captionsStart + 0.16, t));
      keysGroup.style.opacity = (1 - capSwitch).toFixed(4);
      captionsGroup.style.opacity = capSwitch.toFixed(4);

      // Sequential spring-pop keystroke combos
      const animateCombo = (el, start, end) => {
        const inP = easeOutBack(invLerp(start, start + 0.18, t));
        const outP = smooth(invLerp(end - 0.12, end, t));
        const op = t >= start && t <= end ? clamp(inP) * (1 - outP) : 0;
        el.style.opacity = op.toFixed(4);
        el.style.transform = `translateY(${lerp(24, 0, clamp(inP)).toFixed(1)}px) scale(${lerp(0.86, 1.0, clamp(inP)).toFixed(4)})`;
      };
      animateCombo(kc1, 18.36, 18.92);
      animateCombo(kc2, 18.92, 19.34);
      animateCombo(kc3, 19.34, 19.82);

      // Word-level karaoke captions lighting up in crisp rhythm
      const wordTimes = [19.82, 20.16, 20.54, 20.88];
      capWords.forEach((el, idx) => {
        const active = t >= wordTimes[idx];
        el.classList.toggle('active', active);
        const pop = pulse(t, wordTimes[idx], 0.16);
        el.style.transform = `translateY(${(-pop * 10).toFixed(1)}px) scale(${(1 + pop * 0.08).toFixed(4)})`;
      });

      // Subtle dynamic crimson ripple ring behind keycaps as each combo lands
      [18.36, 18.92, 19.34].forEach((kt) => {
        const dt = t - kt;
        if (dt >= 0 && dt < 0.45) {
          fx.drawShockRing(960, 496, 65 + (dt / 0.45) * 320, 2.2 * (1 - dt / 0.45), (1 - dt / 0.45) * 0.52);
        }
      });

      // Dynamic label swap from Keystrokes -> Local captions
      if (t < ev.captionsStart) {
        keysLabelText.textContent = 'Keystrokes.';
        keysLabelSub.textContent = 'AUTOMATIC INPUT OVERLAY';
      } else {
        keysLabelText.textContent = 'Local captions.';
        keysLabelSub.textContent = 'WORD-LEVEL KARAOKE · ON DEVICE';
      }
    }

    // -----------------------------------------------------------------------
    // Scene 7: Rapid Look Morphs -> Vein-Like 60 fps Export Bar (21.67 - 25.00s)
    // -----------------------------------------------------------------------
    const opExp = band(t, 21.52, 25.2, 0.22, 0.22);
    setScene(sExport, opExp);
    if (opExp > 0.002) {
      const toExport = smooth(invLerp(ev.exportStart - 0.18, ev.exportStart + 0.16, t));
      looksStage.style.opacity = (1 - toExport).toFixed(4);
      exportStage.style.opacity = toExport.toFixed(4);

      // Three crisp beat-synced looks morphing smoothly inside looksCard
      let radius = 24;
      let rotX = 2;
      let rotY = -5;
      let chromeOp = 0;
      let tag = 'ROUNDED FRAME';
      let bg = 'radial-gradient(ellipse at 30% 25%, rgba(224,20,30,0.42) 0%, rgba(42,4,8,0.68) 55%, rgba(4,1,2,0.95) 100%)';
      if (t >= ev.looksMorph2 && t < ev.looksMorph3) {
        radius = 12; rotX = 8; rotY = 6; chromeOp = 1; tag = 'BROWSER MOCKUP';
        bg = 'radial-gradient(ellipse at 70% 30%, rgba(255,35,50,0.44) 0%, rgba(24,3,6,0.82) 60%, rgba(2,0,1,0.98) 100%)';
      } else if (t >= ev.looksMorph3) {
        radius = 44; rotX = 0; rotY = 0; chromeOp = 0; tag = '3D STUDIO STAGE';
        bg = 'radial-gradient(ellipse at 50% 50%, rgba(224,20,30,0.52) 0%, rgba(16,2,4,0.86) 62%, rgba(0,0,0,1) 100%)';
      }
      looksCard.style.borderRadius = `${radius}px`;
      looksCard.style.transform = `perspective(1600px) rotateX(${rotX}deg) rotateY(${rotY}deg) scale(${lerp(1.0, 0.9, toExport).toFixed(3)})`;
      looksChrome.style.opacity = chromeOp;
      const looksImg = looksCard.querySelector('img');
      if (looksImg) looksImg.style.transform = chromeOp > 0.5 ? 'translateY(36px)' : 'translateY(0px)';
      looksBackdrop.style.background = bg;
      looksTag.textContent = tag;

      // Tiny crisp lightning flicker between look morphs
      [ev.looksMorph2, ev.looksMorph3].forEach((mt) => {
        if (t >= mt && t < mt + 0.14) {
          fx.drawBolt(320, 480, 1600, 480, 2200 + Math.floor(mt * 100), (1 - (t - mt) / 0.14) * 0.72, 0.55, 42);
        }
      });

      // Vein-like export progress racing 0 -> 100%
      const ep = easeInOutCubic(invLerp(ev.exportStart, ev.exportComplete, t));
      const pct = Math.min(100, Math.round(ep * 100));
      exportVeinFill.style.width = `${(ep * 100).toFixed(2)}%`;
      exportPctVal.textContent = pct;
      exportStatus.textContent = t >= ev.exportComplete ? 'COMPLETE · SAVED LOCALLY' : 'RENDERING · 60 FPS';
      if (t >= ev.exportComplete && t < ev.exportComplete + 0.35) {
        const dt = t - ev.exportComplete;
        // Centered right on the glowing head of the vein progress bar (x=1570, y=586)
        fx.drawShockRing(1570, 586, 18 + dt * 520, 2.8 * (1 - dt / 0.35), (1 - dt / 0.35) * 0.82);
      }
    }

    // -----------------------------------------------------------------------
    // Scene 8: Implosion -> Final Thunder -> End Card (25.00 - 30.00s)
    // -----------------------------------------------------------------------
    if (t >= ev.implodeStart && t < ev.finalThunder) {
      const impP = invLerp(ev.implodeStart, ev.finalThunder, t);
      fx.drawImplosion(impP);
    }

    const opEnd = t >= ev.finalThunder ? smooth(invLerp(ev.finalThunder, ev.finalThunder + 0.25, t)) : 0;
    setScene(sEnd, opEnd);
    if (opEnd > 0.002) {
      const dt = t - ev.finalThunder;
      if (dt < 0.6) {
        const intensity = Math.exp(-dt / 0.18);
        const seed = 900 + Math.floor(dt * 26);
        fx.drawBolt(960, -40, 960, 440, seed, intensity * 1.15, 1.45, 92);
        fx.drawBolt(960, 440, 300, 760, seed + 11, intensity * 0.78, 0.85, 68);
        fx.drawBolt(960, 440, 1620, 760, seed + 23, intensity * 0.78, 0.85, 68);
        fx.drawShockRing(960, 440, 30 + dt * 1100, 3.8 * intensity, intensity * 0.85);
      }

      const logoIn = easeOutBack(invLerp(ev.finalThunder, ev.finalThunder + 0.55, t));
      endLogoWrap.style.transform = `scale(${lerp(0.65, 1.0, clamp(logoIn)).toFixed(4)})`;
      endWordmark.style.transform = `translateY(${lerp(22, 0, easeOutQuart(invLerp(ev.finalThunder + 0.06, ev.finalThunder + 0.65, t))).toFixed(1)}px)`;
      endRule.style.transform = `scaleX(${easeOutExpo(invLerp(ev.finalThunder + 0.18, ev.finalThunder + 0.85, t)).toFixed(4)})`;
      endPlatforms.style.opacity = smooth(invLerp(ev.finalThunder + 0.35, ev.finalThunder + 0.85, t)).toFixed(4);
      endUrl.style.opacity = smooth(invLerp(ev.finalThunder + 0.50, ev.finalThunder + 1.0, t)).toFixed(4);
      endWrap.style.transform = `scale(${lerp(1.0, 1.02, invLerp(ev.finalThunder, 30.0, t)).toFixed(4)})`;
    }

    // Master smooth fade to pitch black at 29.10 - 30.00s
    const fadeOut = smooth(invLerp(ev.fadeOutStart, timeline.durationSec, t));
    fadeEl.style.opacity = fadeOut.toFixed(4);

    return true;
  };

  // Render initial frame & expose readiness flag
  window.__ready = true;
  window.__timeline = timeline;
  window.__data = data;
  window.seek(0);

  // If opened manually in a browser with ?play=1, preview in real time
  if (new URLSearchParams(location.search).get('play') === '1') {
    const start = performance.now();
    const tick = (now) => {
      const elapsed = ((now - start) / 1000) % timeline.durationSec;
      window.seek(elapsed);
      requestAnimationFrame(tick);
    };
    requestAnimationFrame(tick);
  }
}

init().catch((err) => {
  window.__initError = err.message || String(err);
  console.error('Film init failed:', err);
});
