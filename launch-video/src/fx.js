// Deterministic Canvas2D FX Engine for ScreenFast Launch Film
// - Multi-pass additive branching red lightning / thunder bolts
// - Polygonal obsidian/crimson glass monolith shatter physics
// - Floating ambient crimson embers with bass-drop surge
// - Electric lightning cursor trail & expanding click rings
// - Imploding crimson liquid tendrils converging into center drop

const lerp = (a, b, t) => a + (b - a) * t;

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

// Recursive midpoint-displacement bolt generator (deterministic per seed)
function buildBolt(x1, y1, x2, y2, displacement, depth, rng, forks = [], isMain = true) {
  const pts = [[x1, y1], [x2, y2]];
  let disp = displacement;
  for (let d = 0; d < depth; d++) {
    const next = [pts[0]];
    for (let i = 0; i < pts.length - 1; i++) {
      const a = pts[i];
      const b = pts[i + 1];
      const dx = b[0] - a[0];
      const dy = b[1] - a[1];
      const len = Math.hypot(dx, dy) || 1;
      const nx = -dy / len;
      const ny = dx / len;
      const jitter = (rng() - 0.5) * 2 * disp;
      const mx = (a[0] + b[0]) * 0.5 + nx * jitter;
      const my = (a[1] + b[1]) * 0.5 + ny * jitter;
      next.push([mx, my], b);

      // Spawn tasteful sharp forks on early subdivisions
      if (isMain && d >= 1 && d <= 3 && rng() < 0.28 && forks.length < 10) {
        const ang = Math.atan2(dy, dx) + (rng() < 0.5 ? -1 : 1) * (0.35 + rng() * 0.55);
        const fLen = len * (0.55 + rng() * 0.45);
        const fx = mx + Math.cos(ang) * fLen;
        const fy = my + Math.sin(ang) * fLen;
        const sub = buildBolt(mx, my, fx, fy, disp * 0.55, Math.max(2, depth - d), rng, [], false);
        forks.push(sub.main);
      }
    }
    pts.length = 0;
    pts.push(...next);
    disp *= 0.52;
  }
  return { main: pts, forks };
}

function strokePolyline(ctx, pts, width, color, blur = 0) {
  if (!pts || pts.length < 2) return;
  ctx.save();
  ctx.beginPath();
  ctx.moveTo(pts[0][0], pts[0][1]);
  for (let i = 1; i < pts.length; i++) ctx.lineTo(pts[i][0], pts[i][1]);
  ctx.lineWidth = width;
  ctx.lineCap = 'round';
  ctx.lineJoin = 'round';
  ctx.strokeStyle = color;
  if (blur > 0) {
    ctx.shadowColor = '#ff1c2a';
    ctx.shadowBlur = blur;
  }
  ctx.stroke();
  ctx.restore();
}

