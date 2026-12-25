// Deterministic Canvas2D FX Engine v3
// - Multi-pass additive branching red lightning
// - Ambient rising crimson embers
// - Shock rings
// - Refined hairline glass crack seams (ZERO ugly black opaque stickers!)

function mulberry32(seed) {
  let a = seed >>> 0;
  return function () {
    a |= 0;
    a = (a + 0x6d2b79f5) | 0;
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
        const sub = buildBolt(mx, my, mx + Math.cos(ang) * fLen, my + Math.sin(ang) * fLen, disp * 0.52, Math.max(2, depth - d), rng, [], false);
        forks.push(sub.main);
      }
    }
    pts.length = 0; pts.push(...next); disp *= 0.52;
  }
  return { main: pts, forks };
}

function strokePolyline(ctx, pts, width, color, blur = 0) {
  if (!pts || pts.length < 2) return;
  ctx.save();
  ctx.beginPath();
  ctx.moveTo(pts[0][0], pts[0][1]);
  for (let i = 1; i < pts.length; i++) ctx.lineTo(pts[i][0], pts[i][1]);
  ctx.lineWidth = width; ctx.lineCap = 'round'; ctx.lineJoin = 'round';
  ctx.strokeStyle = color;
  if (blur > 0) { ctx.shadowColor = '#ff1c2a'; ctx.shadowBlur = blur; }
  ctx.stroke();
  ctx.restore();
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

    // Refined organic glass fracture hairline cracks (NO opaque black sticker polygons!)
    const crng = mulberry32(77319);
    this.cracks = [];
    const origin = [960, 520];
    const mainCount = 11;
    for (let i = 0; i < mainCount; i++) {
      const ang = (i / mainCount) * Math.PI * 2 + (crng() - 0.5) * 0.42;
      const len = 760 + crng() * 520;
      const pts = [origin];
      let cx = origin[0], cy = origin[1];
      let a = ang;
      const segs = 10;
      for (let s = 1; s <= segs; s++) {
        a += (crng() - 0.5) * 0.24;
        const step = (len / segs) * (0.7 + crng() * 0.6);
        cx += Math.cos(a) * step;
        cy += Math.sin(a) * step;
        pts.push([cx, cy]);
        // Delicate secondary hairline branches
        if (s >= 2 && s <= 7 && crng() < 0.55) {
          const ba = a + (crng() < 0.5 ? -1 : 1) * (0.38 + crng() * 0.55);
          const bl = 90 + crng() * 220;
          const bpts = [[cx, cy], [cx + Math.cos(ba) * bl * 0.52 + (crng() - 0.5) * 18, cy + Math.sin(ba) * bl * 0.52 + (crng() - 0.5) * 18], [cx + Math.cos(ba) * bl, cy + Math.sin(ba) * bl]];
          this.cracks.push({ pts: bpts, delay: s * 0.04 + crng() * 0.06, thin: true });
        }
      }
      this.cracks.push({ pts, delay: crng() * 0.05, thin: false });
    }
  }

  clear() { this.ctx.clearRect(0, 0, this.w, this.h); }

  drawBolt(x1, y1, x2, y2, seed, intensity, thickness = 1.0, displacement = 84) {
    if (intensity <= 0.01) return;
    const ctx = this.ctx;
    const bolt = buildBolt(x1, y1, x2, y2, displacement, 5, mulberry32(seed));
    ctx.save();
    ctx.globalCompositeOperation = 'lighter';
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
    ctx.save();
    ctx.globalCompositeOperation = 'lighter';
    for (const e of this.embers) {
      const y = ((e.y - t * e.speed * (1 + surge * 2.2)) % this.h + this.h) % this.h;
      const x = e.x + Math.sin(t * 0.9 + e.phase) * e.drift;
      const a = e.alpha * opacity * (0.65 + 0.35 * Math.sin(t * 2.4 + e.phase));
      const r = e.size * (1 + surge * 0.45);
      const grad = ctx.createRadialGradient(x, y, 0, x, y, r * 3.8);
      grad.addColorStop(0, `rgba(255,180,180,${a})`);
      grad.addColorStop(0.35, `rgba(255,32,46,${a * 0.72})`);
      grad.addColorStop(1, 'rgba(224,20,30,0)');
      ctx.fillStyle = grad;
      ctx.beginPath(); ctx.arc(x, y, r * 3.8, 0, Math.PI * 2); ctx.fill();
    }
    ctx.restore();
  }

  drawShockRing(cx, cy, radius, thickness, alpha) {
    if (alpha <= 0.01) return;
    const ctx = this.ctx;
    ctx.save();
    ctx.globalCompositeOperation = 'lighter';
    ctx.beginPath(); ctx.arc(cx, cy, Math.max(1, radius), 0, Math.PI * 2);
    ctx.lineWidth = thickness * 3.0; ctx.strokeStyle = `rgba(255,24,40,${alpha * 0.28})`; ctx.stroke();
    ctx.lineWidth = thickness; ctx.strokeStyle = `rgba(255,228,228,${alpha * 0.88})`; ctx.stroke();
    ctx.restore();
  }

  // Refined dark-glass crack seams glowing & cooling into pure black (ZERO opaque black stickers!)
  drawGlassCracks(elapsed, coolFade) {
    if (elapsed <= 0 || coolFade <= 0.005) return;
    const ctx = this.ctx;
    ctx.save();
    ctx.globalCompositeOperation = 'lighter';
    for (const cr of this.cracks) {
      const dt = elapsed - cr.delay;
      if (dt <= 0) continue;
      const grow = Math.min(1, dt / (cr.thin ? 0.22 : 0.34));
      const count = Math.max(2, Math.ceil(cr.pts.length * grow));
      const slice = cr.pts.slice(0, count);
      const a = coolFade * (cr.thin ? 0.62 : 0.92);
      strokePolyline(ctx, slice, cr.thin ? 4.2 : 8.0, `rgba(255,26,40,${0.32 * a})`, 14);
      strokePolyline(ctx, slice, cr.thin ? 1.4 : 2.6, `rgba(255,112,118,${0.72 * a})`, 4);
      strokePolyline(ctx, slice, cr.thin ? 0.7 : 1.15, `rgba(255,242,240,${0.95 * a})`, 0);
    }
    ctx.restore();
  }
}
