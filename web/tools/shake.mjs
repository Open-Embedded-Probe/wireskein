#!/usr/bin/env node
// The built app (dist/) worked at random in a headless Chrome: whatever is on the screen pressed, dragged, typed into
// and scrolled in any order, over a few recordings and the start screen (the desktop app's test of the same kind:
// crates/wireskein-gui/tests/shake.rs; the core's commands: crates/wireskein-view-wasm/tests/shake.rs). Nothing of it
// may put an error in the page's console, stop the page or the core's worker, or draw a word `undefined`, `NaN` or
// `[object Object]`.
//
// What is done is made from a seed; how the page's work falls between the steps is not, so a run that fails may pass
// the next time. The steps of one that failed are cut down to those it needs (in new pages, as far as it fails
// again) and printed, to be given back with --steps.
//
//   node tools/shake.mjs [--chrome PATH] [--seeds FROM..TO] [--count N] [--timeout S] [--steps JSON] [--shot DIR]
//                          [--slow S]
//
// --count: the steps of a seed (60). --timeout: no new seed is begun after this many seconds (600).
// --slow: each step that took longer than this many seconds told too, by its parts (done, the core's answer, the look).

import puppeteer from 'puppeteer-core';
import { spawn } from 'node:child_process';
import path from 'node:path';
import fs from 'node:fs';
import os from 'node:os';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const args = process.argv.slice(2);
let chrome = process.env.CHROME ?? '/usr/bin/google-chrome';
let seeds = [0, 10];
let count = 60;
let timeoutS = 600;
let given = null;
let shots = null;
let slow = Infinity;
for (let i = 0; i < args.length; i++) {
  if (args[i] === '--chrome') chrome = args[++i];
  else if (args[i] === '--seeds') seeds = args[++i].split('..').map(Number);
  else if (args[i] === '--count') count = Number(args[++i]);
  else if (args[i] === '--timeout') timeoutS = Number(args[++i]);
  else if (args[i] === '--steps') given = JSON.parse(args[++i]);
  else if (args[i] === '--shot') shots = args[++i];
  else if (args[i] === '--slow') slow = Number(args[++i]);
  else {
    console.error(`unknown argument ${args[i]}`);
    process.exit(2);
  }
}
if (!fs.existsSync(path.join(here, '..', 'dist', 'index.html'))) {
  console.error('no dist/: build the app first (./build.sh)');
  process.exit(2);
}
if (shots) fs.mkdirSync(shots, { recursive: true });

/** What is open: a recording of voltages alone, one of buses, one of text, a made-up one, and nothing (the start
 * screen, with the demo device). */
const OPEN = ['file=files/analog/i2c_voltages.wireskein', 'file=files/examples/mixed-0.wireskein', 'file=files/rs485_truth/rs485_A_blocks.wireskein', 'synth=1e6', ''];
const SIZES = [
  [1400, 860],
  [1400, 860],
  [900, 640],
  [390, 800],
];
const TYPED = ['0', '-1', '1', '10k', '3.3V', '1e300', '-1e300', 'nan', 'inf', '99999999999999999999', '0x1f', 'D0 & D1', '((', '"', 'あ', '\\n', '10 ms', '1/0', '<b>x</b>', '*'];
const KEYS = ['Escape', 'Enter', 'Tab', 'Space', 'Delete', 'Backspace', 'ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown', 'Home', 'End', 'PageUp', 'PageDown', 'Equal', 'Minus', 'Digit0', 'Digit1', 'Digit2', 'KeyA', 'KeyB', 'KeyC', 'KeyD', 'KeyE', 'KeyF', 'KeyG', 'KeyK', 'KeyL', 'KeyM', 'KeyN', 'KeyP', 'KeyR', 'KeyS', 'KeyT', 'KeyX', 'KeyZ', 'F1', 'Comma'];
/** A step, or the page's answer, over this is the page or its worker standing still. */
const STUCK_MS = 60000;

