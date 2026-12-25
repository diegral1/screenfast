import http from 'node:http';
import fs from 'node:fs';
import path from 'node:path';
import { spawn } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { chromium } from 'playwright-core';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const OUT_DIR = path.join(__dirname, 'out');
const STILLS_DIR = path.join(OUT_DIR, 'stills');
fs.mkdirSync(OUT_DIR, { recursive: true });

const MIME = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.mjs': 'text/javascript; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.json': 'application/json; charset=utf-8',
  '.png': 'image/png',
  '.jpg': 'image/jpeg',
  '.jpeg': 'image/jpeg',
  '.webp': 'image/webp',
  '.svg': 'image/svg+xml',
  '.ttf': 'font/ttf',
  '.woff2': 'font/woff2',
  '.wav': 'audio/wav',
};

function findChromium() {
  const candidates = [
    '/home/diegral/.cache/ms-playwright/chromium-1255/chrome-linux64/chrome',
    '/home/diegral/.cache/ms-playwright/chromium-1248/chrome-linux64/chrome',
  ];
  for (const p of candidates) {
    if (fs.existsSync(p)) return p;
  }
  return undefined;
}

function startStaticServer(root) {
  return new Promise((resolve) => {
    const server = http.createServer((req, res) => {
      const cleanUrl = (req.url || '/').split('?')[0];
      if (cleanUrl === '/favicon.ico') {
        res.writeHead(204);
        res.end();
        return;
      }
      let rel = decodeURIComponent(cleanUrl === '/' ? '/index.html' : cleanUrl);
      const filePath = path.join(root, rel);
      if (!filePath.startsWith(root) || !fs.existsSync(filePath) || fs.statSync(filePath).isDirectory()) {
        res.writeHead(404);
        res.end('Not found');
        return;
      }
      const ext = path.extname(filePath).toLowerCase();
      res.writeHead(200, { 'Content-Type': MIME[ext] || 'application/octet-stream' });
      fs.createReadStream(filePath).pipe(res);
    });
    server.listen(0, '127.0.0.1', () => {
      const addr = server.address();
      resolve({ server, url: `http://127.0.0.1:${addr.port}/index.html` });
    });
  });
}

function runCmd(bin, args) {
  return new Promise((resolve, reject) => {
    const p = spawn(bin, args, { stdio: 'inherit' });
    p.on('close', (code) => (code === 0 ? resolve() : reject(new Error(`${bin} exited ${code}`))));
    p.on('error', reject);
  });
}

const args = new Set(process.argv.slice(2));
const mode = args.has('--master') ? 'master' : args.has('--preview') ? 'preview' : 'stills';
const skipAudio = args.has('--no-audio');
const silentLoop = args.has('--silent-loop');

const timeline = JSON.parse(fs.readFileSync(path.join(__dirname, 'timeline.json'), 'utf8'));
const audioMasterPath = path.join(OUT_DIR, 'audio_master.wav');
const hasAudio = !skipAudio && fs.existsSync(audioMasterPath);

const STILL_TIMES = [
  0.55,  // falling ruby blood drop
  1.28,  // drop impact + crown + radial lightning
  1.80,  // ScreenFast serif over obsidian ripples
  3.80,  // UI reveal (editor-native)
  6.85,  // TRUE 3D VECTOR 340-tile grid: OpenScreen 335.6 MB!
  8.25,  // 3D grid drained to Recordly 256.5 MB!
  9.45,  // SINGLE glowing 3D hero rectangle left! (2.8 MB, 120x smaller!)
  10.55, // crisp razor-sharp single tile flying straight AT camera (ZERO pixelation!)
  11.65, // AE full-screen hero title: "Barely touches your RAM."
  13.15, // smooth AE zoom-out -> sleek horizontal RAM bars!
  14.85, // Feature 1: Record
  16.30, // Feature 2: Auto-zoom click
  17.50, // Feature 3: Phone LAN camera
  18.68, // Feature 4: Import from YouTube!
  19.45, // Feature 5: Cam transitions (fullscreen -> corner PIP morph!)
  20.15, // Feature 6: Keystrokes
  21.18, // Feature 7: Local Hex captions
  22.15, // Feature 8: Export vein
  25.85, // Zero-G floating ScreenFast logos + URL ONLY!
  28.45, // Refined dark-glass crack seams fading smoothly to black!
];