export class FxLayer {
  constructor(canvas) {
    this.canvas = canvas;
    this.ctx = canvas.getContext('2d');
    this.w = 1920;
    this.h = 1080;

    // Precompute deterministic ambient embers
    const rng = mulberry32(4207);
    this.embers = [];
    for (let i = 0; i < 64; i++) {
      this.embers.push({
        x: rng() * this.w,
        y: rng() * this.h,
        speed: 14 + rng() * 44,
        size: 1.0 + rng() * 2.4,
        phase: rng() * Math.PI * 2,
        drift: 12 + rng() * 26,
        alpha: 0.16 + rng() * 0.42,
      });
    }

    // Precompute deterministic polygonal glass shards for monolith shatter at 8.3333s
    const srng = mulberry32(9913);
    this.shards = [];
    // OpenScreen monolith footprint (left tower) & Recordly monolith footprint (right tower)
    const towers = [
      { cx: 704, bottom: 832, w: 244, h: 480 }, // OpenScreen 335.6 MB
      { cx: 1216, bottom: 832, w: 244, h: 368 }, // Recordly 256.5 MB
    ];
    for (const tw of towers) {
      const count = 110;
      for (let i = 0; i < count; i++) {
        const ox = tw.cx + (srng() - 0.5) * tw.w;
        const oy = tw.bottom - srng() * tw.h;
        // Blast outward radially from top-center lightning strike point (960, 420)
        const bx = ox - 960;
        const by = oy - 540;
        const blen = Math.hypot(bx, by) || 1;
        const speed = 260 + srng() * 880;
        const sides = 3;
        const r = 6 + srng() * 22;
        const verts = [];
        for (let k = 0; k < sides; k++) {
          const ang = (k / sides) * Math.PI * 2 + (srng() - 0.5) * 0.9;
          const rad = r * (0.45 + srng() * 0.85);
          verts.push([Math.cos(ang) * rad, Math.sin(ang) * rad]);
        }
        this.shards.push({
          ox, oy,
          vx: (bx / blen) * speed + (srng() - 0.5) * 240,
          vy: (by / blen) * speed - 180 - srng() * 260,
          rot: srng() * Math.PI * 2,
          vrot: (srng() - 0.5) * 14,
          verts,
          hot: srng() > 0.65,
          life: 0.72 + srng() * 0.72,
          delay: srng() * 0.05,
        });
      }
    }

    // Precompute imploding crimson tendril seeds
    const trng = mulberry32(31337);
    this.tendrils = [];
    for (let i = 0; i < 28; i++) {
      this.tendrils.push({
        ang: (i / 28) * Math.PI * 2 + (trng() - 0.5) * 0.18,
        rad: 760 + trng() * 440,
        swirl: (trng() - 0.5) * 2.2,
        phase: trng() * 10,
        width: 1.5 + trng() * 2.8,
      });
    }
  }

  clear() {
    this.ctx.clearRect(0, 0, this.w, this.h);
  }

  drawBolt(x1, y1, x2, y2, seed, intensity, thickness = 1.0, displacement = 84) {
    if (intensity <= 0.01) return;
    const ctx = this.ctx;
    const rng = mulberry32(seed);
    const bolt = buildBolt(x1, y1, x2, y2, displacement, 5, rng);

    ctx.save();
    ctx.globalCompositeOperation = 'lighter';

    // Wide outer atmospheric crimson bloom
    strokePolyline(ctx, bolt.main, 22 * thickness, `rgba(210, 12, 24, ${0.22 * intensity})`, 32);
    // Mid bright blood halo
    strokePolyline(ctx, bolt.main, 8.5 * thickness, `rgba(255, 36, 52, ${0.58 * intensity})`, 16);
    // Inner neon edge
    strokePolyline(ctx, bolt.main, 3.6 * thickness, `rgba(255, 118, 126, ${0.88 * intensity})`, 6);
    // Hot white-pink plasma core
    strokePolyline(ctx, bolt.main, 1.45 * thickness, `rgba(255, 242, 240, ${0.98 * intensity})`, 0);

    // Forks (slightly thinner)
    for (const f of bolt.forks) {
      strokePolyline(ctx, f, 9 * thickness, `rgba(220, 14, 28, ${0.18 * intensity})`, 18);
      strokePolyline(ctx, f, 2.8 * thickness, `rgba(255, 48, 62, ${0.56 * intensity})`, 8);
      strokePolyline(ctx, f, 1.0 * thickness, `rgba(255, 230, 228, ${0.82 * intensity})`, 0);
    }

    ctx.restore();
  }

  drawEmbers(t, surge = 0, opacity = 1) {
    if (opacity <= 0.01) return;
    const ctx = this.ctx;
    ctx.save();
    ctx.globalCompositeOperation = 'lighter';
    for (const e of this.embers) {
      const y = ((e.y - t * e.speed * (1 + surge * 2.4)) % this.h + this.h) % this.h;
      const x = e.x + Math.sin(t * 0.9 + e.phase) * e.drift;
      const a = e.alpha * opacity * (0.65 + 0.35 * Math.sin(t * 2.4 + e.phase));
      const r = e.size * (1 + surge * 0.45);
      const grad = ctx.createRadialGradient(x, y, 0, x, y, r * 3.8);
      grad.addColorStop(0, `rgba(255, 180, 180, ${a})`);
      grad.addColorStop(0.35, `rgba(255, 32, 46, ${a * 0.72})`);
      grad.addColorStop(1, 'rgba(224, 20, 30, 0)');
      ctx.fillStyle = grad;
      ctx.beginPath();
      ctx.arc(x, y, r * 3.8, 0, Math.PI * 2);
      ctx.fill();
    }
    ctx.restore();
  }

