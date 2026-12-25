// Deterministic Canvas2D VECTOR 3D & FX Engine v4
// - TRUE 3D perspective-projected 340-tile MB Size Grid (ZERO pixelation even when 1 tile eats the camera!)
// - Multi-pass additive branching red lightning (used radially on Hook & HORIZONTALLY *ONLY* on Features!)
// - Ambient crimson embers, shock rings, refined hairline dark-glass cracks

const lerp = (a, b, t) => a + (b - a) * t;
const clamp = (v, lo = 0, hi = 1) => Math.max(lo, Math.min(hi, v));
const smooth = (t) => { const x = clamp(t); return x * x * (3 - 2 * x); };
const easeInCubic = (t) => { const x = clamp(t); return x * x * x; };
const easeInOutCubic = (t) => { const x = clamp(t); return x < 0.5 ? 4 * x * x * x : 1 - Math.pow(-2 * x + 2, 3) / 2; };

function mulberry32(seed) {
  let a = seed >>> 0;
  return function () {
    a |= 0; a = (a + 0x6d2b79f5) | 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

function buildBolt(x1, y1, x2, y2, displacement, depth, rng, forks = [], isMain = true) {
  const pts = [[x1, y1], [x2, y2]];
  let disp = displacement;
  for (let d = 0; d < depth; d++) {
    const next = [pts[0]];
    for (let i = 0; i < pts.length - 1; i++) {
      const a = pts[i], b = pts[i + 1];
      const dx = b[0] - a[0], dy = b[1] - a[1];
      const len = Math.hypot(dx, dy) || 1;
      const nx = -dy / len, ny = dx / len;
      const mx = (a[0] + b[0]) * 0.5 + nx * (rng() - 0.5) * 2 * disp;
      const my = (a[1] + b[1]) * 0.5 + ny * (rng() - 0.5) * 2 * disp;
      next.push([mx, my], b);
      if (isMain && d >= 1 && d <= 3 && rng() < 0.30 && forks.length < 12) {
        const ang = Math.atan2(dy, dx) + (rng() < 0.5 ? -1 : 1) * (0.32 + rng() * 0.56);
        const fLen = len * (0.45 + rng() * 0.52);
        forks.push(buildBolt(mx, my, mx + Math.cos(ang) * fLen, my + Math.sin(ang) * fLen, disp * 0.52, Math.max(2, depth - d), rng, [], false).main);
      }
    }
    pts.length = 0; pts.push(...next); disp *= 0.52;
  }
  return { main: pts, forks };
}

function strokePolyline(ctx, pts, width, color, blur = 0) {
  if (!pts || pts.length < 2) return;
  ctx.save(); ctx.beginPath(); ctx.moveTo(pts[0][0], pts[0][1]);
  for (let i = 1; i < pts.length; i++) ctx.lineTo(pts[i][0], pts[i][1]);
  ctx.lineWidth = width; ctx.lineCap = 'round'; ctx.lineJoin = 'round'; ctx.strokeStyle = color;
  if (blur > 0) { ctx.shadowColor = '#ff1c2a'; ctx.shadowBlur = blur; }
  ctx.stroke(); ctx.restore();
}

function roundRectPath(ctx, x, y, w, h, r) {
  const rr = Math.min(r, w * 0.45, h * 0.45);
  ctx.beginPath();
  ctx.moveTo(x + rr, y);
  ctx.lineTo(x + w - rr, y);
  ctx.quadraticCurveTo(x + w, y, x + w, y + rr);
  ctx.lineTo(x + w, y + h - rr);
  ctx.quadraticCurveTo(x + w, y + h, x + w - rr, y + h);
  ctx.lineTo(x + rr, y + h);
  ctx.quadraticCurveTo(x, y + h, x, y + h - rr);
  ctx.lineTo(x, y + rr);
  ctx.quadraticCurveTo(x, y, x + rr, y);
  ctx.closePath();
}

export class FxLayer {
  constructor(canvas) {
    this.canvas = canvas;
    this.ctx = canvas.getContext('2d');
    this.w = 1920; this.h = 1080;

    const rng = mulberry32(4207);
    this.embers = Array.from({ length: 68 }, () => ({
      x: rng() * this.w, y: rng() * this.h,
      speed: 16 + rng() * 48, size: 1.0 + rng() * 2.4,
      phase: rng() * Math.PI * 2, drift: 14 + rng() * 28,
      alpha: 0.14 + rng() * 0.42,
    }));

    // Precompute 340 tiles in 3D space (20 cols × 17 rows)
    this.cols = 20; this.rows = 17; this.totalTiles = this.cols * this.rows;
    this.centerIdx = 8 * this.cols + 10; // Single surviving hero tile!
    this.tiles = [];
    const tw = 48, th = 29, gap = 9;
    const gridW = this.cols * (tw + gap) - gap;
    const gridH = this.rows * (th + gap) - gap;
    for (let r = 0; r < this.rows; r++) {
      for (let c = 0; c < this.cols; c++) {
        const i = r * this.cols + c;
        const wx = c * (tw + gap) - gridW * 0.5 + tw * 0.5;
        const wy = r * (th + gap) - gridH * 0.5 + th * 0.5;
        const dist = Math.hypot(c - 10, (r - 8) * 1.15);
        this.tiles.push({ i, r, c, wx, wy, tw, th, dist, phase: dist * 0.48 });
      }
    }

    // Refined organic glass hairline cracks
    const crng = mulberry32(77319);
    this.cracks = [];
    const origin = [960, 520];
    for (let i = 0; i < 11; i++) {
      const ang = (i / 11) * Math.PI * 2 + (crng() - 0.5) * 0.42;
      const len = 760 + crng() * 520;
      const pts = [origin];
      let cx = origin[0], cy = origin[1], a = ang;
      for (let s = 1; s <= 10; s++) {
        a += (crng() - 0.5) * 0.24;
        const step = (len / 10) * (0.7 + crng() * 0.6);
        cx += Math.cos(a) * step; cy += Math.sin(a) * step;
        pts.push([cx, cy]);
        if (s >= 2 && s <= 7 && crng() < 0.55) {
          const ba = a + (crng() < 0.5 ? -1 : 1) * (0.38 + crng() * 0.55);
          const bl = 90 + crng() * 220;
          this.cracks.push({ pts: [[cx, cy], [cx + Math.cos(ba) * bl * 0.52 + (crng() - 0.5) * 18, cy + Math.sin(ba) * bl * 0.52 + (crng() - 0.5) * 18], [cx + Math.cos(ba) * bl, cy + Math.sin(ba) * bl]], delay: s * 0.04 + crng() * 0.06, thin: true });
        }
      }
      this.cracks.push({ pts, delay: crng() * 0.05, thin: false });
    }
  }

  clear() { this.ctx.clearRect(0, 0, this.w, this.h); }

  // Project 3D world point (x, y, z) through rotating perspective camera
  project(x, y, z, rx, ry, camZ, fov = 1040) {
    // Rotate Y then X
    const cosy = Math.cos(ry), siny = Math.sin(ry);
    const x1 = x * cosy + z * siny;
    const z1 = -x * siny + z * cosy;
    const cosx = Math.cos(rx), sinx = Math.sin(rx);
    const y2 = y * cosx - z1 * sinx;
    const z2 = y * sinx + z1 * cosx;
    const dz = Math.max(8, camZ - z2);
    const sc = fov / dz;
    return { sx: 960 + x1 * sc, sy: 556 + y2 * sc, sc, dz };
  }

  // TRUE 3D VECTOR 340-TILE GRID -> SINGLE HERO RECTANGLE FLIES INTO & SWALLOWS THE CAMERA!
  draw3DSizeGrid(params) {
    const { t, opacity, litCount, isCollapsing, collapseProg, eatProg } = params;
    if (opacity <= 0.004) return;
    const ctx = this.ctx;

    // Camera smoothly tilts dynamically during comparison, then flattens dead-on as hero tile swallows lens!
    const flatten = smooth(clamp(collapseProg * 0.65 + eatProg * 1.4));
    const rx = lerp(0.36 + Math.sin(t * 0.65) * 0.045, 0.0, flatten);
    const ry = lerp(Math.sin(t * 0.5) * 0.14 - 0.06, 0.0, flatten);
    const camZ = 1080;

    // Draw all outer tiles first (sorted back-to-front visually via row/wave)
    ctx.save();
    const maxDist = 14.5;
    for (let i = 0; i < this.tiles.length; i++) {
      const tile = this.tiles[i];
      if (tile.i === this.centerIdx) continue; // draw hero tile last on top!

      // Fade outer tiles gracefully away as collapse completes & single tile launches forward
      const outerDrop = isCollapsing
        ? clamp(1 - smooth((collapseProg - (1 - tile.dist / maxDist) * 0.55) / 0.42))
        : 1.0;
      const tileOp = opacity * outerDrop * (1 - smooth(eatProg * 2.4));
      if (tileOp <= 0.008) continue;

      const isLit = !isCollapsing ? (i < litCount) : (tile.dist < lerp(maxDist, 0.0, Math.pow(collapseProg, 0.9)));
      // Floating 3D breathing wave across lit tiles
      const zWave = isLit ? (Math.sin(t * 2.6 - tile.phase) * 14 + 28) : -12;
      const zPush = isCollapsing ? lerp(0, -480, Math.pow(1 - outerDrop, 1.4)) : 0;
      const z = zWave + zPush;

      const p = this.project(tile.wx, tile.wy, z, rx, ry, camZ);
      const pw = tile.tw * p.sc;
      const ph = tile.th * p.sc;
      if (pw < 1 || ph < 1) continue;

      const x0 = p.sx - pw * 0.5;
      const y0 = p.sy - ph * 0.5;
      const rad = Math.max(1.5, 5.5 * p.sc);

      roundRectPath(ctx, x0, y0, pw, ph, rad);
      if (isLit) {
        const depthFade = clamp(0.68 + zWave * 0.012);
        const grad = ctx.createLinearGradient(x0, y0, x0 + pw, y0 + ph);
        grad.addColorStop(0, `rgba(255, 58, 74, ${(tileOp * 0.92 * depthFade).toFixed(3)})`);
        grad.addColorStop(1, `rgba(148, 10, 20, ${(tileOp * 0.95 * depthFade).toFixed(3)})`);
        ctx.fillStyle = grad;
        ctx.fill();
        ctx.lineWidth = Math.max(0.7, 1.2 * p.sc);
        ctx.strokeStyle = `rgba(255, 205, 208, ${(tileOp * 0.52).toFixed(3)})`;
        ctx.stroke();
      } else {
        ctx.fillStyle = `rgba(255, 255, 255, ${(tileOp * 0.028).toFixed(3)})`;
        ctx.fill();
        ctx.lineWidth = Math.max(0.5, 0.9 * p.sc);
        ctx.strokeStyle = `rgba(255, 70, 82, ${(tileOp * 0.14).toFixed(3)})`;
        ctx.stroke();
      }
    }

    // SINGLE HERO 3D RECTANGLE (ScreenFast 2.8 MB) — flies straight AT camera along +Z and SWALLOWS the frame!
    const hero = this.tiles[this.centerIdx];
    const heroLit = isCollapsing || hero.i < litCount;
    const baseZ = heroLit ? (48 + Math.sin(t * 2.8) * 10) : -12;
    const cGrow = smooth(collapseProg);
    // Smooth dramatic Z-approach directly into the lens across the whole eat window!
    const eatEase = Math.pow(eatProg, 1.55);
    const heroZ = lerp(baseZ, camZ - 14, eatEase);
    const hx = lerp(hero.wx, 0, Math.min(1, collapseProg + eatProg));
    const hy = lerp(hero.wy, 0, Math.min(1, collapseProg + eatProg));
    const pHero = this.project(hx, hy, heroZ, rx * (1 - eatProg), ry * (1 - eatProg), camZ);

    // Subtle crisp aspect expansion so it turns from a tile -> 16:9 cinema obsidian frame swallowing viewport!
    const hw = hero.tw * lerp(1.0, 2.95, cGrow) * pHero.sc;
    const hh = hero.th * lerp(1.0, 2.75, cGrow) * pHero.sc;
    const x0 = pHero.sx - hw * 0.5;
    const y0 = pHero.sy - hh * 0.5;
    const rr = Math.max(0, lerp(10 * pHero.sc, 28, eatProg * 0.3));

    ctx.save();
    roundRectPath(ctx, x0, y0, hw, hh, rr);
    // As the rectangle approaches & eats the camera, its interior smoothly transitions to pitch-obsidian
    // so the viewer literally enters straight inside the dark room where the RAM title slams!
    const darkInside = smooth(clamp((eatProg - 0.12) / 0.62));
    if (heroLit) {
      if (darkInside < 0.99) {
        const g = ctx.createLinearGradient(x0, y0, x0 + hw, y0 + hh);
        g.addColorStop(0, `rgba(255, 224, 224, ${(opacity * (1 - darkInside)).toFixed(3)})`);
        g.addColorStop(0.45, `rgba(255, 42, 56, ${(opacity * (1 - darkInside * 0.88)).toFixed(3)})`);
        g.addColorStop(1, `rgba(110, 6, 14, ${(opacity).toFixed(3)})`);
        ctx.fillStyle = g;
        ctx.fill();
      }
      if (darkInside > 0.01) {
        ctx.fillStyle = `rgba(4, 1, 2, ${(opacity * darkInside).toFixed(3)})`;
        ctx.fill();
      }
      // Razor-crisp glowing crimson vector rim (NEVER blurs or pixelates at any scale!)
      ctx.shadowColor = '#ff1c2a';
      ctx.shadowBlur = lerp(34, 60, cGrow) * (1 - eatEase * 0.5);
      ctx.lineWidth = lerp(2.2, 6.0, clamp(cGrow + eatProg * 0.5));
      ctx.strokeStyle = `rgba(255, 232, 232, ${(opacity * (1 - darkInside * 0.3)).toFixed(3)})`;
      ctx.stroke();
      ctx.shadowBlur = 0;
      ctx.lineWidth = 2.0;
      ctx.strokeStyle = `rgba(255, 45, 58, ${opacity.toFixed(3)})`;
      ctx.stroke();
    }
    ctx.restore();
    ctx.restore();
  }

  drawBolt(x1, y1, x2, y2, seed, intensity, thickness = 1.0, displacement = 84) {
    if (intensity <= 0.01) return;
    const ctx = this.ctx;
    const bolt = buildBolt(x1, y1, x2, y2, displacement, 5, mulberry32(seed));
    ctx.save(); ctx.globalCompositeOperation = 'lighter';
    strokePolyline(ctx, bolt.main, 22 * thickness, `rgba(210,12,24,${0.24 * intensity})`, 32);
    strokePolyline(ctx, bolt.main, 8.5 * thickness, `rgba(255,36,52,${0.62 * intensity})`, 16);
    strokePolyline(ctx, bolt.main, 3.4 * thickness, `rgba(255,124,132,${0.90 * intensity})`, 6);
    strokePolyline(ctx, bolt.main, 1.4 * thickness, `rgba(255,244,242,${0.98 * intensity})`, 0);
    for (const f of bolt.forks) {
      strokePolyline(ctx, f, 8.5 * thickness, `rgba(220,14,28,${0.18 * intensity})`, 16);
      strokePolyline(ctx, f, 2.6 * thickness, `rgba(255,48,62,${0.56 * intensity})`, 8);
      strokePolyline(ctx, f, 1.0 * thickness, `rgba(255,232,230,${0.84 * intensity})`, 0);
    }
    ctx.restore();
  }

  drawEmbers(t, surge = 0, opacity = 1) {
    if (opacity <= 0.01) return;
    const ctx = this.ctx;
    ctx.save(); ctx.globalCompositeOperation = 'lighter';
    for (const e of this.embers) {
      const y = ((e.y - t * e.speed * (1 + surge * 2.2)) % this.h + this.h) % this.h;
      const x = e.x + Math.sin(t * 0.9 + e.phase) * e.drift;
      const a = e.alpha * opacity * (0.65 + 0.35 * Math.sin(t * 2.4 + e.phase));
      const r = e.size * (1 + surge * 0.45);
      const grad = ctx.createRadialGradient(x, y, 0, x, y, r * 3.8);
      grad.addColorStop(0, `rgba(255,180,180,${a})`);
      grad.addColorStop(0.35, `rgba(255,32,46,${a * 0.72})`);
      grad.addColorStop(1, 'rgba(224,20,30,0)');
      ctx.fillStyle = grad; ctx.beginPath(); ctx.arc(x, y, r * 3.8, 0, Math.PI * 2); ctx.fill();
    }
    ctx.restore();
  }

  drawShockRing(cx, cy, radius, thickness, alpha) {
    if (alpha <= 0.01) return;
    const ctx = this.ctx;
    ctx.save(); ctx.globalCompositeOperation = 'lighter';
    ctx.beginPath(); ctx.arc(cx, cy, Math.max(1, radius), 0, Math.PI * 2);
    ctx.lineWidth = thickness * 3.0; ctx.strokeStyle = `rgba(255,24,40,${alpha * 0.28})`; ctx.stroke();
    ctx.lineWidth = thickness; ctx.strokeStyle = `rgba(255,228,228,${alpha * 0.88})`; ctx.stroke();
    ctx.restore();
  }

  drawGlassCracks(elapsed, coolFade) {
    if (elapsed <= 0 || coolFade <= 0.005) return;
    const ctx = this.ctx;
    ctx.save(); ctx.globalCompositeOperation = 'lighter';
    for (const cr of this.cracks) {
      const dt = elapsed - cr.delay;
      if (dt <= 0) continue;
      const grow = Math.min(1, dt / (cr.thin ? 0.22 : 0.34));
      const slice = cr.pts.slice(0, Math.max(2, Math.ceil(cr.pts.length * grow)));
      const a = coolFade * (cr.thin ? 0.62 : 0.92);
      strokePolyline(ctx, slice, cr.thin ? 4.2 : 8.0, `rgba(255,26,40,${0.32 * a})`, 14);
      strokePolyline(ctx, slice, cr.thin ? 1.4 : 2.6, `rgba(255,112,118,${0.72 * a})`, 4);
      strokePolyline(ctx, slice, cr.thin ? 0.7 : 1.15, `rgba(255,242,240,${0.95 * a})`, 0);
    }
    ctx.restore();
  }
}