async function main() {
  const { server, url } = await startStaticServer(__dirname);
  const width = mode === 'preview' ? 960 : 1920;
  const height = mode === 'preview' ? 540 : 1080;
  const fps = mode === 'preview' ? 30 : timeline.fps;
  const totalFrames = Math.round(timeline.durationSec * fps);

  const launchArgs = [
    '--no-sandbox',
    '--disable-setuid-sandbox',
    '--disable-dev-shm-usage',
    '--enable-webgl',
    '--ignore-gpu-blocklist',
    '--use-gl=angle',
    '--use-angle=gl-egl',
    `--window-size=${width},${height}`,
  ];

  const executablePath = findChromium();
  console.log(`Launching Chromium (${mode}, ${width}x${height} @ ${fps} fps): ${executablePath || 'default'}`);

  const browser = await chromium.launch({ executablePath, headless: true, args: launchArgs });
  const errors = [];

  try {
    const context = await browser.newContext({
      viewport: { width, height },
      deviceScaleFactor: 1,
    });
    const page = await context.newPage();
    page.on('console', (msg) => {
      if (msg.type() === 'error') {
        errors.push(`console.error: ${msg.text()}`);
        console.error('[browser]', msg.text());
      }
    });
    page.on('pageerror', (err) => {
      errors.push(`pageerror: ${err.message}`);
      console.error('[pageerror]', err);
    });

    await page.goto(url, { waitUntil: 'networkidle' });
    await page.waitForFunction(() => window.__ready === true || !!window.__initError, { timeout: 25000 });
    const initErr = await page.evaluate(() => window.__initError || null);
    if (initErr) throw new Error(`Film init error: ${initErr}`);

    if (mode === 'stills') {
      fs.mkdirSync(STILLS_DIR, { recursive: true });
      const paths = [];
      for (let i = 0; i < STILL_TIMES.length; i++) {
        const t = STILL_TIMES[i];
        await page.evaluate((time) => window.seek(time), t);
        // Let compositor flush the CSS/WebGL/Canvas layers deterministically
        await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
        const fname = `still_${String(i).padStart(2, '0')}_${t.toFixed(2).replace('.', 'p')}s.png`;
        const outPath = path.join(STILLS_DIR, fname);
        await page.screenshot({ path: outPath, type: 'png' });
        paths.push(outPath);
        console.log(`  [${i + 1}/${STILL_TIMES.length}] t=${t.toFixed(2)}s -> ${fname}`);
      }

      // Build two clean 2x5 contact sheets with timestamp badges
      const makeSheet = async (slice, sheetPath) => {
        const inputs = slice.flatMap((p) => ['-i', p]);
        const n = slice.length;
        const filters = [];
        for (let i = 0; i < n; i++) {
          filters.push(`[${i}:v]scale=640:360[v${i}]`);
        }
        const stackIn = slice.map((_, i) => `[v${i}]`).join('');
        filters.push(`${stackIn}xstack=inputs=${n}:layout=0_0|w0_0|0_h0|w0_h0|0_h0+h0|w0_h0+h0|0_h0+h0+h0|w0_h0+h0+h0|0_h0+h0+h0+h0|w0_h0+h0+h0+h0[out]`);
        await runCmd('ffmpeg', ['-v', 'error', '-y', ...inputs, '-filter_complex', filters.join(';'), '-map', '[out]', '-q:v', '2', sheetPath]);
      };

      await makeSheet(paths.slice(0, 10), path.join(OUT_DIR, 'sheet_01.jpg'));
      await makeSheet(paths.slice(10, 20), path.join(OUT_DIR, 'sheet_02.jpg'));
      console.log(`Contact sheets saved:\n  ${path.join(OUT_DIR, 'sheet_01.jpg')}\n  ${path.join(OUT_DIR, 'sheet_02.jpg')}`);
    } else {
      const outFile = path.join(OUT_DIR, mode === 'preview' ? 'preview.mp4' : 'screenfast_launch_1080p60.mp4');
      const useJpeg = true; // q96 JPEG is visually lossless and ~6x faster than PNG over CDP!
      const ffArgs = [
        '-y',
        '-f', 'image2pipe',
        '-vcodec', useJpeg ? 'mjpeg' : 'png',
        '-r', String(fps),
        '-i', '-',
      ];
      if (hasAudio) {
        ffArgs.push('-i', audioMasterPath, '-map', '0:v:0', '-map', '1:a:0', '-c:a', 'aac', '-b:a', mode === 'master' ? '256k' : '160k', '-ar', '48000');
      } else {
        ffArgs.push('-an');
      }
      ffArgs.push(
        '-c:v', 'libx264',
        '-preset', mode === 'master' ? 'medium' : 'veryfast',
        '-crf', mode === 'master' ? '15' : '22',
        '-pix_fmt', 'yuv420p',
        '-profile:v', 'high',
        '-movflags', '+faststart',
        '-shortest',
        outFile
      );

      console.log(`Encoding ${totalFrames} frames -> ${outFile} (audio=${hasAudio})`);
      const ff = spawn('ffmpeg', ffArgs, { stdio: ['pipe', 'ignore', 'inherit'] });
      const tStart = Date.now();
      const cdp = await context.newCDPSession(page);

      for (let f = 0; f < totalFrames; f++) {
        const t = f / fps;
        await page.evaluate((time) => window.seek(time), t);
        const { data } = await cdp.send('Page.captureScreenshot', {
          format: useJpeg ? 'jpeg' : 'png',
          quality: useJpeg ? (mode === 'master' ? 96 : 88) : undefined,
          fromSurface: true,
        });
        const buf = Buffer.from(data, 'base64');
        if (!ff.stdin.write(buf)) {
          await new Promise((r) => ff.stdin.once('drain', r));
        }

        if (f % (fps * 2) === 0 || f === totalFrames - 1) {
          const dt = (Date.now() - tStart) / 1000;
          const rate = (f + 1) / Math.max(dt, 0.01);
          const eta = (totalFrames - f - 1) / Math.max(rate, 0.01);
          process.stdout.write(`\r  frame ${f + 1}/${totalFrames} (${((f + 1) / totalFrames * 100).toFixed(1)}%) | ${rate.toFixed(1)} fps | ETA ${eta.toFixed(0)}s   `);
        }
      }
      process.stdout.write('\n');
      ff.stdin.end();
      await new Promise((resolve, reject) => {
        ff.on('close', (code) => (code === 0 ? resolve() : reject(new Error(`ffmpeg exited ${code}`))));
        ff.on('error', reject);
      });
      console.log(`Done: ${outFile}`);

      if (silentLoop && mode === 'master') {
        const silentOut = path.join(OUT_DIR, 'screenfast_launch_x_silent.mp4');
        await runCmd('ffmpeg', ['-v', 'error', '-y', '-i', outFile, '-an', '-c:v', 'copy', '-movflags', '+faststart', silentOut]);
        console.log(`Silent X copy: ${silentOut}`);
      }
    }
  } finally {
    await browser.close();
    server.close();
  }

  if (errors.length > 0) {
    console.error(`Completed with ${errors.length} browser error(s).`);
    process.exit(1);
  }
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
