// WebGL2 GLSL Studio Renderer v3
// - Raymarched glossy ruby blood drop & mirror-black obsidian ripples (used BOTH for Opening Hook AND Drop-Slam Bookend!)
// - Continuous volumetric obsidian-crimson studio atmosphere + perspective floor grid
// - Zero silly galaxies/black holes! Clean cinematic dimming control for the final glass-crack blackout.

const VERT_SRC = `#version 300 es
precision highp float;
const vec2 POS[3] = vec2[3](vec2(-1.0,-1.0), vec2(3.0,-1.0), vec2(-1.0,3.0));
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
uniform float uDropWeight;
uniform float uDropY;
uniform float uDropStretch;
uniform float uDropRadius;
uniform float uRippleTime;
uniform float uCrownAmp;
uniform float uStudioGlow;
uniform float uBeatPulse;
uniform float uShockAmt;
uniform float uShockRad;
uniform float uChroma;
uniform float uEndHalo;
uniform float uFogShift;

float hash21(vec2 p) {
  p = fract(p * vec2(123.34, 456.21));
  p += dot(p, p + 45.32);
  return fract(p.x * p.y);
}
float noise(vec2 p) {
  vec2 i = floor(p), f = fract(p);
  vec2 u = f * f * (3.0 - 2.0 * f);
  return mix(
    mix(hash21(i), hash21(i + vec2(1.0, 0.0)), u.x),
    mix(hash21(i + vec2(0.0, 1.0)), hash21(i + vec2(1.0, 1.0)), u.x),
    u.y
  );
}
float fbm(vec2 p) {
  float v = 0.0, a = 0.5;
  mat2 rot = mat2(0.80, -0.60, 0.60, 0.80);
  for (int i = 0; i < 4; i++) { v += a * noise(p); p = rot * p * 2.04 + 17.1; a *= 0.5; }
  return v;
}
float smin(float a, float b, float k) {
  float h = clamp(0.5 + 0.5 * (b - a) / k, 0.0, 1.0);
  return mix(b, a, h) - k * h * (1.0 - h);
}

float poolHeight(vec2 xz) {
  float r = length(xz);
  float h = 0.0;
  if (uRippleTime >= 0.0) {
    float rt = uRippleTime;
    float front = rt * 2.35;
    float env1 = exp(-pow(r - front, 2.0) / (0.28 + rt * 0.45)) * exp(-rt * 0.72);
    h += sin((r - front) * 14.0) * 0.14 * env1;
    float front2 = max(0.0, rt - 0.14) * 1.55;
    float env2 = exp(-pow(r - front2, 2.0) / (0.16 + rt * 0.25)) * exp(-rt * 0.95);
    h += sin((r - front2) * 20.0) * 0.07 * env2;
    h += exp(-r * r * 6.5) * uCrownAmp * 0.62 + exp(-pow(r - 0.48 - rt * 0.18, 2.0) * 26.0) * uCrownAmp * 0.26;
  }
  h += (sin(xz.x * 2.2 + uTime * 0.8) * cos(xz.y * 2.0 - uTime * 0.6)) * 0.004;
  return h;
}

float mapDrop(vec3 p) {
  float dPlane = p.y - poolHeight(p.xz);
  vec3 q = p - vec3(0.0, uDropY, 0.0);
  float taper = clamp(1.0 - max(q.y, 0.0) * 1.25, 0.42, 1.18);
  q.xz /= taper;
  q.y /= max(uDropStretch, 0.25);
  float dDrop = (length(q) - uDropRadius) * min(uDropStretch, 1.0) * 0.85;
  float d = uRippleTime < 0.0 ? min(dPlane, dDrop) : smin(dPlane, dDrop, 0.18);
  if (uCrownAmp > 0.06) {
    vec3 qb = p - vec3(0.0, 0.50 + 0.28 * uCrownAmp, 0.0);
    d = smin(d, length(qb) - (0.075 + 0.035 * uCrownAmp), 0.14);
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

vec3 renderBloodScene(vec2 uv) {
  vec2 p = (uv - 0.5) * vec2(uRes.x / uRes.y, 1.0);
  vec3 ro = vec3(0.0, 1.48, 4.45);
  vec3 ta = vec3(0.0, 0.34, 0.0);
  vec3 ww = normalize(ta - ro);
  vec3 uu = normalize(cross(ww, vec3(0.0, 1.0, 0.0)));
  vec3 vv = cross(uu, ww);
  vec3 rd = normalize(p.x * uu + p.y * vv + 2.05 * ww);

  float horiz = exp(-pow(p.y + 0.14, 2.0) * 26.0);
  float centerGlow = exp(-length(p - vec2(0.0, -0.02)) * 2.65);
  vec3 bg = vec3(0.003, 0.0005, 0.001);
  bg += vec3(0.24, 0.010, 0.018) * horiz * (0.28 + 0.56 * uCrownAmp + 0.20 * uBeatPulse);
  bg += vec3(0.46, 0.020, 0.032) * centerGlow * (0.08 + 0.72 * uCrownAmp);
  float dropHalo = uRippleTime < 0.0 ? exp(-length(p - vec2(0.0, clamp(uDropY * 0.36 - 0.04, 0.0, 0.44))) * 3.4) * 0.34 : 0.0;
  bg += vec3(0.68, 0.030, 0.048) * dropHalo;

  float t = 0.0, hit = 0.0;
  for (int i = 0; i < 64; i++) {
    float d = mapDrop(ro + rd * t);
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
    vec3 lKey = normalize(vec3(0.5, 1.8, 1.2));
    vec3 lRim = normalize(vec3(-0.3, 0.8, -1.6));
    vec3 lTop = normalize(vec3(0.0, 2.2, 0.3));
    float spec1 = pow(max(dot(n, normalize(lKey + v)), 0.0), 110.0);
    float spec2 = pow(max(dot(n, normalize(lRim + v)), 0.0), 42.0);
    float spec3 = pow(max(dot(n, normalize(lTop + v)), 0.0), 220.0);
    float dropMask = smoothstep(0.02, 0.22, pos.y);
    float rippleActivity = uRippleTime >= 0.0 ? clamp(0.45 + 0.55 * uCrownAmp + exp(-uRippleTime * 0.55) * 0.4, 0.0, 1.0) : 0.0;
    float sss = pow(clamp(dot(n, lRim) * 0.5 + 0.5, 0.0, 1.0), 2.8) * (1.0 - ndv * 0.45);
    float litWeight = max(dropMask, rippleActivity * 0.92);
    col = vec3(0.012, 0.001, 0.002);
    col += vec3(1.0, 0.055, 0.09) * sss * (0.06 + litWeight * 1.35);
    col += vec3(1.0, 0.11, 0.15) * fres * (0.12 + litWeight * 1.25);
    col += vec3(1.0, 0.24, 0.27) * spec2 * (0.18 + litWeight * 1.45);
    col += vec3(1.0, 0.88, 0.88) * spec1 * (0.28 + litWeight * 1.35);
    col += vec3(1.0, 0.96, 0.96) * spec3 * (0.35 + litWeight * 1.05);
    col = mix(col, bg, clamp(1.0 - exp(-t * 0.24), 0.0, 1.0));
  }
  return col;
}

vec3 renderStudio(vec2 uv) {
  vec2 p = (uv - 0.5) * vec2(uRes.x / uRes.y, 1.0);
  vec3 col = vec3(0.004, 0.001, 0.002);
  vec2 fp = p * 2.1 + vec2(uFogShift * 0.08, -uTime * 0.05);
  float mist = smoothstep(0.28, 0.88, fbm(fp) * 0.65 + fbm(fp * 1.85 - vec2(uTime * 0.04, uFogShift * 0.12)) * 0.45);

  float horizDist = abs(p.y + 0.27);
  col += vec3(0.75, 0.04, 0.065) * exp(-horizDist * 7.8) * (0.28 + 0.18 * uBeatPulse) * uStudioGlow * (0.55 + 0.45 * mist);
  col += vec3(1.0, 0.12, 0.16) * exp(-horizDist * 52.0) * 0.34 * uStudioGlow;

  if (p.y < -0.27) {
    float floorY = -0.27 - p.y;
    vec2 floorUv = vec2(p.x / (floorY + 0.06), 1.0 / (floorY + 0.06));
    float lw = 0.022 + floorY * 0.04;
    float gx = 1.0 - smoothstep(0.0, lw, abs(fract(floorUv.x * 0.85 - 0.5) - 0.5));
    float gz = 1.0 - smoothstep(0.0, lw * 1.4, abs(fract(floorUv.y * 0.42 - uTime * 0.25) - 0.5));
    float floorFade = exp(-floorY * 2.8) * smoothstep(0.0, 0.06, floorY);
    col += vec3(0.65, 0.04, 0.07) * max(gx, gz) * floorFade * 0.20 * uStudioGlow;
    col += vec3(0.22, 0.012, 0.02) * exp(-abs(p.x) * 1.4) * exp(-floorY * 4.0) * uStudioGlow;
  }

  float rad = length(vec2(p.x * 0.72, p.y * 1.05));
  float breath = 0.92 + 0.08 * sin(uTime * 1.6);
  col += vec3(0.62, 0.028, 0.048) * exp(-rad * 1.95) * (0.12 + 0.10 * uBeatPulse) * uStudioGlow * (0.55 + 0.45 * mist);

  if (uEndHalo > 0.001) {
    col += vec3(0.90, 0.055, 0.085) * exp(-rad * 1.75) * uEndHalo * breath * 0.46;
    col += vec3(1.0, 0.14, 0.18) * exp(-abs(p.y - 0.01) * 34.0) * exp(-abs(p.x) * 1.2) * uEndHalo * 0.52;
  }
  return col;
}

vec3 sampleWorld(vec2 uv) {
  return uDropWeight > 0.002 ? mix(renderStudio(uv), renderBloodScene(uv), uDropWeight) : renderStudio(uv);
}

void main() {
  vec2 uv = vUv;
  vec2 centered = uv - 0.5;
  float dist = length(centered * vec2(uRes.x / uRes.y, 1.0));
  if (uShockAmt > 0.001) {
    float ring = exp(-pow(dist - uShockRad, 2.0) * 180.0);
    uv += normalize(centered + vec2(1e-5)) * ring * uShockAmt * 0.026;
  }
  vec3 col;
  if (uChroma > 0.002) {
    vec2 dir = normalize(centered + vec2(1e-5));
    float off = uChroma * 0.0068 * (0.4 + dist);
    col = vec3(sampleWorld(uv + dir * off).r, sampleWorld(uv).g, sampleWorld(uv - dir * off).b);
  } else {
    col = sampleWorld(uv);
  }
  col *= (0.976 + 0.024 * sin(uv.y * uRes.y * 3.14159));
  col = (col * (2.51 * col + 0.03)) / (col * (2.43 * col + 0.59) + 0.14);
  col = pow(max(col, 0.0), vec3(0.95));
  col += (hash21(uv * uRes + fract(uTime * 17.31) * 511.0) - 0.5) * 0.020;
  fragColor = vec4(clamp(col, 0.0, 1.0), 1.0);
}
`;

