#!/usr/bin/env node
// Capturing from an OEP probe in the built app (dist/) in a headless Chrome, with no hardware: the probe is
// oep-client-python's virtual bench over TCP, and the page's WebUSB is stood in for by a few lines put before the core
// worker's script (`FAKE`): a device whose IN transfers are what the bench sends (this server passes it on) and whose
// OUT transfers go to it. Everything after `navigator.usb` is the app's own: web/src/usb.ts, the Rust client in wasm
// suspended while it waits, the core answering meanwhile.
//
//   node tools/webusb.mjs [--python PATH] [--chrome PATH] [--shot DIR] [--only given,oneshot,stream,unplug,reload,nowait]
//
// What it looks at: a probe given by a press is listed, opened and its channels shown; a one-shot capture is the
// bench's waveform; a stream grows on the screen while it is taken and ends by a press on Stop; a probe unplugged keeps
// what came; a page reloaded in the middle of a capture captures again at once (the session left open ended by its
// id); a browser that cannot wait (no JavaScript Promise Integration) starts, and says why there is no USB.

import puppeteer from 'puppeteer-core';
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import http from 'node:http';
import net from 'node:net';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const dist = path.join(here, '..', 'dist');
const opt = { python: null, chrome: process.env.CHROME ?? '/usr/bin/google-chrome', shot: null, only: null };
for (let i = 2; i < process.argv.length; i++) {
  const k = process.argv[i].replace(/^--/, '');
  if (!(k in opt)) {
    console.error(`unknown argument ${process.argv[i]}`);
    process.exit(2);
  }
  opt[k] = process.argv[++i];
}
const venv = path.join(here, '..', '..', '.venv', 'bin', 'python');
const python = opt.python ?? (fs.existsSync(venv) ? venv : 'python3');
const want = (n) => !opt.only || opt.only.split(',').includes(n);
if (!fs.existsSync(path.join(dist, 'index.html'))) {
  console.error('no dist/: build the app first (web/build.sh)');
  process.exit(2);
}

const SERIAL = '30EDA0EA0001';
const SOURCE = `oep:oep://${SERIAL.toLowerCase()}`;

/** Put before the core worker's script: `navigator.usb` with the probe, once the page was given it. */
const FAKE = `
(() => {
  if (__NOWAIT__) { delete WebAssembly.Suspending; delete WebAssembly.promising; }
  const alt = { alternateSetting: 0, interfaceClass: 0xff, interfaceSubclass: 0x4f, interfaceProtocol: 0x45, endpoints: [
    { endpointNumber: 1, direction: 'in', type: 'bulk', packetSize: 512 }, { endpointNumber: 1, direction: 'out', type: 'bulk', packetSize: 512 } ] };
  const conf = { configurationValue: 1, interfaces: [{ interfaceNumber: 0, alternates: [alt] }] };
  let conn = null, came = [], asked = [], gone = null;
  const give = () => { while (asked.length && came.length) { const a = asked.shift(); const b = came[0].subarray(0, a.len);
      if (b.length === came[0].length) came.shift(); else came[0] = came[0].subarray(b.length);
      a.ok({ status: 'ok', data: new DataView(b.buffer, b.byteOffset, b.byteLength) }); }
    if (gone && !came.length) for (const a of asked.splice(0)) a.no(new DOMException(gone, 'NetworkError')); };
  const dev = { vendorId: 0x1209, productId: 0x4f45, serialNumber: '${SERIAL}', productName: 'a virtual bench', opened: false, configuration: null, configurations: [conf],
    async open() { this.opened = true; },
    async selectConfiguration() { this.configuration = conf; },
    async claimInterface() { conn = String(Math.random()); came = []; gone = null; const c = conn;
      const r = await fetch('/usb/in?c=' + c); if (!r.ok) throw new DOMException('Unable to claim interface.', 'NetworkError'); const rd = r.body.getReader();
      (async () => { try { for (;;) { const { value, done } = await rd.read(); if (conn !== c) return; if (done) break; came.push(value); give(); } } catch {} if (conn === c) { gone = 'The device was disconnected.'; give(); } })(); },
    async releaseInterface() {}, async selectAlternateInterface() {}, async clearHalt() {},
    async close() { const c = conn; conn = null; gone = 'The transfer was cancelled.'; came = []; give(); this.opened = false; await fetch('/usb/close?c=' + c, { method: 'POST' }); },
    transferIn(n, len) { return new Promise((ok, no) => { asked.push({ len, ok, no }); give(); }); },
    async transferOut(n, b) { const r = await fetch('/usb/out?c=' + conn, { method: 'POST', body: new Uint8Array(b) }); if (!r.ok) throw new DOMException('A transfer error has occurred.', 'NetworkError'); return { status: 'ok' }; } };
  const usb = new EventTarget();
  usb.getDevices = async () => ((await (await fetch('/usb/given')).json()) ? [dev] : []);
  Object.defineProperty(navigator, 'usb', { value: usb, configurable: true });
})();
`;

