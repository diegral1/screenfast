// WebGL2 GLSL Studio Renderer for ScreenFast Launch Film
// - Raymarched glossy crimson blood drop & obsidian mirror ripples (Hook & Implosion)
// - Continuous dark crimson volumetric studio atmosphere + floor haze
// - Impact lens refraction, beat pulse, chromatic aberration, scanlines & film grain

const VERT_SRC = `#version 300 es
precision highp float;
const vec2 POS[3] = vec2[3](
  vec2(-1.0, -1.0),
  vec2( 3.0, -1.0),
  vec2(-1.0,  3.0)
);
out vec2 vUv;
void main() {
  vec2 p = POS[gl_VertexID];
  vUv = p * 0.5 + 0.5;
  gl_Position = vec4(p, 0.0, 1.0);
}
`;

const FRAG_SRC = `#version 300 es
precision highp float;

in vec2 vUv;
out vec4 fragColor;

uniform vec2 uRes;
uniform float uTime;
uniform float uDropWeight;     // 0..1 visibility of raymarched blood pool/drop
uniform float uDropY;          // normalized drop height above surface
uniform float uDropStretch;    // vertical elongation
uniform float uDropRadius;     // sphere radius
uniform float uRippleTime;     // seconds since drop hit surface (<0 before)
uniform float uCrownAmp;       // splash crown bounce intensity
uniform float uStudioGlow;     // atmospheric crimson floor glow
uniform float uBeatPulse;      // 0..1 punch on beat/kick
uniform float uShockAmt;       // 0..1 radial shockwave distortion
uniform float uShockRad;       // shockwave radius in uv space
uniform float uChroma;         // 0..1 chromatic glow split
uniform float uImplode;        // 0..1 inward suction lens for ending
uniform float uEndHalo;        // 0..1 glowing aura behind final logo
uniform float uFogShift;       // slow drift seed

// Fast deterministic hash
float hash21(vec2 p) {
  p = fract(p * vec2(123.34, 456.21));
  p += dot(p, p + 45.32);
  return fract(p.x * p.y);
}

float noise(vec2 p) {
  vec2 i = floor(p);
  vec2 f = fract(p);
  vec2 u = f * f * (3.0 - 2.0 * f);
  return mix(
    mix(hash21(i + vec2(0.0, 0.0)), hash21(i + vec2(1.0, 0.0)), u.x),
    mix(hash21(i + vec2(0.0, 1.0)), hash21(i + vec2(1.0, 1.0)), u.x),
    u.y
  );
}

float fbm(vec2 p) {
  float v = 0.0;
  float a = 0.5;
  mat2 rot = mat2(0.80, -0.60, 0.60, 0.80);
  for (int i = 0; i < 4; i++) {
    v += a * noise(p);
    p = rot * p * 2.03 + 17.1;
    a *= 0.5;
  }
  return v;
}

float smin(float a, float b, float k) {
  float h = clamp(0.5 + 0.5 * (b - a) / k, 0.0, 1.0);
  return mix(b, a, h) - k * h * (1.0 - h);
}

// Analytical blood surface wave height
float poolHeight(vec2 xz) {
  float r = length(xz);
  float h = 0.0;
  if (uRippleTime >= 0.0) {
    float rt = uRippleTime;
    // Primary concentric wave packet
    float front = rt * 2.35;
    float env1 = exp(-pow(r - front, 2.0) / (0.28 + rt * 0.45)) * exp(-rt * 0.72);
    h += sin((r - front) * 14.0) * 0.14 * env1;
    // Secondary crisp ring
    float front2 = max(0.0, rt - 0.14) * 1.55;
    float env2 = exp(-pow(r - front2, 2.0) / (0.16 + rt * 0.25)) * exp(-rt * 0.95);
    h += sin((r - front2) * 20.0) * 0.07 * env2;
    // Central rebound crown spike (evokes Bloodshot frame 10!)
    float crownEnv = exp(-r * r * 6.5) * uCrownAmp;
    float ringCrown = exp(-pow(r - 0.48 - rt * 0.18, 2.0) * 26.0) * uCrownAmp * 0.85;
    h += crownEnv * 0.62 + ringCrown * 0.30;
  }
  // Micro liquid surface breathing
  h += (sin(xz.x * 2.2 + uTime * 0.8) * cos(xz.y * 2.0 - uTime * 0.6)) * 0.004;
  return h;
}

float mapDrop(vec3 p) {
  // Surface plane with ripples
  float dPlane = p.y - poolHeight(p.xz);

  // Falling / levitating glossy blood drop (teardrop stretched ellipsoid)
  vec3 q = p - vec3(0.0, uDropY, 0.0);
  // Crisp teardrop taper near top
  float taper = clamp(1.0 - max(q.y, 0.0) * 1.25, 0.42, 1.18);
  q.xz /= taper;
  q.y /= max(uDropStretch, 0.25);
  float dDrop = (length(q) - uDropRadius) * min(uDropStretch, 1.0) * 0.85;

  // Tiny rebound droplet sitting atop crown right after impact
  float d = uRippleTime < 0.0 ? min(dPlane, dDrop) : smin(dPlane, dDrop, 0.18);
  if (uCrownAmp > 0.06) {
    vec3 qb = p - vec3(0.0, 0.50 + 0.28 * uCrownAmp, 0.0);
    float dBead = length(qb) - (0.075 + 0.035 * uCrownAmp);
    d = smin(d, dBead, 0.14);
  }
  return d;
}

vec3 calcNormal(vec3 p) {
  const vec2 e = vec2(0.004, 0.0);
  return normalize(vec3(
    mapDrop(p + e.xyy) - mapDrop(p - e.xyy),
    mapDrop(p + e.yxy) - mapDrop(p - e.yxy),
    mapDrop(p + e.yyx) - mapDrop(p - e.yyx)
  ));
}

// Render raymarched blood pool scene
vec3 renderBloodScene(vec2 uv) {
  vec2 p = (uv - 0.5) * vec2(uRes.x / uRes.y, 1.0);
  // Cinematic low camera looking slightly across the obsidian mirror surface
  vec3 ro = vec3(0.0, 1.48, 4.45);
  vec3 ta = vec3(0.0, 0.34, 0.0);
  vec3 ww = normalize(ta - ro);
  vec3 uu = normalize(cross(ww, vec3(0.0, 1.0, 0.0)));
  vec3 vv = cross(uu, ww);
  vec3 rd = normalize(p.x * uu + p.y * vv + 2.05 * ww);

  // Dark studio sky/backdrop glow behind horizon (keep deep obsidian black, never flat washed red!)
  float horiz = exp(-pow(p.y + 0.14, 2.0) * 26.0);
  float centerGlow = exp(-length(p - vec2(0.0, -0.02)) * 2.65);
  vec3 bg = vec3(0.003, 0.0005, 0.001);
  bg += vec3(0.24, 0.010, 0.018) * horiz * (0.28 + 0.56 * uCrownAmp + 0.20 * uBeatPulse);
  bg += vec3(0.46, 0.020, 0.032) * centerGlow * (0.08 + 0.72 * uCrownAmp);
  // Subtle crimson softbox glow right behind the falling blood drop so its obsidian silhouette pops cleanly
  float dropHalo = uRippleTime < 0.0 ? exp(-length(p - vec2(0.0, clamp(uDropY * 0.36 - 0.04, 0.0, 0.44))) * 3.4) * 0.34 : 0.0;
  bg += vec3(0.68, 0.030, 0.048) * dropHalo;

  float t = 0.0;
  float hit = 0.0;
  for (int i = 0; i < 64; i++) {
    vec3 pos = ro + rd * t;
    float d = mapDrop(pos);
    if (d < 0.003) { hit = 1.0; break; }
    if (t > 12.0) break;
    t += max(d * 0.78, 0.01);
  }

  vec3 col = bg;
  if (hit > 0.5) {
    vec3 pos = ro + rd * t;
    vec3 n = calcNormal(pos);
    vec3 v = -rd;
    float ndv = clamp(dot(n, v), 0.0, 1.0);
    float fres = pow(1.0 - ndv, 4.2);

    // Key crimson overhead strip light + hot rim back light
    vec3 lKey = normalize(vec3(0.5, 1.8, 1.2));
    vec3 lRim = normalize(vec3(-0.3, 0.8, -1.6));
    vec3 lTop = normalize(vec3(0.0, 2.2, 0.3));

    vec3 h1 = normalize(lKey + v);
    vec3 h2 = normalize(lRim + v);
    vec3 h3 = normalize(lTop + v);

    float spec1 = pow(max(dot(n, h1), 0.0), 110.0);
    float spec2 = pow(max(dot(n, h2), 0.0), 42.0);
    float spec3 = pow(max(dot(n, h3), 0.0), 220.0);

    // Deep glossy blood body color + subsurface crimson rim (keep calm pool mirror-black!)
    vec3 base = vec3(0.012, 0.001, 0.002);
    float dropMask = smoothstep(0.02, 0.22, pos.y);
    float rippleActivity = uRippleTime >= 0.0 ? clamp(0.45 + 0.55 * uCrownAmp + exp(-uRippleTime * 0.55) * 0.4, 0.0, 1.0) : 0.0;
    float sss = pow(clamp(dot(n, lRim) * 0.5 + 0.5, 0.0, 1.0), 2.8) * (1.0 - ndv * 0.45);
    float litWeight = max(dropMask, rippleActivity * 0.92);

    col = base;
    col += vec3(1.0, 0.055, 0.09) * sss * (0.06 + litWeight * 1.35);
    col += vec3(1.0, 0.11, 0.15) * fres * (0.12 + litWeight * 1.25);
    col += vec3(1.0, 0.24, 0.27) * spec2 * (0.18 + litWeight * 1.45);
    col += vec3(1.0, 0.88, 0.88) * spec1 * (0.28 + litWeight * 1.35);
    col += vec3(1.0, 0.96, 0.96) * spec3 * (0.35 + litWeight * 1.05);

    // Distance fog into pitch black obsidian studio
    float fog = 1.0 - exp(-t * 0.24);
    col = mix(col, bg, clamp(fog, 0.0, 1.0));
  }
  return col;
}

// Continuous dark crimson volumetric studio backdrop (connects every act!)
vec3 renderStudio(vec2 uv) {
  vec2 p = (uv - 0.5) * vec2(uRes.x / uRes.y, 1.0);

  // Pitch obsidian base
  vec3 col = vec3(0.005, 0.001, 0.002);

  // Slow volumetric drifting crimson nebula
  vec2 fp = p * 2.1 + vec2(uFogShift * 0.08, -uTime * 0.05);
  float f1 = fbm(fp);
  float f2 = fbm(fp * 1.85 - vec2(uTime * 0.04, uFogShift * 0.12));
  float mist = smoothstep(0.28, 0.88, f1 * 0.65 + f2 * 0.45);

  // Subtle horizon line reflection glow at y = -0.23 (matches DOM #horizon-line at 790px)
  float horizDist = abs(p.y + 0.231);
  float horizGlow = exp(-horizDist * 7.5) * (0.28 + 0.18 * uBeatPulse) * uStudioGlow;
  float horizTight = exp(-horizDist * 48.0) * 0.34 * uStudioGlow;
  col += vec3(0.75, 0.04, 0.065) * horizGlow * (0.55 + 0.45 * mist);
  col += vec3(1.0, 0.12, 0.16) * horizTight;

  // Perspective subtle floor grid beneath horizon (very dark & classy, branch-safe AA)
  if (p.y < -0.231) {
    float floorY = -0.231 - p.y;
    vec2 floorUv = vec2(p.x / (floorY + 0.06), 1.0 / (floorY + 0.06));
    float lw = 0.022 + floorY * 0.04;
    float gx = 1.0 - smoothstep(0.0, lw, abs(fract(floorUv.x * 0.85 - 0.5) - 0.5));
    float gz = 1.0 - smoothstep(0.0, lw * 1.4, abs(fract(floorUv.y * 0.42 - uTime * 0.25) - 0.5));
    float grid = max(gx, gz);
    float floorFade = exp(-floorY * 2.8) * smoothstep(0.0, 0.06, floorY);
    col += vec3(0.65, 0.04, 0.07) * grid * floorFade * 0.20 * uStudioGlow;
    // Soft crimson floor bounce
    col += vec3(0.22, 0.012, 0.02) * exp(-abs(p.x) * 1.4) * exp(-floorY * 4.0) * uStudioGlow;
  }

  // Atmospheric center crimson breathing halo (subtle behind acts, epic behind end card)
  float rad = length(vec2(p.x * 0.72, p.y * 1.05));
  float breath = 0.92 + 0.08 * sin(uTime * 1.6);
  float studioPool = exp(-rad * 1.95) * (0.12 + 0.10 * uBeatPulse) * uStudioGlow;
  col += vec3(0.62, 0.028, 0.048) * studioPool * (0.55 + 0.45 * mist);

  // End-card anamorphic crimson halo & horizontal streak
  if (uEndHalo > 0.001) {
    float eHalo = exp(-rad * 1.85) * uEndHalo * breath;
    float eStreak = exp(-abs(p.y - 0.02) * 32.0) * exp(-abs(p.x) * 1.25) * uEndHalo;
    col += vec3(0.88, 0.055, 0.085) * eHalo * 0.42;
    col += vec3(1.0, 0.14, 0.18) * eStreak * 0.48;
  }

  return col;
}

void main() {
  vec2 uv = vUv;
  vec2 centered = uv - 0.5;
  float dist = length(centered * vec2(uRes.x / uRes.y, 1.0));

  // Shockwave lens warp on thunder shatter / beat drops
  if (uShockAmt > 0.001) {
    float ring = exp(-pow(dist - uShockRad, 2.0) * 180.0);
    uv += normalize(centered + vec2(1e-5)) * ring * uShockAmt * 0.024;
  }

  // Implosion suction warp for ending collapse
  if (uImplode > 0.001) {
    float pull = uImplode * exp(-dist * 1.2) * 0.16;
    uv = 0.5 + (uv - 0.5) * (1.0 - pull);
  }

  // Compute color with optional subtle RGB chromatic aberration burst
  vec3 col = vec3(0.0);
  if (uChroma > 0.002) {
    vec2 dir = normalize(centered + vec2(1e-5));
    float off = uChroma * 0.0065 * (0.4 + dist);
    vec3 sR = mix(renderStudio(uv + dir * off), renderBloodScene(uv + dir * off), uDropWeight);
    vec3 sG = mix(renderStudio(uv),             renderBloodScene(uv),             uDropWeight);
    vec3 sB = mix(renderStudio(uv - dir * off), renderBloodScene(uv - dir * off), uDropWeight);
    col = vec3(sR.r, sG.g, sB.b);
  } else {
    vec3 studio = renderStudio(uv);
    vec3 blood = uDropWeight > 0.002 ? renderBloodScene(uv) : vec3(0.0);
    col = mix(studio, blood, uDropWeight);
  }

  // Ultra-subtle cinema CRT scanline texture
  float scan = 0.975 + 0.025 * sin(uv.y * uRes.y * 3.14159);
  col *= scan;

  // ACES-inspired soft highlight rolloff so crimson stays rich & velvety
  col = (col * (2.51 * col + 0.03)) / (col * (2.43 * col + 0.59) + 0.14);
  col = pow(max(col, 0.0), vec3(0.95));

  // Fine animated film grain (eliminates 8-bit dark banding completely!)
  float grain = (hash21(uv * uRes + fract(uTime * 17.31) * 511.0) - 0.5) * 0.022;
  col += grain;

  fragColor = vec4(clamp(col, 0.0, 1.0), 1.0);
}
`;

