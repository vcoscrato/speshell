// Takes the page's pictures, for screens without the live desktop: node site/pictures.mjs BROWSER [NAME…]
// BROWSER is a Chromium with WebGL; the site must be built.
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';

const here = import.meta.dirname;
const site = path.join(here, '../target/site/out');
const pictures = path.join(here, 'page/pictures');
const [browser, ...only] = process.argv.slice(2);
const TYPES = { html: 'text/html', js: 'text/javascript', css: 'text/css', wasm: 'application/wasm', svg: 'image/svg+xml', jpg: 'image/jpeg' };

/** Where each part shows, in a square of the screen. */
const TAKES = {
  welcome: { part: 'launcher', x: 180 },
  launcher: { x: 180 },
  dashboard: { x: 0, width: 944, side: 944 },
  clipboard: { x: 180 },
  notes: { x: 360 },
  calendar: { x: 180 },
  weather: { x: 180 },
  dictation: { x: 360, after: 5200 },
  sound: { x: 360 },
  wifi: { x: 360 },
  lock: { x: 180 },
  yours: { x: 180, after: 3500 },
};
const [WIDTH, SIDE] = [1080, 720];

const sleep = (ms) => new Promise((done) => setTimeout(done, ms));
const server = http.createServer((request, answer) => {
  const name = path.join(site, new URL(request.url, 'http://site').pathname.replace(/\/$/, '/index.html'));
  if (!fs.existsSync(name)) return answer.writeHead(404).end();
  answer.writeHead(200, { 'content-type': TYPES[name.split('.').pop()] ?? 'application/octet-stream' });
  fs.createReadStream(name).pipe(answer);
});
await new Promise((done) => server.listen(0, '127.0.0.1', done));
const profile = fs.mkdtempSync(path.join(os.tmpdir(), 'speshell-pictures-'));
const flags = ['--headless=new', '--remote-debugging-port=0', '--no-first-run', '--mute-audio', '--hide-scrollbars', '--ignore-gpu-blocklist', '--use-angle=vulkan'];
const chromium = spawn(browser, [...flags, '--user-data-dir=' + profile, 'about:blank'], { stdio: ['ignore', 'ignore', 'pipe'] });
const port = await new Promise((done) => chromium.stderr.on('data', (line) => {
  const at = String(line).match(/ws:\/\/[^:]+:(\d+)/);
  if (at) done(at[1]);
}));
const tab = (await (await fetch(`http://127.0.0.1:${port}/json`)).json()).find((t) => t.type === 'page');
const socket = new WebSocket(tab.webSocketDebuggerUrl);
await new Promise((done) => (socket.onopen = done));
const asked = new Map();
socket.onmessage = ({ data }) => {
  const { id, result, error } = JSON.parse(data);
  const reply = asked.get(id);
  asked.delete(id);
  if (reply) error ? reply.reject(new Error(error.message)) : reply.resolve(result);
};
let last = 0;
const call = (method, params = {}) => new Promise((resolve, reject) => {
  asked.set(++last, { resolve, reject });
  socket.send(JSON.stringify({ id: last, method, params }));
});
async function run(expression) {
  const { result, exceptionDetails } = await call('Runtime.evaluate', { expression, awaitPromise: true });
  if (exceptionDetails) throw new Error(exceptionDetails.exception?.description || exceptionDetails.text);
  return result.value;
}

async function capture(name, { part = name, x, width = WIDTH, side = SIDE, after = 1800 }) {
  await call('Emulation.setDeviceMetricsOverride', { width, height: side, deviceScaleFactor: 1080 / side, mobile: false });
  await call('Page.navigate', { url: `http://127.0.0.1:${server.address().port}/` });
  const deadline = Date.now() + 30000;
  while (!(await run('document.documentElement.classList.contains("ready")'))) {
    if (Date.now() > deadline) throw new Error(`${name}: the live desktop did not start within 30 seconds. Check WebGL and the site build.`);
    await sleep(100);
  }
  await sleep(800);
  // The windows, without the page's own.
  await run('document.querySelectorAll(".card").forEach((card) => (card.style.visibility = "hidden"))');
  await run(`for (let n = ${part === 'yours' ? 2 : 1}; n--;) document.dispatchEvent(new KeyboardEvent('keydown', { key: 'PageDown' }))`);
  await sleep(1200);
  if (part === 'yours') {
    await run(`document.querySelector('[data-theme-id=water]').click();
      for (const key of ['width', 'margin', 'outline']) document.querySelector(\`[data-key=\${key}]\`).click()`);
  } else {
    // It is what there is instead of the bar.
    if (part === 'dashboard') await run('document.querySelector("[data-key=enabled]").click()');
    await sleep(600);
    await run(`document.querySelector('[data-part=${part}]').click()`);
  }
  await sleep(after);
  const { data } = await call('Page.captureScreenshot', { format: 'jpeg', quality: 82, clip: { x, y: 0, width: side, height: side, scale: 1 } });
  fs.writeFileSync(path.join(pictures, name + '.jpg'), Buffer.from(data, 'base64'));
  console.log(name);
}

try {
  fs.mkdirSync(pictures, { recursive: true });
  await sleep(3500);
  for (const [name, take] of Object.entries(TAKES)) {
    if (!only.length || only.includes(name)) await capture(name, take);
  }
} finally {
  socket.close();
  chromium.kill();
  await sleep(300);
  fs.rmSync(profile, { recursive: true, force: true });
  server.close();
}