const TYPES = { '.html': 'text/html; charset=utf-8', '.js': 'text/javascript; charset=utf-8', '.css': 'text/css', '.wasm': 'application/wasm', '.json': 'application/json', '.svg': 'image/svg+xml', '.png': 'image/png', '.ico': 'image/x-icon' };

let bench = null;
let benchPort = 0;
let given = false;
let nowait = false;
let opens = 0;
const conns = new Map();

const server = http.createServer((req, res) => {
  const u = new URL(req.url, 'http://x');
  const c = u.searchParams.get('c');
  const head = { 'Cross-Origin-Opener-Policy': 'same-origin', 'Cross-Origin-Embedder-Policy': 'require-corp', 'Cache-Control': 'no-store' };
  // (what the browser's list does when a probe is chosen in it)
  if (u.pathname === '/usb/give') given = true;
  if (u.pathname === '/usb/given' || u.pathname === '/usb/give') {
    res.writeHead(200, { ...head, 'Content-Type': 'application/json' });
    return void res.end(JSON.stringify(given));
  }
  if (u.pathname === '/usb/in') {
    opens++;
    const s = net.connect(benchPort, '127.0.0.1');
    s.setNoDelay(true);
    conns.set(c, s);
    s.once('connect', () => {
      res.writeHead(200, { ...head, 'Content-Type': 'application/octet-stream' });
      res.flushHeaders();
      s.on('data', (b) => res.write(b) || (s.pause(), res.once('drain', () => s.resume())));
    });
    const end = () => {
      conns.delete(c);
      res.headersSent || res.writeHead(500, head);
      res.end();
    };
    s.on('close', end);
    s.on('error', () => {});
    res.on('close', () => s.destroy());
    return;
  }
  if (u.pathname === '/usb/out' || u.pathname === '/usb/close') {
    const parts = [];
    req.on('data', (b) => parts.push(b));
    req.on('end', () => {
      const s = conns.get(c);
      if (u.pathname === '/usb/close') s?.destroy();
      else s?.write(Buffer.concat(parts));
      res.writeHead(s || u.pathname === '/usb/close' ? 200 : 500, head);
      res.end();
    });
    return;
  }
  const f = path.join(dist, path.normalize(u.pathname === '/' ? '/index.html' : decodeURIComponent(u.pathname)));
  if (!f.startsWith(dist) || !fs.existsSync(f) || fs.statSync(f).isDirectory()) {
    res.writeHead(404, head);
    return void res.end();
  }
  res.writeHead(200, { ...head, 'Content-Type': TYPES[path.extname(f)] ?? 'application/octet-stream' });
  if (/core\.worker.*\.js$/.test(f)) res.write(FAKE.replace('__NOWAIT__', String(nowait)));
  res.end(fs.readFileSync(f));
});