  drawShockRing(cx, cy, radius, thickness, alpha) {
    if (alpha <= 0.01) return;
    const ctx = this.ctx;
    ctx.save();
    ctx.globalCompositeOperation = 'lighter';
    ctx.beginPath();
    ctx.arc(cx, cy, Math.max(1, radius), 0, Math.PI * 2);
    ctx.lineWidth = thickness * 3;
    ctx.strokeStyle = `rgba(255, 24, 40, ${alpha * 0.28})`;
    ctx.stroke();
    ctx.lineWidth = thickness;
    ctx.strokeStyle = `rgba(255, 224, 224, ${alpha * 0.86})`;
    ctx.stroke();
    ctx.restore();
  }

  drawShards(elapsed) {
    if (elapsed <= 0 || elapsed > 1.8) return;
    const ctx = this.ctx;
    const gravity = 820;
    ctx.save();
    ctx.globalCompositeOperation = 'lighter';
    for (const s of this.shards) {
      const dt = elapsed - s.delay;
      if (dt < 0 || dt > s.life) continue;
      const p = dt / s.life;
      const x = s.ox + s.vx * dt;
      const y = s.oy + s.vy * dt + 0.5 * gravity * dt * dt;
      const rot = s.rot + s.vrot * dt;
      const alpha = (1 - p) * (1 - p);

      ctx.save();
      ctx.translate(x, y);
      ctx.rotate(rot);
      ctx.beginPath();
      ctx.moveTo(s.verts[0][0], s.verts[0][1]);
      for (let i = 1; i < s.verts.length; i++) ctx.lineTo(s.verts[i][0], s.verts[i][1]);
      ctx.closePath();

      // Specular glint flash as shard spins
      const glint = Math.pow(Math.abs(Math.sin(rot * 2.1)), 6);
      if (s.hot || glint > 0.65) {
        ctx.fillStyle = `rgba(255, 195, 195, ${alpha * (0.45 + glint * 0.45)})`;
        ctx.strokeStyle = `rgba(255, 42, 56, ${alpha * 0.9})`;
      } else {
        ctx.fillStyle = `rgba(180, 12, 22, ${alpha * 0.55})`;
        ctx.strokeStyle = `rgba(255, 65, 78, ${alpha * 0.82})`;
      }
      ctx.lineWidth = 1.4;
      ctx.fill();
      ctx.stroke();
      ctx.restore();
    }
    ctx.restore();
  }

  // Draw crackling electric trail behind cursor path (points in screen coords)
  drawCursorTrail(points, seed, alpha = 1) {
    if (points.length < 2 || alpha <= 0.01) return;
    const ctx = this.ctx;
    ctx.save();
    ctx.globalCompositeOperation = 'lighter';

    // Smooth glowing ribbon tail
    for (let i = 1; i < points.length; i++) {
      const f = i / (points.length - 1);
      const a = f * f * alpha;
      const w = 1.5 + f * 6.5;
      ctx.beginPath();
      ctx.moveTo(points[i - 1][0], points[i - 1][1]);
      ctx.lineTo(points[i][0], points[i][1]);
      ctx.lineCap = 'round';
      ctx.lineWidth = w * 2.4;
      ctx.strokeStyle = `rgba(224, 20, 30, ${a * 0.25})`;
      ctx.stroke();
      ctx.lineWidth = w;
      ctx.strokeStyle = `rgba(255, 50, 64, ${a * 0.72})`;
      ctx.stroke();
      ctx.lineWidth = Math.max(0.8, w * 0.3);
      ctx.strokeStyle = `rgba(255, 240, 240, ${a * 0.92})`;
      ctx.stroke();
    }

    // Crackling plasma jitter along the most recent segment
    const n = points.length;
    if (n >= 4) {
      const p0 = points[n - 4];
      const p1 = points[n - 1];
      this.drawBolt(p0[0], p0[1], p1[0], p1[1], seed, alpha * 0.72, 0.42, 16);
    }
    ctx.restore();
  }