/** mulberry32. */
class Rng {
  constructor(seed) {
    this.a = (seed * 0x9e3779b1 + 0x6d2b79f5) >>> 0;
  }
  unit() {
    this.a = (this.a + 0x6d2b79f5) >>> 0;
    let t = this.a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  }
  below(n) {
    return Math.floor(this.unit() * n);
  }
  of(xs) {
    return xs[this.below(xs.length)];
  }
}

const children = new Set();
const temps = new Set();
function cleanUp() {
  for (const c of children) c.kill('SIGKILL');
  for (const d of temps) fs.rmSync(d, { recursive: true, force: true });
}
process.on('exit', cleanUp);
for (const sig of ['SIGINT', 'SIGTERM', 'SIGHUP']) process.on(sig, () => process.exit(130));
/** What went wrong as a note on the CI run (tools/smoke.mjs). */
function annotate(what) {
  if (process.env.GITHUB_ACTIONS) console.log(`::error title=shake::${what.replace(/%/g, '%25').replace(/\r?\n/g, '%0A')}`);
}
process.on('uncaughtException', (e) => {
  console.error(e);
  annotate(String(e?.stack ?? e));
  process.exit(1);
});

const port = 19000 + Math.floor(Math.random() * 1000);
const server = spawn(process.execPath, [path.join(here, 'serve.mjs'), '--port', String(port), '--files', path.join(here, '..', '..', 'tests', 'data')], {
  stdio: ['ignore', 'pipe', 'inherit'],
});
children.add(server);
await new Promise((r, j) => {
  server.stdout.once('data', r);
  server.once('exit', (c) => j(new Error(`serve.mjs ended before it served (${c})`)));
});
const base = `http://127.0.0.1:${port}/`;
const saved = fs.mkdtempSync(path.join(os.tmpdir(), 'wsk-shake-'));
temps.add(saved);
const browser = await puppeteer.launch({
  executablePath: chrome,
  headless: true,
  args: ['--use-angle=swiftshader', '--enable-unsafe-swiftshader', '--no-first-run', '--disable-popup-blocking'],
});
children.add(browser.process());

const pause = (ms) => new Promise((r) => setTimeout(r, ms));
/** `p`, or an error once it has taken `ms`. */
function within(p, ms, what) {
  let timer;
  const late = new Promise((_, j) => (timer = setTimeout(() => j(new Error(what)), ms)));
  return Promise.race([p, late]).finally(() => clearTimeout(timer));
}

/** The controls that can be pressed where they stand: [what, name, how many alike before it, x, y]. In the page. */
function controlsHere() {
  const out = [];
  const alike = new Map();
  for (const e of document.querySelectorAll('button, input, select, textarea, summary, a[href^="#"], [role=button], [role=tab], [role=menuitem], [role=option], [role=slider], [role=separator], [draggable=true], [contenteditable=true], canvas')) {
    const r = e.getBoundingClientRect();
    if (r.width < 2 || r.height < 2 || e.disabled || e.getAttribute('aria-disabled') === 'true') continue;
    const what = e.tagName.toLowerCase() + (e.type && e.tagName === 'INPUT' ? `:${e.type}` : '');
    const name = (e.getAttribute('aria-label') || e.title || e.textContent || e.placeholder || '').trim().replace(/\s+/g, ' ').slice(0, 48);
    const key = `${what} ${name}`;
    const nth = alike.get(key) ?? 0;
    alike.set(key, nth + 1);
    const x = r.x + r.width / 2;
    const y = r.y + r.height / 2;
    if (x < 0 || y < 0 || x >= innerWidth || y >= innerHeight) continue;
    const top = document.elementFromPoint(x, y);
    if (!top || !(e.contains(top) || top.contains(e))) continue;
    out.push([what, name, nth, Math.round(x), Math.round(y)]);
  }
  return out;
}