let browser = null;
let bad = 0;
const check = (name, ok, what = '') => {
  if (!ok) bad++;
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${name}${ok || !what ? '' : `: ${what}`}`);
  // (a note on the CI run: read on its page and by the API, without the log)
  if (!ok && process.env.GITHUB_ACTIONS) console.log(`::error title=webusb::${`${name}: ${what ?? ''}`.replace(/%/g, '%25').replace(/\r?\n/g, '%0A')}`);
};
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const quit = async (code) => {
  bench?.kill();
  await browser?.close().catch(() => {});
  server.close();
  process.exit(code);
};
process.on('SIGINT', () => void quit(130));
process.on('SIGTERM', () => void quit(143));
// (never longer than this, whatever hangs)
setTimeout(() => {
  console.log('FAIL not done in 180 s');
  void quit(1);
}, 180_000).unref();

/** The bench on a port of its own (none left from the check before: a lease, a session). */
async function newBench() {
  bench?.kill();
  bench = spawn(python, ['-m', 'oep_client.virtual_bench_serve', '--tcp', '0', '--framing', 'length', '--profile', 'p4-x035', '--unit-id', SERIAL.toLowerCase(), '--keep-on-eof'], { stdio: ['ignore', 'pipe', 'inherit'] });
  benchPort = await new Promise((res, rej) => {
    let said = '';
    bench.stdout.on('data', (b) => {
      said += b;
      const m = /PORT (\d+)/.exec(said);
      if (m) res(Number(m[1]));
    });
    bench.once('exit', (c) => rej(new Error(`the virtual bench ended (${c}): is oep-client-python there? (--python)`)));
  });
}

async function open(context) {
  const page = await (context ?? (await browser.createBrowserContext())).newPage();
  await page.setViewport({ width: 1366, height: 768 });
  page.on('console', (m) => ['error', 'warn', 'warning'].includes(m.type()) && console.log(`     [${m.type()}] ${m.text().slice(0, 300)}`));
  page.on('pageerror', (e) => check('no error in the page', false, e.message));
  if (nowait)
    await page.evaluateOnNewDocument(() => {
      delete WebAssembly.Suspending;
      delete WebAssembly.promising;
    });
  await page.evaluateOnNewDocument((serial) => {
    const usb = {
      requestDevice: async (o) => {
        window.__asked = o;
        await fetch('/usb/give', { method: 'POST' }).catch(() => {});
        return { serialNumber: serial };
      },
    };
    Object.defineProperty(navigator, 'usb', { value: usb, configurable: true });
  }, SERIAL);
  await page.goto(`http://127.0.0.1:${server.address().port}/?gpu=webgl2&lang=en`, { waitUntil: 'load' });
  await page.waitForFunction('!!window.__wsk?.state?.()?.start', { timeout: 30000 });
  return page;
}
const state = (page, f) => page.evaluate(`(() => { const s = window.__wsk.state(); return (${f})(s); })()`);
const until = async (page, f, ms = 15000) =>
  page
    .waitForFunction(`(() => { const s = window.__wsk.state(); return !!s && !!(${f})(s); })()`, { timeout: ms, polling: 50 })
    .then(() => true)
    .catch(() => false);
const capture = (page, c) => page.evaluate((x) => window.__wsk.cmd({ Capture: x }), c);
const shot = async (page, name) => {
  if (!opt.shot) return;
  fs.mkdirSync(opt.shot, { recursive: true });
  await page.screenshot({ path: path.join(opt.shot, `${name}.png`) });
};
/** How much of a strip of the waveform is coloured, `at` of its width from the left (0 to 1): what is really drawn. */
async function drawn(page, at) {
  const a = await page.evaluate(() => ({ l: window.__wsk.areas(1).plot_l, r: document.querySelector('.canvas-box').getBoundingClientRect().toJSON() }));
  const clip = { x: a.r.x + a.l + at * (a.r.width - a.l - 8), y: a.r.y + 60, width: 6, height: Math.max(20, a.r.height - 90) };
  const png = await page.screenshot({ clip, encoding: 'base64' });
  return page.evaluate(async (b64) => {
    const b = await createImageBitmap(new Blob([Uint8Array.from(atob(b64), (c) => c.charCodeAt(0))], { type: 'image/png' }));
    const x = new OffscreenCanvas(b.width, b.height).getContext('2d');
    x.drawImage(b, 0, 0);
    const d = x.getImageData(0, 0, b.width, b.height).data;
    let n = 0;
    for (let k = 0; k < d.length; k += 4) if (Math.max(d[k], d[k + 1], d[k + 2]) > 110) n++;
    return n / (d.length / 4);
  }, png);
}
const saw = (page) => state(page, '(s) => JSON.stringify({ setup: { source: s.setup?.source, opening: s.setup?.opening, open_error: s.setup?.open_error, capturing: s.setup?.capturing, progress: s.setup?.progress, failures: s.setup?.failures }, doc: s.doc && { title: s.doc.title, n: s.doc.n_ticks }, busy: s.busy })');
const opened = `(s) => s.setup?.source === '${SOURCE}' && s.setup.device && !s.setup.opening`;