function compileShader(gl, type, source) {
  const s = gl.createShader(type);
  gl.shaderSource(s, source);
  gl.compileShader(s);
  if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) {
    const info = gl.getShaderInfoLog(s);
    gl.deleteShader(s);
    throw new Error('Shader compile failed: ' + info);
  }
  return s;
}

export class StudioShader {
  constructor(canvas) {
    const gl = canvas.getContext('webgl2', {
      antialias: false,
      alpha: false,
      depth: false,
      stencil: false,
      preserveDrawingBuffer: true,
      powerPreference: 'high-performance'
    });
    if (!gl) throw new Error('WebGL2 unavailable');
    this.gl = gl;

    const vs = compileShader(gl, gl.VERTEX_SHADER, VERT_SRC);
    const fs = compileShader(gl, gl.FRAGMENT_SHADER, FRAG_SRC);
    const prog = gl.createProgram();
    gl.attachShader(prog, vs);
    gl.attachShader(prog, fs);
    gl.linkProgram(prog);
    if (!gl.getProgramParameter(prog, gl.LINK_STATUS)) {
      throw new Error('Program link failed: ' + gl.getProgramInfoLog(prog));
    }
    this.prog = prog;
    gl.useProgram(prog);

    this.vao = gl.createVertexArray();
    gl.bindVertexArray(this.vao);

    this.u = {
      uRes: gl.getUniformLocation(prog, 'uRes'),
      uTime: gl.getUniformLocation(prog, 'uTime'),
      uDropWeight: gl.getUniformLocation(prog, 'uDropWeight'),
      uDropY: gl.getUniformLocation(prog, 'uDropY'),
      uDropStretch: gl.getUniformLocation(prog, 'uDropStretch'),
      uDropRadius: gl.getUniformLocation(prog, 'uDropRadius'),
      uRippleTime: gl.getUniformLocation(prog, 'uRippleTime'),
      uCrownAmp: gl.getUniformLocation(prog, 'uCrownAmp'),
      uStudioGlow: gl.getUniformLocation(prog, 'uStudioGlow'),
      uBeatPulse: gl.getUniformLocation(prog, 'uBeatPulse'),
      uShockAmt: gl.getUniformLocation(prog, 'uShockAmt'),
      uShockRad: gl.getUniformLocation(prog, 'uShockRad'),
      uChroma: gl.getUniformLocation(prog, 'uChroma'),
      uImplode: gl.getUniformLocation(prog, 'uImplode'),
      uEndHalo: gl.getUniformLocation(prog, 'uEndHalo'),
      uFogShift: gl.getUniformLocation(prog, 'uFogShift'),
    };
  }