/** Words that are a value nobody wrote (a field missing, a number that is none), where the app writes its own. */
function wrongWords() {
  const walk = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  for (let n = walk.nextNode(); n; n = walk.nextNode()) {
    const s = n.nodeValue ?? '';
    if (/\bundefined\b|\bNaN\b|\[object /.test(s) && !n.parentElement?.closest('script, style, textarea')) return s.trim().slice(0, 120);
  }
  return null;
}

/** Times each control was pressed, over all the seeds (the least pressed are preferred). */
const pressed = new Map();

function next(r, controls, [w, h]) {
  const at = () => [Math.round(r.unit() * (w - 1)), Math.round(r.unit() * (h - 1))];
  const mods = () => ['Control', 'Shift', 'Alt', null, null, null, null, null][r.below(8)];
  const control = () => {
    const some = Array.from({ length: 4 }, () => r.of(controls));
    const least = some.reduce((a, b) => ((pressed.get(`${b[0]} ${b[1]}`) ?? 0) < (pressed.get(`${a[0]} ${a[1]}`) ?? 0) ? b : a));
    return least.slice(0, 3);
  };
  const k = r.below(20);
  if (controls.length && k < 9) return { press: control(), mods: mods() };
  if (controls.length && k === 9) return { press: control(), button: 'right' };
  if (controls.length && k === 10) return { press: control(), twice: true };
  if (controls.length && k === 11) return { drag: control(), to: at() };
  if (k === 12) return { at: at(), to: at(), mods: mods() };
  if (k === 13) return { at: at(), mods: mods() };
  if (k === 14) return { at: at(), button: 'right' };
  if (k === 15) return { wheel: r.of([-800, -100, 100, 800]), at: at(), mods: mods() };
  if (k === 16) return { type: r.of(TYPED), enter: r.below(2) === 0 };
  return { key: r.of(KEYS), mods: mods() };
}

/** The app opened on `open` in a browser of its own (nothing kept from the page before), and what goes wrong in it. */
async function start(open, size) {
  const context = await browser.createBrowserContext({ downloadBehavior: { policy: 'allow', downloadPath: saved } });
  await context.overridePermissions(base.slice(0, -1), ['clipboard-read', 'clipboard-write', 'clipboard-sanitized-write']).catch(() => {});
  const page = await context.newPage();
  await page.setViewport({ width: size[0], height: size[1] });
  const wrong = [];
  let ready = false;
  page.on('console', (m) => {
    if (m.type() === 'error' || /panicked|wireskein-view-wasm:/.test(m.text())) wrong.push(`console: ${m.text()}`);
  });
  page.on('pageerror', (e) => wrong.push(`page error: ${thrown(e)}`));
  page.on('dialog', (d) => d.accept().catch(() => {}));
  page.on('error', (e) => wrong.push(`the page ended: ${e.message}`));
  // (a file asked for: no chooser of the system's, as if it were let go)
  const cdp = await page.createCDPSession();
  await cdp.send('Page.setInterceptFileChooserDialog', { enabled: true }).catch(() => {});
  // (the page left, or loaded again: what was open is gone)
  await cdp.send('Page.enable');
  cdp.on('Page.frameNavigated', ({ frame, type }) => {
    if (ready && !frame.parentId) wrong.push(`the page was left for ${frame.url} (${type})`);
  });
  await page.evaluateOnNewDocument(() => ['showOpenFilePicker', 'showSaveFilePicker', 'showDirectoryPicker'].forEach((k) => (window[k] = undefined)));
  await page.goto(`${base}?${open}${open && '&'}gpu=webgl2&lang=en`, { waitUntil: 'load' });
  // (window.wireskein: what the page kept is read back before it is there, the start screen drawn meanwhile)
  await page.waitForFunction(open ? 'window.__ready === true' : '!!window.wireskein && !!window.__wsk?.state()?.screen', { timeout: 120000, polling: 100 });
  ready = true;
  return { context, page, wrong, size, others: 0 };
}

const place = (a, c) => within(a.page.evaluate(controlsHere), STUCK_MS, 'the page stands still').then((all) => all.find((x) => x[0] === c[0] && x[1] === c[1] && x[2] === c[2]));

async function act(a, s) {
  const { page } = a;
  const m = page.mouse;
  if (s.mods) await page.keyboard.down(s.mods);
  try {
    const named = s.press ?? s.drag;
    let at = s.at;
    if (named) {
      const c = await place(a, named);
      if (!c) return;
      at = [c[3], c[4]];
      if (named[0] === 'select') {
        // (its list is the system's, not the page's: one of its choices taken)
        await page.evaluate(
          ([x, y, n]) => {
            const e = document.elementFromPoint(x, y)?.closest('select');
            if (!e?.options.length) return;
            e.selectedIndex = (e.selectedIndex + 1 + n) % e.options.length;
            e.dispatchEvent(new Event('input', { bubbles: true }));
            e.dispatchEvent(new Event('change', { bubbles: true }));
          },
          [at[0], at[1], named[2]],
        );
        return;
      }
    }
    if (s.key) await page.keyboard.press(s.key);
    else if (s.type) {
      await page.keyboard.type(s.type);
      if (s.enter) await page.keyboard.press('Enter');
    } else if (s.wheel) {
      await m.move(...at);
      await m.wheel({ deltaY: s.wheel });
    } else if (s.to) {
      await m.move(...at);
      await m.down();
      await m.move(...s.to, { steps: 4 });
      await m.up();
    } else if (at) await m.click(...at, { button: s.button ?? 'left', count: s.twice ? 2 : 1 });
  } finally {
    if (s.mods) await page.keyboard.up(s.mods);
  }
}

/** One step, then a look at the page: what went wrong, or null. */
async function step(a, s) {
  const at = [Date.now()];
  try {
    await within(act(a, s), STUCK_MS, 'the page stands still');
    at.push(Date.now());
    // the core's worker answers, and the page has drawn (one behind a window just opened draws nothing)
    // (asked again when the tab asked was the one the step closed)
    await within(a.page.evaluate(() => window.wireskein.state().catch(() => window.wireskein.state()).then(() => 0)), STUCK_MS, "the core's worker does not answer");
    if ((await a.context.pages()).length > 1) await a.page.bringToFront();
    await within(a.page.evaluate(() => new Promise((r) => (document.hidden ? r(0) : requestAnimationFrame(() => r(0))))), STUCK_MS, 'the page draws nothing');
    at.push(Date.now());
    const words = await within(a.page.evaluate(wrongWords), STUCK_MS, 'the page stands still');
    at.push(Date.now());
    if (at[3] - at[0] > slow * 1000) console.log(`slow: ${[1, 2, 3].map((k) => ((at[k] - at[k - 1]) / 1e3).toFixed(1)).join(' + ')} s ${JSON.stringify(s)}`);
    if (words) return `on the screen: ${words}`;
    // a window opened (a panel taken out, a recording in its own) is left for a few steps, then closed
    const extra = (await a.context.pages()).filter((p) => p !== a.page);
    a.others = extra.length ? a.others + 1 : 0;
    if (a.others > 4) {
      for (const p of extra) await p.close().catch(() => {});
      await a.page.bringToFront();
    }
  } catch (e) {
    return a.wrong[0] ?? `${e.message}`;
  }
  return a.wrong[0] ?? null;
}
const end = (a) => within(a.context.close(), 10000, '').catch(() => {});
/** What was thrown, in words: an error's message and where it was, or a bare value as it is. */
function thrown(e) {
  if (e?.message !== undefined) return `${e.message}\n${String(e.stack ?? '').split('\n').slice(0, 5).join('\n')}`;
  let as = String(e);
  try {
    as = JSON.stringify(e) ?? as;
  } catch {
    // (no JSON of it: as a string)
  }
  return `thrown, no error: ${typeof e} ${as.slice(0, 500)}`;
}
/** The same failure, whatever numbers it tells of. */
const kind = (w) => w.split('\n')[0].replace(/\d+/g, '#').slice(0, 160);

/** The steps done again in a new page: what went wrong, or null. */
async function again(open, size, steps) {
  const a = await start(open, size);
  let wrong = null;
  for (const s of steps) if ((wrong = await step(a, s))) break;
  if (!wrong) {
    await pause(1000);
    wrong = a.wrong[0] ?? null;
  }
  await end(a);
  return wrong;
}

/** The steps cut down to those the failure needs, as far as it comes back, for at most `ms`. */
async function cutDown(open, size, steps, wrong, ms) {
  const until = Date.now() + ms;
  const same = async (xs) => {
    const w = await again(open, size, xs).catch(() => null);
    return !!w && kind(w) === kind(wrong);
  };
  if (!(await same(steps))) return [steps, false];
  for (let n = Math.ceil(steps.length / 2); n >= 1; n = n === 1 ? 0 : Math.ceil(n / 2))
    for (let i = 0; i < steps.length && Date.now() < until; ) {
      const less = [...steps.slice(0, i), ...steps.slice(i + n)];
      if (less.length < steps.length && (await same(less))) steps = less;
      else i += n;
    }
  return [steps, true];
}

const failed = [];
const began = Date.now();
if (given) {
  const [open, size, steps] = given;
  const wrong = await again(open, size, steps);
  if (wrong) failed.push(wrong);
  console.log(wrong ? `FAILED: ${wrong}` : 'ok');
} else {
  for (let seed = seeds[0]; seed < seeds[1]; seed++) {
    if (Date.now() - began > timeoutS * 1000) {
      console.log(`(the time is up: seeds from ${seed} not run)`);
      break;
    }
    const r = new Rng(seed);
    const open = OPEN[seed % OPEN.length];
    const size = r.of(SIZES);
    const t0 = Date.now();
    const a = await start(open, size);
    const steps = [];
    let wrong = null;
    let slowest = [0, null];
    while (!wrong && steps.length < count) {
      const controls = await within(a.page.evaluate(controlsHere), STUCK_MS, 'the page stands still').catch(() => []);
      const s = next(r, controls, size);
      steps.push(s);
      const c = s.press ?? s.drag;
      if (c) pressed.set(`${c[0]} ${c[1]}`, (pressed.get(`${c[0]} ${c[1]}`) ?? 0) + 1);
      const t = Date.now();
      wrong = await step(a, s);
      if (Date.now() - t > slowest[0]) slowest = [Date.now() - t, s];
    }
    if (wrong && shots) await within(a.page.screenshot({ path: path.join(shots, `shake-${seed}.png`) }), 10000, '').catch(() => {});
    await end(a);
    console.log(`seed ${seed} (${open || 'the start screen'}, ${size.join('x')}): ${wrong ? 'FAILED' : 'ok'} after ${steps.length} steps, ${((Date.now() - t0) / 1e3).toFixed(1)} s; slowest ${(slowest[0] / 1e3).toFixed(1)} s ${JSON.stringify(slowest[1])}`);
    if (!wrong) continue;
    console.log(wrong);
    const [least, back] = await cutDown(open, size, steps, wrong, 120000);
    const how = `${wrong}\nseed ${seed}${back ? '' : ' (it did not come back in a new page)'}: --steps '${JSON.stringify([open, size, least])}'`;
    console.log(how);
    failed.push(how);
  }
  console.log(`${pressed.size} different controls pressed`);
}
failed.forEach(annotate);
await within(browser.close(), 10000, '').catch(() => {});
console.log(failed.length ? `shake: ${failed.length} failed` : 'shake: no errors');
process.exit(failed.length ? 1 : 0);