try {
  await new Promise((r) => server.listen(0, '127.0.0.1', r));
  await newBench();
  browser = await puppeteer.launch({ executablePath: opt.chrome, headless: true, args: ['--use-angle=swiftshader', '--enable-unsafe-swiftshader', '--no-first-run'] });

  if (want('given')) {
    const page = await open();
    check('before a probe is given: the demo only', await until(page, '(s) => !s.start.listing && s.start.devices.length > 0 && s.start.devices.every((d) => d.source.startsWith("demo:"))'), await saw(page));
    check('the start screen offers to add one', await page.evaluate(() => !!document.querySelector('[data-add-probe="start"]') && document.querySelector('[data-usb-reach]')?.getAttribute('data-usb-reach') === 'ok'));
    await shot(page, 'given-before');
    await page.click('[data-add-probe="start"]');
    check('a probe given by a press is opened', await until(page, opened), await saw(page));
    check('the list asks for OEP probes', await page.evaluate(() => window.__asked?.filters?.some((f) => f.vendorId === 0x1209 && f.productId === 0x4f45)));
    check('its channels are its own', await state(page, '(s) => s.setup.lines.some((l) => l.id === "GPIO10")'), await saw(page));
    await shot(page, 'given-after');
    await page.close();
  }
  given = true;

  if (want('oneshot')) {
    const page = await open();
    await until(page, '(s) => s.start.devices.some((d) => d.source.startsWith("oep:"))');
    await capture(page, { OpenDevice: SOURCE });
    check('a probe given before is there at the start, and opens', await until(page, opened), await saw(page));
    await capture(page, { AllLines: false });
    for (const id of ['GPIO10', 'GPIO11', 'GPIO12']) await capture(page, { SetLine: { id, on: true } });
    await capture(page, { SetHow: 'Hand' });
    await capture(page, { SetMode: 'OneShot' });
    await capture(page, { SetRate: 1_000_000 });
    await capture(page, { SetLength: { Samples: 4096 } });
    await capture(page, 'Start');
    check('a one-shot capture is taken', await until(page, '(s) => s.doc && !s.setup.capturing && s.doc.n_ticks === 4096'), await saw(page));
    const said = JSON.parse(await saw(page));
    check('its recording is named by its probe', /^oep-/.test(said.doc?.title ?? ''), JSON.stringify(said));
    await shot(page, 'oneshot');
    await page.close();
  }

  if (want('stream')) {
    const page = await open();
    await capture(page, { OpenDevice: SOURCE });
    await until(page, opened);
    await capture(page, { AllLines: false });
    for (const id of ['GPIO10', 'GPIO11', 'GPIO12', 'GPIO13']) await capture(page, { SetLine: { id, on: true } });
    await capture(page, { SetHow: 'Hand' });
    await capture(page, { SetMode: 'Stream' });
    await capture(page, { SetRate: 1_000_000 });
    await capture(page, { SetLength: { Seconds: 60 } });
    await capture(page, 'Start');
    check('a stream runs', await until(page, '(s) => s.setup.capturing && s.doc && s.setup.progress.bytes > 0 && s.setup.progress.elapsed_s > 2'), await saw(page));
    // (its 60 s are the view's width: what came is coloured at the left, nothing yet at the right)
    let ink = [0, 0];
    for (let k = 0; k < 20 && ink[0] < 0.2; k++) {
      ink = [await drawn(page, 0.01), await drawn(page, 0.9)];
      if (ink[0] < 0.2) await pause(250);
    }
    check('it is drawn as it comes', ink[0] >= 0.2 && ink[1] < 0.05 && (await state(page, '(s) => s.setup.capturing')), `coloured ${ink.map((x) => x.toFixed(2))} at the left and the right`);
    const a = await state(page, '(s) => s.setup.progress.bytes');
    const f0 = await page.evaluate(() => window.__wsk.frames());
    // the screen answers while the client waits on the probe
    const slow = await page.evaluate(async () => {
      let worst = 0;
      for (let k = 0; k < 20; k++) {
        const t = performance.now();
        await window.__wsk.cmd({ Capture: { FollowLive: true } });
        worst = Math.max(worst, performance.now() - t);
        await new Promise((r) => setTimeout(r, 50));
      }
      return worst;
    });
    check('commands are answered meanwhile', slow < 1000, `${slow.toFixed(0)} ms at the most`);
    check('it goes on growing, its frames too', (await state(page, '(s) => s.setup.progress.bytes')) > a && (await page.evaluate(() => window.__wsk.frames())) > f0, await saw(page));
    await shot(page, 'stream');
    await capture(page, 'Stop');
    check('Stop ends it, what came kept', await until(page, `(s) => !s.setup.capturing && s.doc && s.doc.changes > 0 && s.doc.n_ticks >= 1_000_000 && s.doc.n_ticks < 60_000_000`), await saw(page));
    const lost = await state(page, '(s) => (s.doc?.losses ?? []).length');
    check('nothing lost', !lost, `${lost} losses`);
    console.log(`     ${await saw(page)}`);
    await page.close();
  }

  if (want('unplug')) {
    const page = await open();
    await capture(page, { OpenDevice: SOURCE });
    await until(page, opened);
    await capture(page, { SetHow: 'Hand' });
    await capture(page, { SetMode: 'Stream' });
    await capture(page, { SetRate: 1_000_000 });
    await capture(page, { SetLength: { Seconds: 60 } });
    await capture(page, 'Start');
    await until(page, '(s) => s.setup.capturing && s.setup.progress.elapsed_s > 1');
    for (const s of conns.values()) s.destroy();
    check('a probe unplugged: what came is kept', await until(page, '(s) => !s.setup.capturing && s.doc && s.doc.changes > 0 && s.doc.n_ticks > 100_000 && s.doc.n_ticks < 60_000_000'), await saw(page));
    await shot(page, 'unplug');
    await page.close();
    await newBench();
  }

  if (want('reload')) {
    const context = await browser.createBrowserContext();
    let page = await open(context);
    await capture(page, { OpenDevice: SOURCE });
    await until(page, opened);
    await capture(page, { SetHow: 'Hand' });
    await capture(page, { SetMode: 'Stream' });
    await capture(page, { SetRate: 1_000_000 });
    await capture(page, { SetLength: { Seconds: 60 } });
    await capture(page, 'Start');
    await until(page, '(s) => s.setup.capturing && s.setup.progress.elapsed_s > 1');
    check('the open session is kept by the page', await page.evaluate((u) => !!JSON.parse(localStorage.getItem('wireskein.oepSessions') ?? '{}')[u], SERIAL.toLowerCase()));
    await page.close();
    page = await open(context);
    const t0 = Date.now();
    await capture(page, { OpenDevice: SOURCE });
    check('the next page opens the probe at once', (await until(page, opened, 20000)) && Date.now() - t0 < 5000, `${Date.now() - t0} ms; ${await saw(page)}`);
    await page.close();
  }

  if (want('nowait')) {
    nowait = true;
    const page = await open();
    check('without a way to wait the app starts all the same', await until(page, '(s) => s.start.devices.length > 0'));
    check('and says why no probe can be added', await page.evaluate(() => !document.querySelector('[data-add-probe]') && document.querySelector('[data-usb-reach]')?.getAttribute('data-usb-reach') === 'no_wait'));
    await capture(page, 'TryDemo');
    check('and the demo captures', await until(page, '(s) => s.doc && !s.setup.capturing'), await saw(page));
    await page.close();
    nowait = false;
  }
} catch (e) {
  check('it runs to its end', false, e.stack ?? String(e));
}
console.log(bad ? `${bad} failed` : `all passed (${opens} opens)`);
await pause(50);
await quit(bad ? 1 : 0);