function compileShader(gl, type, source) {
  const s = gl.createShader(type);
  gl.shaderSource(s, source);
  gl.compileShader(s);
  if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw new Error('Shader compile failed: ' + gl.getShaderInfoLog(s));
  return s;
}

export class StudioShader {
  constructor(canvas) {
    const gl = canvas.getContext('webgl2', { antialias: false, alpha: false, depth: false, stencil: false, preserveDrawingBuffer: true, powerPreference: 'high-performance' });
    if (!gl) throw new Error('WebGL2 unavailable');
    this.gl = gl;
    const prog = gl.createProgram();
    gl.attachShader(prog, compileShader(gl, gl.VERTEX_SHADER, VERT_SRC));
    gl.attachShader(prog, compileShader(gl, gl.FRAGMENT_SHADER, FRAG_SRC));
    gl.linkProgram(prog);
    if (!gl.getProgramParameter(prog, gl.LINK_STATUS)) throw new Error('Program link failed: ' + gl.getProgramInfoLog(prog));
    this.prog = prog;
    gl.useProgram(prog);
    this.vao = gl.createVertexArray();
    gl.bindVertexArray(this.vao);
    const names = ['uRes','uTime','uDropWeight','uDropY','uDropStretch','uDropRadius','uRippleTime','uCrownAmp','uStudioGlow','uBeatPulse','uShockAmt','uShockRad','uChroma','uEndHalo','uFogShift'];
    this.u = Object.fromEntries(names.map((n) => [n, gl.getUniformLocation(prog, n)]));
  }
  render(p) {
    const gl = this.gl;
    gl.viewport(0, 0, 1920, 1080);
    gl.useProgram(this.prog);
    gl.bindVertexArray(this.vao);
    gl.uniform2f(this.u.uRes, 1920, 1080);
    gl.uniform1f(this.u.uTime, p.time ?? 0);
    gl.uniform1f(this.u.uDropWeight, p.dropWeight ?? 0);
    gl.uniform1f(this.u.uDropY, p.dropY ?? 1.2);
    gl.uniform1f(this.u.uDropStretch, p.dropStretch ?? 1.3);
    gl.uniform1f(this.u.uDropRadius, p.dropRadius ?? 0.21);
    gl.uniform1f(this.u.uRippleTime, p.rippleTime ?? -1);
    gl.uniform1f(this.u.uCrownAmp, p.crownAmp ?? 0);
    gl.uniform1f(this.u.uStudioGlow, p.studioGlow ?? 1);
    gl.uniform1f(this.u.uBeatPulse, p.beatPulse ?? 0);
    gl.uniform1f(this.u.uShockAmt, p.shockAmt ?? 0);
    gl.uniform1f(this.u.uShockRad, p.shockRad ?? 0.2);
    gl.uniform1f(this.u.uChroma, p.chroma ?? 0);
    gl.uniform1f(this.u.uEndHalo, p.endHalo ?? 0);
    gl.uniform1f(this.u.uFogShift, p.fogShift ?? 0);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
  }
}