  render(params) {
    const gl = this.gl;
    gl.viewport(0, 0, 1920, 1080);
    gl.useProgram(this.prog);
    gl.bindVertexArray(this.vao);
    gl.uniform2f(this.u.uRes, 1920, 1080);
    gl.uniform1f(this.u.uTime, params.time ?? 0);
    gl.uniform1f(this.u.uDropWeight, params.dropWeight ?? 0);
    gl.uniform1f(this.u.uDropY, params.dropY ?? 2.2);
    gl.uniform1f(this.u.uDropStretch, params.dropStretch ?? 1.4);
    gl.uniform1f(this.u.uDropRadius, params.dropRadius ?? 0.24);
    gl.uniform1f(this.u.uRippleTime, params.rippleTime ?? -1);
    gl.uniform1f(this.u.uCrownAmp, params.crownAmp ?? 0);
    gl.uniform1f(this.u.uStudioGlow, params.studioGlow ?? 1);
    gl.uniform1f(this.u.uBeatPulse, params.beatPulse ?? 0);
    gl.uniform1f(this.u.uShockAmt, params.shockAmt ?? 0);
    gl.uniform1f(this.u.uShockRad, params.shockRad ?? 0.2);
    gl.uniform1f(this.u.uChroma, params.chroma ?? 0);
    gl.uniform1f(this.u.uImplode, params.implode ?? 0);
    gl.uniform1f(this.u.uEndHalo, params.endHalo ?? 0);
    gl.uniform1f(this.u.uFogShift, params.fogShift ?? 0);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
  }
}