  drawClickRing(x, y, elapsed) {
    if (elapsed < 0 || elapsed > 0.65) return;
    const p = elapsed / 0.65;
    const ease = 1 - Math.pow(1 - p, 3);
    const r = 12 + ease * 115;
    const a = (1 - p) * (1 - p);
    this.drawShockRing(x, y, r, 3.2 * (1 - p * 0.5), a);
    if (elapsed < 0.28) {
      const r2 = 6 + (elapsed / 0.28) * 48;
      this.drawShockRing(x, y, r2, 1.5, (1 - elapsed / 0.28) * 0.85);
    }
  }

  drawImplosion(progress) {
    if (progress <= 0 || progress >= 1) return;
    const ctx = this.ctx;
    const cx = this.w * 0.5;
    const cy = this.h * 0.5;
    const ease = Math.pow(progress, 1.35);
    const alphaEnv = Math.sin(progress * Math.PI);

    ctx.save();
    ctx.globalCompositeOperation = 'lighter';

    // Luminous central crimson gravity core growing as everything drains inward
    const coreR = 26 + ease * 110;
    const coreGrad = ctx.createRadialGradient(cx, cy, 0, cx, cy, coreR * 2.2);
    coreGrad.addColorStop(0, `rgba(255, 224, 224, ${alphaEnv * 0.9})`);
    coreGrad.addColorStop(0.22, `rgba(255, 35, 50, ${alphaEnv * 0.72})`);
    coreGrad.addColorStop(0.55, `rgba(180, 10, 22, ${alphaEnv * 0.25})`);
    coreGrad.addColorStop(1, 'rgba(0, 0, 0, 0)');
    ctx.fillStyle = coreGrad;
    ctx.beginPath();
    ctx.arc(cx, cy, coreR * 2.2, 0, Math.PI * 2);
    ctx.fill();

    // Silky curving liquid-plasma spiral ribbons converging smoothly into the center
    for (let i = 0; i < this.tendrils.length; i++) {
      const td = this.tendrils[i];
      const baseAngle = td.ang + progress * td.swirl * 1.65;
      const headR = lerp(td.rad * 0.92, 14, ease);
      const tailR = headR + lerp(280, 110, ease);

      ctx.beginPath();
      const segs = 10;
      for (let s = 0; s <= segs; s++) {
        const u = s / segs; // 0 = tail, 1 = head
        const r = lerp(tailR, headR, u);
        const a = baseAngle - (1 - u) * (0.42 * (td.swirl >= 0 ? 1 : -1));
        const px = cx + Math.cos(a) * r;
        const py = cy + Math.sin(a) * r * 0.62;
        if (s === 0) ctx.moveTo(px, py);
        else ctx.lineTo(px, py);
      }

      const grad = ctx.createLinearGradient(
        cx + Math.cos(baseAngle - 0.42) * tailR,
        cy + Math.sin(baseAngle - 0.42) * tailR * 0.62,
        cx + Math.cos(baseAngle) * headR,
        cy + Math.sin(baseAngle) * headR * 0.62
      );
      grad.addColorStop(0, 'rgba(224, 20, 30, 0)');
      grad.addColorStop(0.65, `rgba(255, 36, 52, ${alphaEnv * 0.58})`);
      grad.addColorStop(1, `rgba(255, 232, 232, ${alphaEnv * 0.95})`);

      ctx.strokeStyle = grad;
      ctx.lineCap = 'round';
      ctx.lineWidth = td.width * 2.4;
      ctx.stroke();
      ctx.lineWidth = Math.max(1, td.width * 0.65);
      ctx.stroke();
    }
    ctx.restore();
  }
}
