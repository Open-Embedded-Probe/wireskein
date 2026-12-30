#!/usr/bin/env node
// A smoke test of the built app (dist/) in a headless Chrome (puppeteer-core, the Chrome on the machine): it serves
// dist/ with tests/data, opens a made-up recording and a recording file, waits until each is drawn, summarised and
// analysed, works the screen a little (keys, the wheel, a drag, a list row, the palette, Japanese, a second view,
// a CSV export), asks about a marker not saved before another file opens (cancel, Esc, save as a download), works
// the waveform tools (the measurements table, every period, a pattern, a span typed) and the tabs (a second
// recording in a tab of its own, switched, a tab closed through the question about a marker not saved), a
// measurement's limit with its failures gone through, the delay between two lines with a limit, a pattern in two
// stages, a tab renamed and dragged, the screen of docs/design.md §6 (the ribbon, the line of results, the lists
// below, a narrow window and a phone's width), times
// the core worker's longest job step on a made-up 1e8, and fails on any error in the page's console, a page error,
// or a waveform that did not draw. With a Python that has wireskein, the app served by `wireskein gui` too: a marker
// and a note saved back into a temporary copy of a recording (read back with Python), a run opened with the
// server's verification, two recordings compared from the list.
//
//   node tools/smoke.mjs [--chrome PATH] [--shot DIR] [--timeout S] [--python PATH] [--only 2b,2e]
//
// --only: those sections alone (their numbers are in the comments below), for a change on the way; CI runs all.
// On CI a failure is a note on the run too (its page and the API show it without the log).
//
// WebGL2 (?gpu=webgl2): headless Chrome leaves WebGPU canvases out of its screenshots, and the check reads pixels.

import puppeteer from 'puppeteer-core';
import { spawn, spawnSync } from 'node:child_process';
import path from 'node:path';
import fs from 'node:fs';
import os from 'node:os';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const args = process.argv.slice(2);
let chrome = process.env.CHROME ?? '/usr/bin/google-chrome';
let shots = null;
let timeoutS = 240;
let only = null;
// a Python with wireskein (for `wireskein gui`, section 5): --python, WIRESKEIN_PYTHON, else the checkout's .venv
const venv = path.join(path.dirname(fileURLToPath(import.meta.url)), '..', '..', '.venv', 'bin', 'python');
let python = process.env.WIRESKEIN_PYTHON ?? (fs.existsSync(venv) ? venv : null);
for (let i = 0; i < args.length; i++) {
  if (args[i] === '--chrome') chrome = args[++i];
  else if (args[i] === '--shot') shots = args[++i];
  else if (args[i] === '--timeout') timeoutS = Number(args[++i]);
  else if (args[i] === '--python') python = args[++i];
  else if (args[i] === '--only') only = args[++i].split(',');
}
/** Whether a section is to run (`--only 2b,2e`: those alone, for a change on the way; all without it). */
const wanted = (name) => !only || only.includes(name);
// (the pictures' directory made if it is not there: a run that asked for pictures ended at its first one)
if (shots) fs.mkdirSync(shots, { recursive: true });
if (!fs.existsSync(path.join(here, '..', 'dist', 'index.html'))) {
  console.error('no dist/: build the app first (./build.sh)');
  process.exit(2);
}
// what the test leaves running or on the disk, ended and removed however it ends (an exception on the way, a time
// out, Ctrl+C): the static server, `wireskein gui`, the browser, the temporary directories
const children = new Set();
const temps = new Set();
let browserProc = null;
function cleanUp() {
  for (const c of children) if (c.exitCode === null && c.signalCode === null) c.kill();
  children.clear();
  browserProc?.kill('SIGKILL');
  for (const d of temps) fs.rmSync(d, { recursive: true, force: true });
  temps.clear();
}
process.on('exit', cleanUp);
for (const sig of ['SIGINT', 'SIGTERM', 'SIGHUP']) process.on(sig, () => process.exit(130));
/** A temporary directory, removed at the end. */
function tempDir(prefix) {
  const d = fs.mkdtempSync(path.join(os.tmpdir(), prefix));
  temps.add(d);
  return d;
}
/** A program started, ended at the end. */
function start(cmd, argv, opts) {
  const c = spawn(cmd, argv, opts);
  children.add(c);
  c.on('exit', () => children.delete(c));
  return c;
}

const port = 18000 + Math.floor(Math.random() * 1000);
const server = start(process.execPath, [path.join(here, 'serve.mjs'), '--port', String(port), '--files', path.join(here, '..', '..', 'tests', 'data')], {
  stdio: ['ignore', 'pipe', 'inherit'],
});
await new Promise((r, j) => {
  server.stdout.once('data', r);
  server.once('exit', (c) => j(new Error(`serve.mjs ended before it served (${c})`)));
});
const base = `http://127.0.0.1:${port}/`;

const problems = [];
/** The wasm's requests seen on each page (by its name). */
const wasmFetches = new Map();
/** The browser's console lines for a save the server refused (412: the file changed on its disk), which the test
 * makes on purpose: counted, not problems. */
const refused = [];
const browser = await puppeteer.launch({
  executablePath: chrome,
  headless: true,
  defaultViewport: { width: 1400, height: 860 },
  args: ['--use-angle=swiftshader', '--enable-unsafe-swiftshader', '--no-first-run', '--disable-popup-blocking'],
});
browserProc = browser.process();
const kill = () => {
  server.kill();
  return browser.close();
};
setTimeout(() => {
  console.log(`timed out after ${timeoutS} s; so far:\n${problems.join('\n')}`);
  process.exit(1);
}, timeoutS * 1000).unref();

/** A page of the app (`url` on the static server, or `full`: a whole URL), once its recording is ready (`ready`
 * false: as soon as it loads). */
let foldedSeen = false;
async function open(url, name, full = null, ready = true) {
  const page = await browser.newPage();
  page.on('console', (m) => {
    const line = `[${name}] ${m.type()}: ${m.text()}`;
    if (m.type() === 'error' && /status of 412/.test(m.text())) refused.push(line);
    else if (m.type() === 'error' && name === 'missing' && /status of 404/.test(m.text())) console.log(line);
    else if (m.type() === 'error' || /panicked|wireskein-view-wasm:/.test(m.text())) problems.push(line);
    else if (m.type() === 'warning') console.log(line);
  });
  // said at once as well: a run an error ends prints no list of problems
  page.on('pageerror', (e) => {
    console.log(`     [${name}] page error: ${e.message}\n${String(e.stack ?? '').split('\n').slice(0, 6).join('\n')}`);
    problems.push(`[${name}] page error: ${e.message}`);
  });
  page.on('requestfailed', (r) => problems.push(`[${name}] request failed: ${r.url()} (${r.failure()?.errorText ?? '?'})`));
  // the wasm fetched by the page (compiled once, sent to every worker: not fetched again for each tab's workers)
  page.on('request', (r) => {
    if (r.url().endsWith('.wasm')) wasmFetches.set(name, (wasmFetches.get(name) ?? 0) + 1);
  });
  // (no dialog of the system's here: files come from an <input> and go to the downloads, but in 3w and 3x, which have their own)
  if (name !== 'places' && name !== 'folders') await page.evaluateOnNewDocument(() => ['showOpenFilePicker', 'showSaveFilePicker', 'showDirectoryPicker'].forEach((k) => (window[k] = undefined)));
  const t0 = Date.now();
  await page.goto(full ?? base + url, { waitUntil: 'load' });
  if (ready) {
    await page.waitForFunction('window.__ready === true', { timeout: timeoutS * 1000, polling: 200 });
    console.log(`[${name}] ready after ${((Date.now() - t0) / 1e3).toFixed(1)} s`);
  } else if (await page.evaluate(() => !!document.querySelector('script[type=module]'))) {
    // (nothing is opened: the core's state is there as soon as it runs; the server's list, /browse, is no page of the app)
    await page.waitForFunction('!!window.__wsk?.state()?.screen', { timeout: 60000, polling: 200 }).catch(() => {});
  }
  // the ribbon's band is folded at first (checked once); the checks below press what is on it
  const folded = await page.evaluate(async () => {
    const was = window.__wsk?.state()?.screen?.folded;
    if (was) await window.__wsk.cmd({ Screen: { Fold: false } });
    return was;
  });
  // (the core has unfolded it; the page draws it a moment later)
  if (folded) await page.waitForFunction('!!document.querySelector("[data-band-row]")', { timeout: 30000, polling: 100 }).catch(() => problems.push(`[${name}] the band did not unfold`));
  if (!foldedSeen && folded !== undefined) {
    foldedSeen = true;
    check(folded === true, 'ribbon: its band folded at first');
  }
  return page;
}

/** How many different colours the first waveform's GPU canvas holds (a drawn waveform has many). */
async function colours(page) {
  return page.evaluate(() => {
    const c = document.querySelector('.canvas-box canvas');
    if (!c) return 0;
    const o = document.createElement('canvas');
    o.width = c.width;
    o.height = c.height;
    const x = o.getContext('2d');
    x.drawImage(c, 0, 0);
    const d = x.getImageData(0, 0, o.width, o.height).data;
    const seen = new Set();
    for (let i = 0; i < d.length; i += 4 * 97) seen.add((d[i] << 16) | (d[i + 1] << 8) | d[i + 2]);
    return seen.size;
  });
}
const status = (page) => page.evaluate(() => document.querySelector('.status')?.textContent ?? '');
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
/** `f` polled until it holds (a loaded machine: each frame is a round trip to the core worker), at most `ms`. */
async function until(f, ms = 15000) {
  const t0 = Date.now();
  for (;;) {
    const v = await f();
    if (v || Date.now() - t0 > ms) return v;
    await pause(200);
  }
}

// Something of the ribbon's band reached wherever the width has put its group: on the band, in the group folded to
// a button (opened), or under "More" at the band's end (opened: the rest of the tab is there, and the groups that
// found no room on the band). The fonts of the machine decide what folds: a runner's are wider than a
// desk's, and a group open here was a button there. Returns whether `sel` is there to press (without the band's
// prefix: it may be in what opened).
async function onBand(page, sel) {
  const there = () => page.evaluate((sel) => !!document.querySelector(`[data-band-row] ${sel}, .group-pop ${sel}`), sel);
  if (await until(there, 1500)) return true;
  const folds = await page.evaluate(() => [...document.querySelectorAll('[data-band-row] [data-group-fold]')].map((e) => e.dataset.groupFold));
  for (const f of folds) {
    await page.evaluate((f) => document.querySelector(`[data-band-row] [data-group-fold="${f}"]`)?.click(), f);
    if (await until(there, 1200)) return true;
    await page.keyboard.press('Escape');
  }
  if (await page.evaluate(() => !!document.querySelector('[data-band-more]'))) {
    await page.evaluate(() => document.querySelector('[data-band-more]').click());
    if (await until(there, 1500)) return true;
    await page.keyboard.press('Escape');
  }
  return false;
}
const bandPress = async (page, sel) => (await onBand(page, sel)) && page.evaluate((sel) => ((document.querySelector(`.group-pop ${sel}`) ?? document.querySelector(`[data-band-row] ${sel}`)).click(), true), sel);
/** A tab of the ribbon shown with its band open: its name pressed only when it is not the one open already (the
 * tab shown pressed again folds the band), then the core's state waited for. */
async function ribbonTab(page, name) {
  const at = () => page.evaluate((n) => { const c = window.__wsk.state().screen; return c.tab === n && !c.folded; }, name);
  if (!(await at())) await page.evaluate((n) => document.querySelector(`[data-rtab="${n}"]`)?.click(), name);
  return until(at, 5000);
}
/** A menu of the line at the top opened: "Menu", then the one of this key ("menu.view") unfolded in it. */
async function openMenu(page, key) {
  await page.evaluate(() => document.querySelector('.menu-pop') ?? document.querySelector('.top [data-menu="all"]').click());
  await until(() => page.evaluate(() => !!document.querySelector('.menu-pop')));
  await page.evaluate((k) => {
    const b = document.querySelector(`.menu-pop [data-menu="${k}"]`);
    if (b?.getAttribute('aria-expanded') !== 'true') b?.click();
  }, key);
  return until(() => page.evaluate((k) => document.querySelector(`.menu-pop [data-menu="${k}"]`)?.getAttribute('aria-expanded') === 'true', key));
}
// (with --shot: what a check that failed, or an error that ended the run, saw: every page open then, as
// fail-<n>-<page>.png, so that a failure on another machine is looked at, not guessed at)
const snaps = [];
let failures = 0;
async function snap(why) {
  if (!shots || !browser) return;
  const n = ++failures;
  fs.mkdirSync(shots, { recursive: true });
  const pages = await browser.pages().catch(() => []);
  for (let i = 0; i < pages.length; i++)
    await pages[i].screenshot({ path: path.join(shots, `fail-${n}-${i}.png`) }).then(
      () => console.log(`     (fail-${n}-${i}.png: ${why.slice(0, 80)})`),
      () => {},
    );
}
/** What went wrong as a note on the CI run: it is read on the run's page and by its API, without the log. */
function annotate(what) {
  if (process.env.GITHUB_ACTIONS) console.log(`::error title=smoke::${what.replace(/%/g, '%25').replace(/\r?\n/g, '%0A')}`);
}
function check(ok, what) {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}`);
  if (!ok) {
    problems.push(what);
    snaps.push(snap(what));
  }
}
/** A section of the test (`--only`): an exception in it is a problem told, and the sections after it still run. */
async function section(name, run) {
  if (!wanted(name)) return;
  try {
    await run();
  } catch (e) {
    console.error(e);
    problems.push(`section ${name} ended early: ${e?.stack ?? e}`);
    await snap(`section ${name} ended early`);
  }
  // (what an exception left open: the first page is the browser's own)
  await Promise.allSettled(snaps);
  for (const p of (await browser.pages()).slice(1)) await p.close().catch(() => {});
}
process.on('uncaughtException', (e) => {
  console.error(e);
  [String(e?.stack ?? e), ...problems].forEach(annotate);
  void snap(String(e?.message ?? e)).finally(() => process.exit(1));
});

// 1. a made-up recording, worked a little
await section('1', async () => {
  const page = await open('?synth=1e6&gpu=webgl2&lang=en', 'synth');
  await pause(500);
  check(await until(async () => (await colours(page)) > 4), 'synth: the waveform is drawn');
  const box = await page.$('.canvas-box');
  const r = await box.boundingBox();
  await page.mouse.move(r.x + r.width * 0.6, r.y + r.height * 0.5);
  await page.mouse.wheel({ deltaY: -400 });
  await page.keyboard.press('F');
  await page.keyboard.press('Equal');
  await page.mouse.move(r.x + r.width * 0.5, r.y + r.height * 0.6);
  await page.mouse.down();
  await page.mouse.move(r.x + r.width * 0.3, r.y + r.height * 0.6, { steps: 6 });
  await page.mouse.up();
  // two fingers on a touch screen: apart to twice as far, the view half as long; their middle moved right, the view
  // to earlier times; no selection made by the first finger
  const span = () =>
    page.evaluate(async () => {
      const v = (await window.wireskein.state()).view.focused;
      return [v.from.t, v.to.t];
    });
  const touch = (type, pointerId, x, y) =>
    page.evaluate(
      ([type, pointerId, x, y]) => {
        const b = document.querySelector('.canvas-box');
        const r = b.getBoundingClientRect();
        b.dispatchEvent(new PointerEvent(type, { bubbles: true, pointerId, pointerType: 'touch', isPrimary: pointerId === 11, clientX: r.left + x * r.width, clientY: r.top + y * r.height }));
      },
      [type, pointerId, x, y],
    );
  const s0 = await span();
  await touch('pointerdown', 11, 0.45, 0.6);
  await touch('pointerdown', 12, 0.55, 0.6);
  await touch('pointermove', 11, 0.4, 0.6);
  await touch('pointermove', 12, 0.6, 0.6);
  await pause(200);
  const s1 = await span();
  const ratio = (s1[1] - s1[0]) / (s0[1] - s0[0]);
  check(ratio > 0.4 && ratio < 0.6, `touch: two fingers apart zoomed in (${s0} -> ${s1}, ${ratio.toFixed(3)})`);
  await touch('pointermove', 11, 0.5, 0.6);
  await touch('pointermove', 12, 0.7, 0.6);
  await pause(200);
  const s2 = await span();
  check(s2[0] < s1[0] && Math.abs(s2[1] - s2[0] - (s1[1] - s1[0])) <= 2, `touch: their middle moved right, the view to earlier times (${s1} -> ${s2})`);
  await touch('pointerup', 12, 0.7, 0.6);
  await touch('pointermove', 11, 0.2, 0.6);
  await touch('pointerup', 11, 0.2, 0.6);
  await pause(200);
  check((await span()).join() === s2.join() && !(await page.evaluate(() => window.__wsk.state().measure.selection)), 'touch: the finger left after a pinch moves nothing');
  // two fingers moved up together: the lanes scrolled (the core's `ScrollLanes`; the time's span kept), moved down
  // past the top: back to it. The lanes made taller than the panel first (undone after)
  const lines = await page.evaluate(() => window.__wsk.state().doc.lines);
  for (const key of lines) await page.evaluate((key) => window.wireskein.command({ SetChannelHeight: { key, height: 120 } }), key);
  const scroll = () => page.evaluate(async () => (await window.wireskein.state()).view.focused.scroll);
  const len = (s) => s[1] - s[0];
  const sv = await span();
  await touch('pointerdown', 31, 0.45, 0.8);
  await touch('pointerdown', 32, 0.55, 0.8);
  for (const y of [0.7, 0.6, 0.5, 0.4]) {
    await touch('pointermove', 31, 0.45, y);
    await touch('pointermove', 32, 0.55, y);
  }
  const scrolled = await until(() => scroll().then((v) => v > 0 && v));
  const sw = await span();
  check(scrolled > 100 && Math.abs(len(sw) - len(sv)) <= 2, `touch: two fingers moved up scroll the lanes (${scrolled} px), the span kept (${sv} -> ${sw})`);
  for (const y of [0.6, 0.8, 0.95]) {
    await touch('pointermove', 31, 0.45, y);
    await touch('pointermove', 32, 0.55, y);
  }
  await touch('pointerup', 31, 0.45, 0.95);
  await touch('pointerup', 32, 0.55, 0.95);
  check(await until(() => scroll().then((v) => v === 0)), 'touch: moved down past the top, the lanes back at it');
  for (const _ of lines) await page.evaluate(() => window.wireskein.command('Undo'));
  // one finger held still: lifted, the waveform's menu (closed again by Escape); held, then dragged, a range selected
  // (the view not zoomed to it); a finger that moves before is a pan, no menu
  const menuShown = () => page.evaluate(() => !!document.querySelector('.menu'));
  await touch('pointerdown', 21, 0.5, 0.6);
  await pause(800);
  await touch('pointerup', 21, 0.5, 0.6);
  check(await until(menuShown, 3000), 'touch: a long press shows the menu');
  await page.keyboard.press('Escape');
  await until(async () => !(await menuShown()), 3000);
  const s3 = await span();
  await touch('pointerdown', 22, 0.4, 0.6);
  await pause(800);
  await touch('pointermove', 22, 0.5, 0.6);
  await touch('pointermove', 22, 0.6, 0.6);
  await touch('pointerup', 22, 0.6, 0.6);
  const sel = await until(() => page.evaluate(() => window.__wsk.state().measure.selection), 3000);
  check(!!sel && (await span()).join() === s3.join() && !(await menuShown()), `touch: held, then dragged, a range selected (${JSON.stringify(sel)})`);
  // (let go: the sections after this one start with no range selected)
  await page.evaluate(() => window.__wsk.cmd('ClearRange'));
  await until(() => page.evaluate(() => !window.__wsk.state().measure.selection), 3000);
  await touch('pointerdown', 23, 0.5, 0.6);
  await touch('pointermove', 23, 0.45, 0.6);
  await pause(800);
  await touch('pointerup', 23, 0.45, 0.6);
  await pause(300);
  check(!(await menuShown()), 'touch: a finger that moved first is no long press');
  // the fingers lifted: the panels' widgets a finger's size (a moment after, past the tap's click); a mouse moved: as
  // they were
  const sizes = () =>
    page.evaluate(() => {
      const b = [...document.querySelectorAll('.under-head button, .under-body button')].find((x) => x.offsetParent);
      const row = [...document.querySelectorAll('.lrow')].find((x) => x.offsetParent);
      return {
        touch: 'touch' in document.documentElement.dataset,
        button: b ? b.getBoundingClientRect().height : 0,
        row: row ? row.getBoundingClientRect().height : 0,
        next: row?.nextElementSibling ? row.nextElementSibling.getBoundingClientRect().top - row.getBoundingClientRect().top : 0,
      };
    });
  check(await until(async () => (await sizes()).touch, 3000), 'touch: the screen used by touch once a finger is lifted');
  const big = await sizes();
  check(big.button >= 40, `touch: a panel's button a finger's size (${big.button} px)`);
  // a list's rows a finger high, the next one right below (the rows in view asked for at that height)
  check(await until(async () => { const z = await sizes(); return z.row >= 36 && z.next === z.row; }, 3000), `touch: a list's rows a finger high (${JSON.stringify(await sizes())})`);
  await page.evaluate(() => document.body.dispatchEvent(new PointerEvent('pointermove', { bubbles: true, pointerType: 'mouse', movementX: 3, movementY: 1 })));
  const small = await sizes();
  check(!small.touch && small.button > 0 && small.button < 32, `touch: a mouse moved, the widgets as they were (${small.button} px)`);
  check(await until(async () => (await sizes()).row === 20, 3000), `touch: a list's rows as they were (${JSON.stringify(await sizes())})`);
  await page.keyboard.press('Digit1');
  await page.keyboard.press('KeyM');
  await pause(300);
  const markers = await until(() => page.evaluate(() => window.__wsk.state().markers.length));
  const cursor = await until(() => page.evaluate(() => window.__wsk.state().measure.cursors[0]));
  check(markers >= 1, 'synth: M put a marker');
  check(!!cursor, `synth: 1 put cursor A (${cursor})`);
  // the palette (Ctrl+Shift+P), a command by name
  await page.keyboard.down('Control');
  await page.keyboard.down('Shift');
  await page.keyboard.press('KeyP');
  await page.keyboard.up('Shift');
  await page.keyboard.up('Control');
  await pause(200);
  check(await page.evaluate(() => !!document.querySelector('.palette input')), 'synth: Ctrl+Shift+P opens the palette');
  await page.keyboard.type('show all');
  await pause(200);
  await page.keyboard.press('Enter');
  // Japanese, from the core's catalogue
  await page.evaluate(() => document.querySelector('.top [data-open-settings]').click());
  check(await until(() => page.evaluate(() => !!document.querySelector('.settings [data-page="keys"]'))), 'settings: opened from the line at the top');
  await page.select('select[data-lang]', 'ja');
  const tabText = () => page.evaluate(() => [...document.querySelectorAll('.rtab, .top [data-open-settings], .under-tabs button')].map((t) => t.textContent).join('|'));
  await until(async () => (await tabText()).includes('設定'));
  const tabs = await tabText();
  check(tabs.includes('取り込み') && tabs.includes('設定'), `synth: the screen in Japanese (${tabs})`);
  await page.keyboard.press('Escape');
  check(await until(() => page.evaluate(() => !document.querySelector('.settings'))), 'settings: closed by Escape');
  // a list row chosen
  const row = await page.$('.lrow');
  if (row) await row.click();
  check(!!row, 'synth: the results list has rows');
  await pause(300);
  if (shots) await page.screenshot({ path: path.join(shots, 'smoke-synth.png') });
  check((await colours(page)) > 4, 'synth: still drawn after the input');
  // a digital line made from the analog one by a threshold with hysteresis, typed in the channels panel: its row and
  // lane, kept in the layout; let go again
  await page.evaluate(() => window.__wsk.showPanel('channels'));
  // (a channel's fields are in its details, shown for a channel when asked for: it is chosen under the table)
  await page.evaluate(() => window.__wsk.showPanel('detail'));
  const chooseChannel = (k) =>
    until(() =>
      page.evaluate((k) => {
        if (window.__wsk.state()?.detail?.subject?.Channel === k) return true;
        document.querySelector(`.crow[data-channel="${k}"] .item`)?.click();
        return false;
      }, k),
    );
  check(await chooseChannel('A0'), 'channels: one chosen, its details shown');
  const thr = 'input.threshold';
  check(!!(await until(() => page.evaluate((q) => !!document.querySelector(q), thr))), 'derived: the analog line\'s threshold field');
  const typeIn = (q, v) =>
    page.evaluate(
      (q, v) => {
        const i = document.querySelector(q);
        i.value = v;
        i.dispatchEvent(new Event('change', { bubbles: true }));
      },
      q,
      v,
    );
  await typeIn(thr, '1.4..1.9');
  const made = await until(() => page.evaluate(() => JSON.stringify(window.__wsk.state()?.layout?.derived ?? [])).then((d) => d.includes('A0_d') && d));
  check(!!made && made.includes('"low":1.4') && made.includes('"high":1.9'), `derived: A0_d in the layout (${made})`);
  check(
    await until(() => page.evaluate(() => (window.__wsk.state()?.layout?.order ?? []).some((r) => r.Channel === 'A0_d'))),
    'derived: its row in the channels panel',
  );
  await typeIn(thr, '');
  check(await until(() => page.evaluate(() => (window.__wsk.state()?.layout?.derived ?? []).length === 0)), 'derived: let go');
  check((await colours(page)) > 4, 'synth: still drawn after the derived line');
  // a math line typed below the channels (A0 doubled, M1): its row with its expression, kept in the layout; changed
  // in its row, then let go
  await page.evaluate(() => {
    const i = document.querySelector('.math input.math-new');
    i.value = 'A0 * 2';
    i.dispatchEvent(new InputEvent('input', { bubbles: true }));
    document.querySelector('.math button.math-add').click();
  });
  const mathMade = await until(() => page.evaluate(() => JSON.stringify(window.__wsk.state()?.layout?.math ?? [])).then((d) => d.includes('M1') && d));
  check(!!mathMade && mathMade.includes('A0 * 2'), `math: M1 in the layout (${mathMade})`);
  await chooseChannel('M1');
  check(!!(await until(() => page.evaluate(() => !!document.querySelector('input.math-expr')))), 'math: its details with its expression');
  check(await until(() => page.evaluate(() => document.querySelector('.math input.math-new').value === '')), 'math: the field emptied once made');
  await typeIn('input.math-expr', 'A0 + 1');
  check(await until(() => page.evaluate(() => window.__wsk.state()?.layout?.math?.[0]?.expr === 'A0 + 1')), 'math: changed in its row');
  await typeIn('input.math-expr', '');
  check(await until(() => page.evaluate(() => (window.__wsk.state()?.layout?.math ?? []).length === 0)), 'math: let go');
  check((await colours(page)) > 4, 'synth: still drawn after the math line');
  // the spectrum panel: worked out while it is shown (the view's, nothing selected), its window changed, then closed
  await page.evaluate(() => window.__wsk.showPanel('spectrum'));
  const specN = await until(() => page.evaluate(() => window.__wsk.state()?.tools?.spectrum?.view?.n ?? 0));
  check(specN > 1 && (await page.evaluate(() => !!document.querySelector('.spectrum polyline')?.getAttribute('points'))), `spectrum: worked out and drawn (${specN} samples)`);
  await page.select('select[data-spectrum-window]', 'FlatTop');
  check(await until(() => page.evaluate(() => window.__wsk.state()?.tools?.spectrum?.window === 'FlatTop')), 'spectrum: its window changed');
  // cut in 4 and averaged, then each bin's most; the markers: the first at the peak, the second by a click on the plot
  await typeIn('input[data-spectrum-segments]', '4');
  check(await until(() => page.evaluate(() => window.__wsk.state()?.tools?.spectrum?.view?.segments === 4)), 'spectrum: cut in 4 and averaged');
  await page.click('input[data-spectrum-hold]');
  check(await until(() => page.evaluate(() => window.__wsk.state()?.tools?.spectrum?.max_hold === true)), 'spectrum: the most held');
  await page.click('button[data-spectrum-at-peak="0"]');
  check(await until(() => page.evaluate(() => window.__wsk.state()?.tools?.spectrum?.marker_at?.[0] != null)), 'spectrum: marker 1 at the peak');
  const svg = await page.$('.spectrum svg');
  // in view first: the side group holds the summary too, the plot may start low
  await svg.evaluate((e) => e.scrollIntoView({ block: 'center' }));
  const sbox = await svg.boundingBox();
  await page.mouse.click(sbox.x + sbox.width * 0.6, sbox.y + sbox.height / 2, { button: 'right' });
  check(
    await until(() =>
      page.evaluate(() => {
        const sp = window.__wsk.state()?.tools?.spectrum;
        return sp?.marker_at?.[1] != null && !!document.querySelector('.spectrum line.marker[data-spectrum-mline="1"]') && (sp?.view?.delta ?? '').startsWith('Δ');
      }),
    ),
    'spectrum: marker 2 by a click, their difference',
  );
  // the pieces overlapping by half, the frequency axis logarithmic, the phase in place of the levels
  await page.click('input[data-spectrum-overlap]');
  check(
    await until(() => page.evaluate(() => (window.__wsk.state()?.tools?.spectrum?.view?.overlap ?? false) && !!document.querySelector('[data-spectrum-pieces]')?.textContent?.includes('50 %'))),
    'spectrum: the pieces overlapping by half',
  );
  await page.click('input[data-spectrum-log]');
  check(
    await until(() =>
      page.evaluate(() => {
        const v = window.__wsk.state()?.tools?.spectrum?.view;
        return v?.axis?.log === true && v.axis.lo > 0 && document.querySelectorAll('[data-spectrum-freqs] span').length >= 2;
      }),
    ),
    'spectrum: the frequency axis logarithmic',
  );
  await page.click('input[data-spectrum-phase]');
  check(
    await until(() =>
      page.evaluate(() => {
        const v = window.__wsk.state()?.tools?.spectrum?.view;
        return v?.unit === '°' && v.range[0] === -180 && !!document.querySelector('[data-spectrum-peak-phase]') && !!document.querySelector('[data-spectrum-marker-phase="0"]');
      }),
    ),
    'spectrum: the phase drawn, the peak and the markers read with theirs',
  );
  for (const k of ['phase', 'log', 'overlap']) await page.click(`input[data-spectrum-${k}]`);
  check(
    await until(() =>
      page.evaluate(() => {
        const sp = window.__wsk.state()?.tools?.spectrum;
        return sp && !sp.phase && !sp.log_freq && !sp.overlap;
      }),
    ),
    'spectrum: back to the levels on a linear axis, side by side',
  );
  // the most held over time: zoomed in, held, the view moved (a second spectrum taken in), cleared, let go
  await page.evaluate(() => window.__wsk.cmd('ZoomIn'));
  await page.click('input[data-spectrum-persist]');
  check(await until(() => page.evaluate(() => window.__wsk.state()?.tools?.spectrum?.view?.held === 1)), 'spectrum: held over time');
  // (to later times: a zoom by a command keeps the left edge, which is the recording's start here)
  await page.evaluate(() => window.__wsk.cmd({ Pan: { px: 100 } }));
  check(
    await until(() => page.evaluate(() => window.__wsk.state()?.tools?.spectrum?.view?.held === 2 && document.querySelector('[data-spectrum-held]')?.dataset.spectrumHeld === '2')),
    'spectrum: the view moved, a second spectrum held with it',
  );
  await page.click('button[data-spectrum-hold-clear]');
  check(await until(() => page.evaluate(() => window.__wsk.state()?.tools?.spectrum?.view?.held === 1)), 'spectrum: what is held cleared');
  await page.click('input[data-spectrum-persist]');
  check(await until(() => page.evaluate(() => window.__wsk.state()?.tools?.spectrum?.view?.held === 0 && !document.querySelector('[data-spectrum-held]'))), 'spectrum: hold let go');
  // autoset (≈ on the view's bar): five periods of the first analog line, the analog lines fitted to them
  const autoBack = await page.evaluate(() => window.__wsk.state()?.views?.[0]?.back ?? 0);
  await page.evaluate(() => document.querySelector('button[data-autoset]')?.click());
  check(
    await until(() =>
      page.evaluate((b) => {
        const s = window.__wsk.state();
        const a = s?.doc?.analog?.[0];
        const c = (s?.layout?.channels ?? []).find((x) => x.key === a);
        return (s?.views?.[0]?.back ?? 0) > b && !!c?.range;
      }, autoBack),
    ),
    'autoset: the view on its periods, the analog line fitted',
  );
  // XY: A0 against a math line of it doubled (M1): drawn, swapped; the math line let go, one line is not enough
  await page.evaluate(() => window.__wsk.showPanel('channels'));
  await until(() => page.evaluate(() => !!document.querySelector('.math input.math-new')));
  await page.evaluate(() => {
    const i = document.querySelector('.math input.math-new');
    i.value = 'A0 * 2';
    i.dispatchEvent(new InputEvent('input', { bubbles: true }));
    document.querySelector('.math button.math-add').click();
  });
  await until(() => page.evaluate(() => (window.__wsk.state()?.layout?.math ?? []).length === 1));
  await page.evaluate(() => window.__wsk.showPanel('xy'));
  check(
    await until(() =>
      page.evaluate(() => {
        const x = window.__wsk.state()?.tools?.xy;
        return x?.x === 'A0' && x?.y === 'M1' && x?.view?.points > 1 && (document.querySelector('.xy path')?.getAttribute('d') ?? '').startsWith('M');
      }),
    ),
    'xy: A0 against M1 drawn',
  );
  await page.click('button[data-xy-swap]');
  check(await until(() => page.evaluate(() => window.__wsk.state()?.tools?.xy?.x === 'M1' && window.__wsk.state()?.tools?.xy?.y === 'A0')), 'xy: X and Y swapped');
  // coloured by time: the points in pieces; a click puts cursor A, Shift and a click B, read with their difference
  await page.click('input[data-xy-time-color]');
  check(await until(() => page.evaluate(() => (window.__wsk.state()?.tools?.xy?.view?.pieces ?? []).length > 1 && document.querySelectorAll('.xy path').length > 1)), 'xy: coloured by time');
  const xyBox = await page.evaluate(() => {
    const el = document.querySelector('.xy svg');
    // (the lists below keep one height: the square is taller than its panel, so its top is brought into the panel and
    // the presses kept to the part of it in sight)
    el.scrollIntoView({ block: 'start' });
    const r = el.getBoundingClientRect();
    const seen = Math.min(r.bottom, el.closest('.upanel, .dv-content-container, body').getBoundingClientRect().bottom, window.innerHeight) - r.top;
    return { x: r.left, y: r.top, w: r.width, h: Math.min(r.height, seen / 0.35) };
  });
  // (in its upper part: the square's lower part can be below the page's window, and scrolling to it moves the rest)
  await page.mouse.click(xyBox.x + xyBox.w * 0.25, xyBox.y + xyBox.h * 0.3);
  await page.keyboard.down('Shift');
  await page.mouse.click(xyBox.x + xyBox.w * 0.75, xyBox.y + xyBox.h * 0.15);
  await page.keyboard.up('Shift');
  const xyRead = await until(() => page.evaluate(() => document.querySelectorAll('[data-xy-cursor]').length === 2 && document.querySelectorAll('[data-xy-read]').length === 3));
  const xyCursors = xyRead || (await page.evaluate(() => JSON.stringify({ cursors: window.__wsk.state()?.tools?.xy?.cursors, read: window.__wsk.state()?.tools?.xy?.view?.read })));
  check(xyRead, `xy: cursors A and B read${xyRead ? '' : ` (${xyCursors})`}`);
  await page.click('button[data-xy-clear]');
  check(await until(() => page.evaluate(() => (window.__wsk.state()?.tools?.xy?.cursors ?? []).every((c) => c == null))), 'xy: cursors cleared');
  await page.evaluate(() => window.__wsk.showPanel('channels'));
  await chooseChannel('M1');
  await until(() => page.evaluate(() => !!document.querySelector('input.math-expr')));
  await typeIn('input.math-expr', '');
  await until(() => page.evaluate(() => (window.__wsk.state()?.layout?.math ?? []).length === 0));
  await page.evaluate(() => window.__wsk.showPanel('xy'));
  const xyAlone = await until(() => page.evaluate(() => window.__wsk.state()?.tools?.xy?.on && !window.__wsk.state()?.tools?.xy?.view));
  const xyNow = xyAlone || (await page.evaluate(() => JSON.stringify({ ...window.__wsk.state()?.tools?.xy, view: !!window.__wsk.state()?.tools?.xy?.view, math: window.__wsk.state()?.layout?.math })));
  check(xyAlone, `xy: one analog line is not enough${xyAlone ? '' : ` (${xyNow})`}`);
  // persistence: A0's periods over each other on the canvas (some cell lit), three periods a sweep typed
  await page.evaluate(() => window.__wsk.showPanel('persist'));
  check(
    await until(() =>
      page.evaluate(() => {
        const p = window.__wsk.state()?.tools?.persist;
        const c = document.querySelector('.persist canvas');
        // the grid as large as the canvas is drawn (a cell a pixel or so, rounded up to 32), not stretched
        const want = Math.ceil((c?.clientWidth ?? 0) * (window.devicePixelRatio || 1) / 32) * 32;
        if (p?.line !== 'A0' || !(p?.view?.sweeps > 0) || c?.width !== p.view.cols || p.view.cols !== Math.min(Math.max(want, 64), 2048)) return false;
        const d = c.getContext('2d').getImageData(0, 0, c.width, c.height).data;
        return d.some((x, i) => i % 4 === 3 && x > 0);
      }),
    ),
    'persist: A0\'s sweeps drawn on a grid of the canvas\'s size',
  );
  await typeIn('input[data-persist-periods]', '3');
  check(await until(() => page.evaluate(() => window.__wsk.state()?.tools?.persist?.periods === 3)), 'persist: three periods a sweep');
  // the trigger on the falling edges, the lane's scale; the level drawn across the grid
  await page.select('select[data-persist-slope]', 'Falling');
  await page.select('select[data-persist-y]', 'Lane');
  check(
    await until(() =>
      page.evaluate(() => {
        const p = window.__wsk.state()?.tools?.persist;
        return p?.slope === 'Falling' && p?.y === 'Lane' && p?.view?.slope === 'Falling' && p?.view?.sweeps > 0 && !!document.querySelector('.persist .level');
      }),
    ),
    'persist: falling edges, the lane\'s scale, the level drawn',
  );
  // a level typed outside the line's swing: nothing to draw; empty: the middle again
  await typeIn('input[data-persist-level]', '1000');
  check(await until(() => page.evaluate(() => window.__wsk.state()?.tools?.persist?.level === 1000 && !window.__wsk.state()?.tools?.persist?.view)), 'persist: a level outside the swing crosses nothing');
  await typeIn('input[data-persist-level]', '');
  check(await until(() => page.evaluate(() => window.__wsk.state()?.tools?.persist?.level == null && !!window.__wsk.state()?.tools?.persist?.view)), 'persist: the level back to the middle');
  // a holdoff longer than the range: every crossing after the first left out, said; empty: none again
  await typeIn('input[data-persist-holdoff]', '1 s');
  check(await until(() => page.evaluate(() => window.__wsk.state()?.tools?.persist?.holdoff != null && window.__wsk.state()?.tools?.persist?.view?.held > 0 && !!document.querySelector('[data-persist-held]'))), 'persist: a holdoff leaves crossings out');
  await typeIn('input[data-persist-holdoff]', '');
  check(await until(() => page.evaluate(() => window.__wsk.state()?.tools?.persist?.holdoff == null && window.__wsk.state()?.tools?.persist?.view?.held === 0)), 'persist: no holdoff again');
  // the mask test: the sweeps tested against the band made from them, the band drawn, the count shown; kept; a reach
  // up and down as wide as the line's swing: none failed
  await page.click('input[data-mask-on]');
  check(
    await until(() =>
      page.evaluate(() => {
        const m = window.__wsk.state()?.tools?.persist?.view?.mask;
        return m?.tested > 0 && (m?.band ?? '').startsWith('M') && !!document.querySelector('.persist svg.band path') && !!document.querySelector('[data-mask-failed]');
      }),
    ),
    'mask: the sweeps tested, the band drawn',
  );
  await page.click('button[data-mask-keep]');
  check(await until(() => page.evaluate(() => window.__wsk.state()?.tools?.persist?.mask?.kept === true && window.__wsk.state()?.tools?.persist?.view?.mask?.kept === true)), 'mask: the band kept');
  await page.click('button[data-mask-free]');
  await typeIn('input[data-mask-y]', '1000');
  check(await until(() => page.evaluate(() => window.__wsk.state()?.tools?.persist?.mask?.y_tol === 1000 && window.__wsk.state()?.tools?.persist?.view?.mask?.failed === 0)), 'mask: a wide band, none failed');
  // a polygon drawn by hand: four corners clicked on the grid (a strip a twentieth of the sweep wide, nearly its whole
  // height: every sweep goes through it), closed; its path drawn, the sweeps failing in it though the band is wide;
  // the band let go (its edges not drawn); the polygons removed: none failed
  await page.click('button[data-mask-draw]');
  await until(() => page.evaluate(() => !!document.querySelector('button[data-mask-close]')));
  for (const [x, y] of [[0.55, 0.02], [0.6, 0.02], [0.6, 0.98], [0.55, 0.98]]) {
    await page.evaluate(([x, y]) => {
      const g = document.querySelector('.persist');
      const r = g.getBoundingClientRect();
      g.dispatchEvent(new MouseEvent('click', { bubbles: true, clientX: r.left + x * r.width, clientY: r.top + y * r.height }));
    }, [x, y]);
  }
  check(await until(() => page.evaluate(() => !!document.querySelector('.persist svg.band path.drawn') && !document.querySelector('button[data-mask-close]').disabled)), 'mask: a polygon\'s corners drawn');
  await page.click('button[data-mask-close]');
  check(
    await until(() =>
      page.evaluate(() => {
        const p = window.__wsk.state()?.tools?.persist;
        return p?.mask?.polygons === 1 && p?.view?.mask?.failed > 0 && p?.view?.mask?.failed === p?.view?.mask?.tested && !!document.querySelector('.persist svg.band path.polygon');
      }),
    ),
    'mask: a polygon drawn, the sweeps through it failed',
  );
  // its corners on the grid: the first dragged to the left (its place across the sweep follows), the last taken away
  // by a right click (three left); a second polygon taken away alone by its button, the first kept
  const cornerAt = (id) =>
    page.evaluate((id) => {
      const el = document.querySelector(`.persist .corner[data-corner="${id}"]`);
      // (the panel scrolled to it: the mouse reaches only what is shown)
      el?.scrollIntoView({ block: 'center' });
      const r = el?.getBoundingClientRect();
      return r ? [r.left + r.width / 2, r.top + r.height / 2] : null;
    }, id);
  const corners = () => page.evaluate(() => window.__wsk.state()?.tools?.persist?.view?.mask?.corners ?? []);
  check(await until(async () => (await page.$$('.persist .corner')).length === 4), 'mask: the polygon\'s four corners shown');
  const c0 = await cornerAt('0-0');
  const grid = await page.evaluate(() => {
    const r = document.querySelector('.persist').getBoundingClientRect();
    return [r.left, r.width];
  });
  await page.mouse.move(c0[0], c0[1]);
  await page.mouse.down();
  await page.mouse.move(c0[0] - 0.1 * grid[1], c0[1], { steps: 4 });
  await page.mouse.up();
  check(
    await until(async () => {
      const c = await corners();
      return c.length === 1 && Math.abs(c[0][0][0] - 0.45) < 0.02 && Math.abs(c[0][1][0] - 0.6) < 0.01;
    }),
    `mask: a corner dragged across the sweep (${JSON.stringify((await corners())[0]?.[0])})`,
  );
  const c3 = await cornerAt('0-3');
  await page.mouse.click(c3[0], c3[1], { button: 'right' });
  check(await until(async () => (await corners())[0]?.length === 3 && (await page.$$('.persist .corner')).length === 3), 'mask: a corner taken away by a right click');
  await page.evaluate(() => window.wireskein.command({ Persist: { Mask: { AddPolygon: [[0.1, 0], [0.2, 0], [0.2, 0.5]] } } }));
  check(await until(() => page.evaluate(() => !!document.querySelector('button[data-mask-remove="1"]'))), 'mask: a second polygon, a button for each');
  await page.click('button[data-mask-remove="1"]');
  check(await until(async () => (await corners()).length === 1 && (await corners())[0].length === 3), 'mask: the second polygon taken away alone');
  // a click on an edge adds a corner there; a drag inside the polygon moves it whole, with Ctrl a copy; its copy
  // button puts one beside it
  const on = (x, y) =>
    page.evaluate(
      ([x, y]) => {
        const g = document.querySelector('.persist');
        g.scrollIntoView({ block: 'center' });
        const r = g.getBoundingClientRect();
        return [r.left + x * r.width, r.top + y * r.height, r.width];
      },
      [x, y],
    );
  const [ex, ey] = await on(0.6, 0.5);
  await page.mouse.click(ex, ey);
  check(
    await until(async () => {
      const c = await corners();
      return c[0]?.length === 4 && Math.abs(c[0][2][0] - 0.6) < 0.01 && Math.abs(c[0][2][1] - 0.5) < 0.02;
    }),
    `mask: a corner added by a click on an edge (${JSON.stringify((await corners())[0])})`,
  );
  const [ix, iy, w] = await on(0.57, 0.3);
  await page.mouse.move(ix, iy);
  await page.mouse.down();
  await page.mouse.move(ix - 0.2 * w, iy, { steps: 4 });
  await page.mouse.up();
  check(
    await until(async () => {
      const c = await corners();
      return c.length === 1 && Math.abs(c[0][0][0] - 0.25) < 0.02 && Math.abs(c[0][1][0] - 0.4) < 0.02;
    }),
    `mask: a polygon dragged whole (${JSON.stringify((await corners())[0]?.[0])})`,
  );
  const [jx, jy] = await on(0.37, 0.3);
  await page.keyboard.down('Control');
  await page.mouse.move(jx, jy);
  await page.mouse.down();
  await page.mouse.move(jx + 0.3 * w, jy, { steps: 4 });
  await page.mouse.up();
  await page.keyboard.up('Control');
  check(
    await until(async () => {
      const c = await corners();
      return c.length === 2 && Math.abs(c[0][0][0] - 0.25) < 0.02 && Math.abs(c[1][0][0] - 0.55) < 0.02;
    }),
    `mask: a copy dragged with Ctrl (${JSON.stringify((await corners()).map((c) => c[0]))})`,
  );
  await page.click('button[data-mask-copy="0"]');
  check(
    await until(async () => {
      const c = await corners();
      return c.length === 3 && Math.abs(c[2][0][0] - 0.3) < 0.02;
    }),
    'mask: a copy beside it by its button',
  );
  // a finger held still on a corner of the copy (no right button on a touch screen): taken away, the rest as they were
  await page.evaluate(async () => {
    const el = document.querySelector('.persist .corner[data-corner="2-1"]');
    const r = el.getBoundingClientRect();
    const at = { bubbles: true, pointerId: 31, pointerType: 'touch', isPrimary: true, clientX: r.left + r.width / 2, clientY: r.top + r.height / 2 };
    el.dispatchEvent(new PointerEvent('pointerdown', { ...at, button: 0 }));
    await new Promise((f) => setTimeout(f, 800));
    el.dispatchEvent(new PointerEvent('pointerup', at));
  });
  check(
    await until(async () => {
      const c = await corners();
      return c.length === 3 && c[2].length === 3 && c[0].length === 4 && c[1].length === 4;
    }),
    `mask: a corner taken away by a finger held on it (${JSON.stringify((await corners()).map((c) => c.length))})`,
  );
  await page.click('button[data-mask-remove="2"]');
  await until(async () => (await corners()).length === 2);
  await page.click('button[data-mask-remove="1"]');
  await until(async () => (await corners()).length === 1);
  // (the rows above are drawn again after the removal: a click that lands while they are is lost, so the box is
  // pressed until the state has it)
  for (let i = 0; i < 3; i++) {
    await page.click('input[data-mask-band]');
    if (await until(() => page.evaluate(() => window.__wsk.state()?.tools?.persist?.mask?.band === false), 3000)) break;
  }
  check(await until(() => page.evaluate(() => window.__wsk.state()?.tools?.persist?.mask?.band === false && document.querySelectorAll('.persist svg.band path').length === 1)), 'mask: the band let go, the polygon alone');
  await page.click('button[data-mask-clear]');
  check(await until(() => page.evaluate(() => window.__wsk.state()?.tools?.persist?.mask?.polygons === 0 && window.__wsk.state()?.tools?.persist?.view?.mask?.failed === 0)), 'mask: the polygons removed');
  // the edits undone (the polygon back), done again (gone again), undone once more (back) and done again
  const maskOf = () => page.evaluate(() => window.__wsk.state()?.tools?.persist?.mask);
  check(await until(async () => (await maskOf())?.undo > 0 && (await maskOf())?.redo === 0), 'mask: edits to undo');
  await page.click('button[data-mask-undo]');
  check(await until(async () => (await maskOf())?.polygons === 1 && (await maskOf())?.redo === 1), 'mask: the removal undone');
  await page.click('button[data-mask-redo]');
  check(await until(async () => (await maskOf())?.polygons === 0 && (await maskOf())?.redo === 0), 'mask: done again');
  await page.click('button[data-mask-undo]');
  await until(async () => (await maskOf())?.polygons === 1);
  // a new edit lets what was undone go
  await page.click('button[data-mask-clear]');
  check(await until(async () => (await maskOf())?.polygons === 0 && (await maskOf())?.redo === 0 && (await page.evaluate(() => document.querySelector('button[data-mask-redo]')?.disabled))), 'mask: a new edit, nothing to redo');
  await page.click('input[data-mask-band]');
  await page.click('input[data-mask-on]');
  // a picture of the persistence panel by the API (as the desktop app's ?panel=): one of its own at the size asked,
  // the sweeps' canvas in it (pixels in the accent colour); the panel on the screen still worked out, its grid its
  // own size again; another name refused with the names
  const gridOf = () => page.evaluate(() => {
    const p = window.__wsk.state()?.tools?.persist;
    return p?.on && p?.view ? `${p.view.cols}x${p.view.rows}` : null;
  });
  const grid0 = await gridOf();
  const pp = await page.evaluate(async () => {
    const r = await window.wireskein.request('GET', '/api/screenshot?panel=persist&width=640&height=420&scale=1');
    if (r.status !== 200) return { status: r.status, error: r.body?.error };
    const im = await createImageBitmap(r.body);
    const c = document.createElement('canvas');
    c.width = im.width;
    c.height = im.height;
    const x = c.getContext('2d');
    x.drawImage(im, 0, 0);
    const d = x.getImageData(0, 0, c.width, c.height).data;
    let accent = 0;
    for (let i = 0; i < d.length; i += 4) if (d[i] > 90 && d[i] - d[i + 2] > 50 && d[i + 1] - d[i + 2] > 20) accent++;
    return { type: r.body.type, w: im.width, h: im.height, accent };
  });
  check(pp.type === 'image/png' && pp.w === 640 && pp.h === 420 && pp.accent > 300, `panel picture: the persistence panel drawn on its own (${JSON.stringify(pp)})`);
  if (shots) {
    const b64 = await page.evaluate(async () => {
      const b = await window.wireskein.panelShot({ panel: 'persist', width: 640, height: 420, scale: 1 });
      return btoa(Array.from(new Uint8Array(await b.arrayBuffer()), (x) => String.fromCharCode(x)).join(''));
    });
    fs.writeFileSync(path.join(shots, 'smoke-panel-persist.png'), Buffer.from(b64, 'base64'));
  }
  check(!!grid0 && !!(await until(async () => (await gridOf()) === grid0)), `panel picture: the panel shown kept on, its grid as before (${grid0}, ${await gridOf()})`);
  const badp = await page.evaluate(() => window.wireskein.request('GET', '/api/screenshot?panel=nope'));
  check(badp.status === 400 && /^panel: one of summary, measure, markers, .*, persist, .*terminal-ID.* \(not nope\)$/.test(badp.body?.error ?? ''), `panel picture: another name refused (${badp.status} ${badp.body?.error})`);
  // the analog trigger searched in the recording: A0 rising through its middle over the whole part, a holdoff of an
  // eighth of it (a few hits), gone to, a marker at each
  await page.evaluate(() => window.__wsk.showPanel('pattern'));
  await until(() => page.evaluate(() => !!document.querySelector('select[data-analog-line]')));
  await page.evaluate(() => {
    const s = document.querySelector('select[data-analog-line]');
    s.value = 'A0';
    s.dispatchEvent(new Event('change', { bubbles: true }));
    const sc = document.querySelector('select[data-scope="pattern"]');
    sc.value = 'Whole';
    sc.dispatchEvent(new Event('change', { bubbles: true }));
  });
  await until(() => page.evaluate(() => window.__wsk.state()?.tools?.pattern?.pattern?.analog?.line === 'A0' && !!document.querySelector('input[data-analog-field="2"]')));
  const eighth = await page.evaluate(() => window.__wsk.state().doc.n_ticks / window.__wsk.state().doc.tick_hz / 8);
  await typeIn('input[data-analog-field="2"]', `${eighth}s`);
  const held = await until(() => page.evaluate(() => window.__wsk.state()?.tools?.pattern?.pattern?.analog?.holdoff > 0));
  await page.click('button[data-pattern-run]');
  const ahits = await until(() => page.evaluate(() => window.__wsk.state()?.tools?.pattern?.count));
  check(held && ahits >= 2 && ahits <= 9, `analog trigger: A0's rising crossings with a holdoff (${ahits} hits)`);
  const m0 = await page.evaluate(() => window.__wsk.state().markers.length);
  await page.click('button[data-pattern-next]');
  check(await until(() => page.evaluate(() => Number.isInteger(window.__wsk.state()?.tools?.pattern?.cur))), 'analog trigger: the next hit shown');
  await page.click('button[data-pattern-mark]');
  check(await until(() => page.evaluate((n) => window.__wsk.state().markers.length === n, m0 + ahits)), 'analog trigger: a marker at each hit');
  await page.evaluate(() => {
    const s = document.querySelector('select[data-analog-line]');
    s.value = '';
    s.dispatchEvent(new Event('change', { bubbles: true }));
  });
  await until(() => page.evaluate(() => !window.__wsk.state()?.tools?.pattern?.pattern?.analog));
  await page.evaluate(() => window.__wsk.showPanel('channels'));
  await until(() => page.evaluate(() => !!document.querySelector('.channels .crow')));
  // a row dragged by its handle in the channels panel and dropped on the upper half of the first row: it goes first
  const order0 = await page.evaluate(() => (window.__wsk.state()?.layout?.order ?? []).map((r) => r.Channel ?? `bus${r.Bus}`));
  await page.evaluate(() => {
    const rows = document.querySelectorAll('.channels .crow');
    const last = rows[rows.length - 1];
    const first = rows[0];
    const dt = new DataTransfer();
    last.querySelector('.handle').dispatchEvent(new DragEvent('dragstart', { bubbles: true, dataTransfer: dt }));
    const r = first.getBoundingClientRect();
    const at = { bubbles: true, cancelable: true, dataTransfer: dt, clientX: r.left + 4, clientY: r.top + 2 };
    first.dispatchEvent(new DragEvent('dragover', at));
    first.dispatchEvent(new DragEvent('drop', at));
  });
  const want = [order0[order0.length - 1], ...order0.slice(0, -1)].join(' ');
  check(
    await until(() => page.evaluate((w) => (window.__wsk.state()?.layout?.order ?? []).map((r) => r.Channel ?? `bus${r.Bus}`).join(' ') === w, want)),
    `channels: a row dragged to the top (${order0.join(' ')} -> ${want})`,
  );
  // a callout put from the markers panel, drawn over the waves; its text changed in its row, then gone
  await page.evaluate(() => window.__wsk.showPanel('markers'));
  await until(() => page.evaluate(() => !!document.querySelector('button.callout-add')));
  await page.evaluate(() => document.querySelector('button.callout-add').click());
  check(!!(await until(() => page.evaluate(() => !!document.querySelector('.callout textarea.callout-text')))), 'callout: its row in the markers panel');
  await typeIn('.callout textarea.callout-text', 'late ACK');
  check(await until(() => page.evaluate(() => window.__wsk.state()?.callouts?.[0]?.text === 'late ACK')), 'callout: its text changed');
  check((await colours(page)) > 4, 'synth: still drawn with a callout');
  // its colour chosen in its row; pointed at the selection (a band), its arrow at the band's middle
  await page.evaluate(() => {
    const i = document.querySelector('.callout input.callout-color');
    i.value = '#00ff00';
    i.dispatchEvent(new Event('change', { bubbles: true }));
  });
  check(await until(() => page.evaluate(() => window.__wsk.state()?.callouts?.[0]?.color === '#00ff00')), 'callout: its colour');
  const n = await page.evaluate(() => window.__wsk.state().doc.n_ticks);
  const [a0, a1] = [Math.round(n * 0.2), Math.round(n * 0.4)];
  await page.evaluate(([t0, t1]) => window.__wsk.cmd({ SelectRange: { t0, t1 } }), [a0, a1]);
  await until(() => page.evaluate(() => !!document.querySelector('.callout button.callout-to-range')));
  await page.evaluate(() => document.querySelector('.callout button.callout-to-range').click());
  check(await until(() => page.evaluate((e) => window.__wsk.state()?.callouts?.[0]?.end === e, a1)), 'callout: pointed at the selection');
  // its text changed in place: a double click on its box (put 60 px below its tip), typed, Ctrl+Enter. The box where a
  // frame drawn after the commands put it (the core takes the pointer on the boxes of the last frame it made, as the
  // screen shows them: a click where the box will be, before that frame comes, misses it; it came after 300 ms on a
  // busy machine)
  const v = await page.evaluate(() => window.__wsk.state().views[0].id);
  const b0 = await page.evaluate(async ([n, v]) => {
    const s = window.__wsk.state();
    const b0 = window.__wsk.callouts(v)[0]?.box ?? null;
    await window.__wsk.cmd({ ShowRange: { t0: 0, t1: n } });
    await window.__wsk.cmd({ MoveCallout: { id: s.callouts[0].id, dx: 0, dy: 60 } });
    return b0;
  }, [n, v]);
  await until(() => page.evaluate(([v, b0]) => {
    const b = window.__wsk.callouts(v)[0]?.box;
    return !!b && JSON.stringify(b) !== JSON.stringify(b0);
  }, [v, b0]));
  const atBox = await page.evaluate(([v]) => {
    const c = window.__wsk.callouts(v)[0];
    const box = document.querySelector('.canvas-box');
    const r = box.getBoundingClientRect();
    const [x, y] = [(c.box[0] + c.box[2]) / 2, (c.box[1] + c.box[3]) / 2];
    box.dispatchEvent(new MouseEvent('dblclick', { bubbles: true, clientX: r.left + x, clientY: r.top + y }));
    return { box: c.box.map(Math.round), lanes_top: window.__wsk.areas(v).lanes_top };
  }, [v]);
  const editing = !!(await until(() => page.evaluate(() => !!document.querySelector('textarea.callout-edit'))));
  check(editing, `callout: edited in place${editing ? '' : ` (its box ${JSON.stringify(atBox)})`}`);
  await page.evaluate(() => {
    const e = document.querySelector('textarea.callout-edit');
    e.value = 'reset here';
    e.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', ctrlKey: true, bubbles: true }));
  });
  check(await until(() => page.evaluate(() => window.__wsk.state()?.callouts?.[0]?.text === 'reset here')), 'callout: its text changed in place');
  // arrows from the same box to two picked lines (↗), one taken away; the box made bigger, then back to its text (▭)
  await page.evaluate(() => {
    const keys = (window.__wsk.state()?.layout?.order ?? []).map((r) => r.Channel).filter((c) => c != null);
    window.__wsk.cmd({ PickChannels: { keys: keys.slice(0, 2) } });
  });
  await until(() => page.evaluate(() => !!document.querySelector('.callout button.callout-arrows')));
  await page.evaluate(() => document.querySelector('.callout button.callout-arrows').click());
  const more = await until(() => page.evaluate(() => (window.__wsk.state()?.callouts?.[0]?.more ?? []).length));
  check(
    more >= 1 && (await until(() => page.evaluate((m) => document.querySelectorAll('.callout-more').length === m, more))),
    `callout: arrows to the picked lines (${more}), listed`,
  );
  // an arrow's own colour, then the callout's again
  await page.evaluate(() => {
    const e = document.querySelector('.callout-more input.callout-more-color');
    e.value = '#ff0000';
    e.dispatchEvent(new Event('change', { bubbles: true }));
  });
  check(await until(() => page.evaluate(() => window.__wsk.state()?.callouts?.[0]?.more?.[0]?.color === '#ff0000')), "callout: an arrow's own colour");
  await until(() => page.evaluate(() => !!document.querySelector('.callout-more button.callout-more-color-off')));
  await page.evaluate(() => document.querySelector('.callout-more button.callout-more-color-off').click());
  check(await until(() => page.evaluate(() => window.__wsk.state()?.callouts?.[0]?.more?.[0]?.color === null)), "callout: the arrow in the callout's colour again");
  await page.evaluate(() => document.querySelector('.callout-more button.callout-more-remove').click());
  check(await until(() => page.evaluate((m) => (window.__wsk.state()?.callouts?.[0]?.more ?? []).length === m - 1, more)), 'callout: an arrow taken away');
  await page.evaluate(() => {
    const c = window.__wsk.state().callouts[0];
    window.__wsk.cmd({ ResizeCallout: { id: c.id, size: [240, 90] } });
    window.__wsk.cmd({ PickChannels: { keys: [] } });
  });
  check(await until(() => page.evaluate(() => (window.__wsk.state()?.callouts?.[0]?.size ?? [])[0] === 240)), 'callout: its box made bigger');
  check((await colours(page)) > 4, 'synth: still drawn with a bigger callout');
  // narrower than its text: wrapped, still drawn
  await page.evaluate(() => {
    const c = window.__wsk.state().callouts[0];
    window.__wsk.cmd({ ResizeCallout: { id: c.id, size: [30, 16] } });
  });
  check(await until(() => page.evaluate(() => (window.__wsk.state()?.callouts?.[0]?.size ?? [])[0] === 30)), 'callout: its box narrower than its text');
  check((await colours(page)) > 4, 'synth: still drawn with its text wrapped');
  await until(() => page.evaluate(() => !!document.querySelector('.callout button.callout-fit')));
  await page.evaluate(() => document.querySelector('.callout button.callout-fit').click());
  check(await until(() => page.evaluate(() => window.__wsk.state()?.callouts?.[0]?.size == null)), 'callout: its box back to its text');
  await page.evaluate(() => document.querySelector('.callout button.callout-remove').click());
  check(await until(() => page.evaluate(() => (window.__wsk.state()?.callouts ?? []).length === 0)), 'callout: gone');
  // a name beside the waves Ctrl+clicked: picked (the channels panel's picked lines are the same)
  // (the panel dropped below the band lies over the names: closed first)
  await page.evaluate(() => document.querySelector('[data-drop-close]')?.click());
  await until(() => page.evaluate(() => !document.querySelector('[data-drop-close]')));
  const at = await page.evaluate((v) => {
    const a = window.__wsk.areas(v);
    const r = document.querySelector('.canvas-box').getBoundingClientRect();
    return [r.left + 24, r.top + a.lanes_top + 8];
  }, v);
  await page.keyboard.down('Control');
  await page.mouse.click(at[0], at[1]);
  await page.keyboard.up('Control');
  check(await until(() => page.evaluate(() => (window.__wsk.state()?.picked ?? []).length === 1)), 'channels: a name Ctrl+clicked is picked');
  await page.close();
});

// 2. a recording file: read, analysed in the engine's worker, a list exported as CSV
await section('2', async () => {
  const page = await open('?file=files/examples/mixed-1.wireskein&gpu=webgl2&lang=ja&layout=two', 'mixed-1');
  await pause(500);
  check(await until(async () => (await colours(page)) > 4), 'mixed-1: the waveform is drawn');
  const claims = await until(() => page.evaluate(() => document.querySelectorAll('.lrow').length));
  check(claims > 0, `mixed-1: the analysis' rows are listed (${claims} in view)`);
  const views = await until(() => page.evaluate(() => document.querySelectorAll('.canvas-box').length === 2 && 2));
  check(views === 2, 'mixed-1: two waveform views (layout=two)');
  const client = await page.createCDPSession();
  const dl = tempDir('wsk-smoke-');
  await client.send('Browser.setDownloadBehavior', { behavior: 'allow', downloadPath: dl });
  await page.evaluate(() => [...document.querySelectorAll('.list .bar button')].find((b) => b.textContent === 'CSV')?.click());
  const files = await until(() => fs.readdirSync(dl).filter((f) => !f.endsWith('.crdownload')).length && fs.readdirSync(dl));
  check(files && files.some((f) => f.endsWith('.csv')), `mixed-1: CSV downloaded (${files ? files.join(', ') : ''})`);
  fs.rmSync(dl, { recursive: true, force: true });
  console.log(`[mixed-1] status: ${await status(page)}`);
  if (shots) await page.screenshot({ path: path.join(shots, 'smoke-mixed-1.png') });
  await page.close();
});

// 2a. a recording of voltages alone: a digital line under each analog one that is a digital signal (not under the
// sound), read without being asked; let go of, it stays away until its threshold is found again
await section('2a', async () => {
  const page = await open('?file=files/analog/i2c_voltages.wireskein&gpu=webgl2&lang=en', 'voltages');
  const made = () => page.evaluate(() => (window.__wsk.state()?.layout?.derived ?? []).filter((d) => d.auto).map((d) => d.name).join());
  check(await until(async () => (await made()) === 'SCL_d,SDA_d'), `voltages: a digital line of each bus line (${await made()})`);
  check(await until(() => page.evaluate(() => [...document.querySelectorAll('[data-listpick] [data-pick-bus]')].some((e) => /I2C/i.test(e.textContent)))), 'voltages: the I2C bus is read');
  await page.evaluate(() => window.__wsk.cmd({ SetDerived: { name: null, from: 'SDA', threshold: '' } }));
  check(await until(async () => (await made()) === 'SCL_d'), `voltages: a line let go (${await made()})`);
  await page.evaluate(() => window.__wsk.cmd({ SetDerived: { name: null, from: 'SDA', threshold: 'auto' } }));
  check(await until(async () => (await made()).split(',').sort().join() === 'SCL_d,SDA_d'), `voltages: its threshold found again (${await made()})`);
  await page.close();
});

// 2b. the analysis steered and carried out, on a UART of text lines: its terminal (a line clicked), "not this" read
// again without it and its chip let go, a list row's menu, the analysis exported (JSON) and kept in the file as
// annotations (both downloads)
await section('2b', async () => {
  const page = await open('?file=files/uart_truth/uart_C_baud_offset.wireskein&gpu=webgl2&lang=en', 'steer');
  const nClaims = () => page.evaluate(() => window.__wsk.state()?.claims?.claims?.length ?? -1);
  check((await until(async () => (await nClaims()) > 0)) > 0, 'steer: the UART is read');
  // the line of results says how it went on opening: its headline, the bus a chip; all of it dropped below the
  // band when asked for: its document, the bus a row; clicked, its first item chosen
  const chips = await until(() => page.evaluate(() => document.querySelectorAll('[data-listpick] [data-pick-bus]').length));
  check(chips > 0 && (await page.evaluate(() => !!document.querySelector('[data-result-line] [data-headline]')?.textContent.trim())), `line: its headline; the bus a chip of the results list below (${chips})`);
  check(await page.evaluate(() => !document.querySelector('.summary') && window.__wsk.state().screen.bottom === 'results'), 'line: the results\' list below in front, nothing dropped by itself');
  await page.evaluate(() => window.__wsk.showPanel('summary'));
  check(await until(() => page.evaluate(() => !!document.querySelector('.rdrop[data-drop="summary"]') && window.__wsk.state().screen.tab === 'analysis')), 'summary: dropped below the Analysis tab\'s band');
  const busRows = await until(() => page.evaluate(() => document.querySelectorAll('.summary [data-bus-row]').length));
  check(busRows > 0, `summary: the bus a row (${busRows})`);
  check(await page.evaluate(() => window.__wsk.state()?.summary?.doc?.format === 'wireskein-summary/1'), 'summary: its document');
  check(
    await page.evaluate(() => !!document.querySelector('.summary .headline')?.textContent && document.querySelectorAll('.summary .summary-row[data-section="recording"]').length > 0),
    'summary: its headline and the recording',
  );
  await page.evaluate(() => document.querySelector('.summary [data-bus-row]')?.click());
  check(await until(() => page.evaluate(() => window.__wsk.state()?.item?.row === 0)), 'summary: a bus row chooses its first item');
  const client = await page.createCDPSession();
  const dl = tempDir('wsk-smoke-');
  await client.send('Browser.setDownloadBehavior', { behavior: 'allow', downloadPath: dl });
  const clickText = (sel, text) =>
    page.evaluate((sel, text) => {
      const b = [...document.querySelectorAll(sel)].find((x) => x.textContent.trim() === text);
      b?.click();
      return !!b;
    }, sel, text);
  const press = (sel) =>
    page.evaluate((sel) => {
      const b = document.querySelector(sel);
      b?.click();
      return !!b;
    }, sel);
  // its terminal, from the bus's details
  const chooseBus = async () => {
    await page.evaluate(() => window.__wsk.showPanel('summary'));
    await until(() => press('[data-bus-row="0"]'));
    await until(() => page.evaluate(() => window.__wsk.state()?.detail?.subject?.Bus === 0 || !!window.__wsk.state()?.detail?.subject?.Item));
    await page.evaluate(() => window.__wsk.cmd({ Choose: { Bus: 0 } }));
    return until(() => page.evaluate(() => !!document.querySelector('[data-bus-act="not"]')));
  };
  check(await chooseBus(), 'steer: the bus chosen, what can be done with it in its details');
  check(await until(() => press('[data-bus-act="term"]')), 'steer: the claim\'s Terminal button');
  const lines = await until(() => page.evaluate(() => [...document.querySelectorAll('.trow .ttext')].map((x) => x.textContent)).then((l) => l.length && l));
  check(lines && lines.includes('U Hello'), `steer: the terminal shows the text lines (${lines})`);
  await page.evaluate(() => document.querySelector('.trow')?.click());
  check(await until(() => page.evaluate(() => !!document.querySelector('.trow.sel'))), 'steer: a terminal line clicked is chosen');
  // a list row's menu offers what is said of the claim
  await page.evaluate(() => window.__wsk.showPanel('list'));
  // (the panel dropped below the band may lie over the list's rows: closed first)
  await page.evaluate(() => document.querySelector('[data-drop-close]')?.click());
  await until(() => page.evaluate(() => !document.querySelector('.rdrop')), 3000);
  // (and the list in front: the lists below lie one over the other, and the terminal opened a moment ago is over
  // the results' rows until the list asked for has come forward)
  await until(() => page.evaluate(() => !!document.querySelector('[data-upanel^="list-"].front .lrow')));
  const row = await until(() => page.$('[data-upanel^="list-"].front .lrow'));
  if (row) await row.click({ button: 'right' });
  check(await until(() => page.evaluate(() => [...document.querySelectorAll('.menu button')].some((b) => b.textContent === 'Not this'))), "steer: a list row's menu has Not this");
  await page.keyboard.press('Escape');
  await chooseBus();
  // not this: read again without it, its chip shown; the chip let go: read as before
  const n0 = await nClaims();
  check(await press('[data-bus-act="not"]'), 'steer: Not this clicked');
  check(await until(() => page.evaluate(() => window.__wsk.state()?.hints?.length === 1)), 'steer: the hint kept');
  check(await until(async () => (await nClaims()) === n0 - 1), 'steer: read again without the reading');
  check(await until(() => page.evaluate(() => (document.querySelector('.chip')?.textContent ?? '').startsWith('≠'))), 'steer: its chip shown');
  await page.evaluate(() => document.querySelector('.chip')?.click());
  check(await until(async () => (await nClaims()) === n0 && (await page.evaluate(() => window.__wsk.state()?.hints?.length === 0))), 'steer: the chip let go, read as before');
  // the analysis exported and kept as annotations: two downloads
  await page.evaluate(() => window.__wsk.showPanel('analysis'));
  check(await until(() => clickText('button', 'Export the analysis (JSON)')), 'steer: the export button');
  const json = await until(() => fs.readdirSync(dl).find((f) => f.endsWith('.analysis.json')));
  check(!!json, `steer: the analysis downloaded (${fs.readdirSync(dl).join(', ')})`);
  if (json) {
    const doc = JSON.parse(fs.readFileSync(path.join(dl, json), 'utf8'));
    check(doc.format === 'wireskein-analysis/1' && doc.parts[0].claims[0].protocol === 'uart' && /^[0-9a-f]{64}$/.test(doc.capture.sha256), 'steer: the document is analyze\'s');
  }
  await clickText('button', 'Keep as annotations in the file');
  const kept = await until(() => fs.readdirSync(dl).find((f) => f.endsWith('.wireskein') && !f.endsWith('.crdownload')));
  check(!!kept && fs.readFileSync(path.join(dl, kept)).includes('decode/annotations.json'), `steer: the recording with its annotations downloaded (${kept})`);
  fs.rmSync(dl, { recursive: true, force: true });
  if (shots) await page.screenshot({ path: path.join(shots, 'smoke-steer.png') });
  await page.close();
});

// 2c. the start screen with nothing open (docs/app.md §3-§5): "Try the demo", the capture settings' four steps
// with the demo's four buses, the pass conditions ticked, captured (the demo made in the page), the summary judged
await section('2c', async () => {
  const page = await open('?gpu=webgl2&lang=en', 'start', null, false);
  check(await until(() => page.evaluate(() => !!document.querySelector('[data-start] [data-start-device]'))), 'start: the start screen, the devices listed on it');
  // nothing chosen: every "Capture" is greyed and says why in the same words; the steps after the device are there,
  // quiet, each saying why
  const off = await page.evaluate(() => {
    const q = (s) => document.querySelector(s);
    return {
      big: q('[data-start-new]')?.disabled,
      top: q('.top [data-capture]')?.disabled,
      band: q('[data-band="capture"] [data-band-capture]')?.disabled,
      why: [q('[data-start-said]')?.textContent.trim(), q('[data-start-new]')?.title, q('.top [data-capture]')?.title, q('[data-band="capture"] [data-band-capture]')?.dataset.why, window.__wsk.state()?.capture_blocked?.text],
      step: window.__wsk.state()?.capture_blocked?.step,
      steps: [...document.querySelectorAll('[data-start] [data-step]')].map((e) => [e.dataset.step, 'stepOn' in e.dataset, e.querySelector('[data-step-why]')?.textContent.trim() ?? '']),
    };
  });
  check(off.big === true && off.top === true && off.band === true, `start: with no device chosen every Capture is greyed (${JSON.stringify([off.big, off.top, off.band])})`);
  check(off.why.every((w) => w === 'Choose a device') && off.step === 'device', `start: each says why in the same words (${JSON.stringify(off.why)})`);
  check(JSON.stringify(off.steps.map((x) => x[0])) === '["device","channels","how","trigger"]' && off.steps[0][1] && off.steps.slice(1).every((x) => !x[1] && x[2]), `start: the steps in the order of the work, those after the device quiet and saying why (${JSON.stringify(off.steps)})`);
  // F5 with nothing to capture from: no panel in its place, nothing started, the core says it could not (the
  // screen shows the step to put right)
  await page.keyboard.press('F5');
  check(await until(() => page.evaluate(() => window.__wsk.state()?.capture_nudge === 1)), 'start: F5 with nothing ready is refused by the core');
  check(await page.evaluate(() => !document.querySelector('.rdrop[data-drop="capture"]') && !document.querySelector('[data-setup]') && !window.__wsk.state()?.doc && !window.__wsk.state()?.setup?.capturing), 'start: no panel dropped over the start screen, nothing started');
  // nothing invisible or half hidden takes the presses: the first device of the list pressed with a real pointer at
  // its centre (what is under the pointer there is the item itself), and it is chosen
  const dev = await page.evaluate(() => {
    const e = document.querySelector('[data-start] [data-start-device]');
    e.scrollIntoView({ block: 'center' });
    const r = e.getBoundingClientRect();
    const [x, y] = [r.left + r.width / 2, r.top + r.height / 2];
    const at = document.elementFromPoint(x, y);
    return { x, y, hit: !!at && (at === e || e.contains(at)), over: at ? `${at.tagName}.${at.className}` : '', source: e.dataset.startDevice };
  });
  check(dev.hit, `start: the first device of the list is what is under the pointer at its centre (${dev.over})`);
  await page.mouse.click(dev.x, dev.y);
  check(await until(() => page.evaluate((src) => {
    const st = window.__wsk.state();
    return st?.setup?.source === src && !!st?.setup?.device && st?.quick_ready && document.querySelector(`[data-start-device="${src}"]`)?.getAttribute('aria-pressed') === 'true';
  }, dev.source)), `start: pressed, the device is chosen and shown chosen (${dev.source})`);
  check(await page.evaluate(() => !document.querySelector('.rdrop[data-drop="capture"]')), 'start: choosing a device drops no panel');
  const on = await page.evaluate(() => {
    const q = (s) => document.querySelector(s);
    return {
      big: q('[data-start-new]')?.disabled,
      top: q('.top [data-capture]')?.disabled,
      band: q('[data-band="capture"] [data-band-capture]')?.disabled,
      blocked: window.__wsk.state()?.capture_blocked,
      steps: [...document.querySelectorAll('[data-start] [data-step]')].map((e) => 'stepOn' in e.dataset),
      grid: document.querySelectorAll('[data-start] [data-step="channels"] [data-channel-grid] [data-line]').length,
      hows: document.querySelectorAll('[data-start] [data-step="how"] [data-step-choice]').length,
      rows: document.querySelectorAll('[data-start] [data-step="trigger"] [data-trigger-line]').length,
      lines: window.__wsk.state()?.setup?.lines.filter((l) => l.on).length,
    };
  });
  check(on.big === false && on.top === false && on.band === false && on.blocked === null, `start: with the device open every Capture can be pressed (${JSON.stringify(on)})`);
  check(on.steps.every(Boolean) && on.grid >= 8 && on.hows >= 2 && on.rows === on.lines && on.rows > 0, `start: the lines' grid, the ways with their numbers and a trigger row for every line taken, in place (${JSON.stringify(on)})`);
  // the trigger of a line set on the start screen (↓ on the fourth line taken), and off by the same press
  const mark = '[data-start] [data-step="trigger"] [data-trigger-line]:nth-child(4) [data-trigger-mark="↓"]';
  await page.evaluate((m) => {
    document.querySelector('[data-folded="start-trigger"]').open = true;
    document.querySelector(m).click();
  }, mark);
  check(await until(() => page.evaluate(() => window.__wsk.state()?.setup?.trigger?.kind === 'fall')), 'start: a line\'s condition pressed is the trigger');
  await page.evaluate((m) => document.querySelector(m).click(), mark);
  check(await until(() => page.evaluate(() => window.__wsk.state()?.setup?.trigger === null)), 'start: pressed again, off');
  const said = await page.evaluate(() => [document.querySelector('[data-start-said]')?.textContent ?? '', document.querySelector('[data-band="capture"] [data-band-row]')?.textContent ?? '']);
  check(/demo/i.test(said[0]) && /demo/i.test(said[1]), `start: what it captures with said under Capture and on the band (${said[0]})`);
  // the capture's settings in full, dropped below the band from "More"
  // (pressed until it is there: a press that lands while the screen is still taking the device's state in is lost,
  // and a press on one already dropped would take it away)
  const droppedCapture = () => page.evaluate(() => !!document.querySelector('.rdrop[data-drop="capture"] [data-setup] [data-setup-how]'));
  for (let i = 0; i < 4 && !(await droppedCapture()); i++) {
    await bandPress(page, '[data-open="capture"]');
    await until(droppedCapture, 4000);
  }
  check(await droppedCapture(), 'start: the settings in full dropped below the band');
  // nothing is asked for first: no bus given, the channels by the device's own names, the optional part folded
  check(await page.evaluate(() => !document.querySelector('[data-setup] [data-plan-bus]') && document.querySelector('[data-folded="optional"]')?.open === false && window.__wsk.state().setup.lines.every((l) => l.name === l.id)), 'start: no bus and no name given at first');
  const rate = await page.evaluate(() => window.__wsk.state()?.setup?.rate_hz);
  check(rate > 0 && !!(await page.evaluate(() => document.querySelector('.setup [data-setup-how].on'))), `start: how it is taken said, its rate by itself (${rate})`);
  // a bus given (a UART): its line's direction a choice; let go again
  await page.evaluate(() => {
    const e = document.querySelector('select[data-plan-add]');
    e.value = 'uart';
    e.dispatchEvent(new Event('change', { bubbles: true }));
  });
  const dirs = await until(() => page.evaluate(() => document.querySelector('[data-setup] select[data-plan-name]') && [...document.querySelectorAll('[data-setup] select[data-plan-name]')].map((e) => e.value)));
  check(JSON.stringify(dirs) === '["TX"]' || JSON.stringify(dirs) === '["RX"]', `start: a UART given, its line's direction a choice (${JSON.stringify(dirs)})`);
  await page.evaluate(() => document.querySelector('[data-forget]').click());
  check(await until(() => page.evaluate(() => !document.querySelector('[data-setup] [data-plan-bus]') && !document.querySelector('[data-forget]'))), 'start: what was given let go');
  const trig = await page.evaluate(() => document.querySelector('[data-setup] select[data-setup-trigger]')?.value);
  check(trig === '', `start: the trigger's row, none at first (${trig})`);
  for (const key of ['all_found', 'no_errors', 'no_loss']) {
    await page.evaluate((k) => document.querySelector(`[data-condition="${k}"]`).click(), key);
  }
  check(await until(() => page.evaluate(() => Object.values(window.__wsk.state()?.setup?.conditions ?? {}).filter(Boolean).length === 3)), 'start: the pass conditions ticked');
  // the press of Capture is answered before its work begins (the page looked hung: the capture ran inside the
  // command): every change of the page is looked at from here on, and the capturing state (the line of results
  // live, "Stop" on the button at the top, the note in the waveform's middle) is there before the recording is;
  // after it, the line says the recording is being read, with its moving mark, until the buses are there
  await page.evaluate(() => {
    const seen = (window.__capSeen = { order: [] });
    const look = () => {
      const mark = (k, on) => {
        if (on && !(k in seen)) {
          seen[k] = performance.now();
          seen.order.push(k);
        }
      };
      const st = window.__wsk.state();
      mark('live', !!document.querySelector('[data-result-line="live"] [data-live-state]')?.textContent.trim());
      mark('spin', !!document.querySelector('[data-result-line="live"] .spin'));
      mark('stop', !!document.querySelector('.top [data-capture].stop'));
      mark('note', !!document.querySelector('[data-wave-note]')?.textContent.trim());
      mark('recorded', !st?.setup?.capturing && (st?.doc?.changes ?? 0) > 0);
      mark('working', !!document.querySelector('[data-result-line] [data-headline][data-working] .spin'));
      mark('buses', document.querySelectorAll('[data-listpick] [data-pick-bus]').length > 0);
    };
    new MutationObserver(look).observe(document.body, { subtree: true, childList: true, attributes: true, characterData: true });
    seen.pressed = performance.now();
  });
  await page.evaluate(() => document.querySelector('.top [data-capture]').click());
  check(await until(() => page.evaluate(() => !!window.__wsk.state()?.doc && !window.__wsk.state()?.setup?.capturing && window.__wsk.state().doc.changes > 0)), 'start: captured and opened');
  {
    await until(() => page.evaluate(() => 'buses' in window.__capSeen), 60000);
    const seen = await page.evaluate(() => window.__capSeen);
    const at = (k) => seen.order.indexOf(k);
    const before = (a, b) => at(a) >= 0 && at(b) >= 0 && at(a) < at(b);
    check(before('live', 'recorded') && before('stop', 'recorded') && before('note', 'recorded') && at('spin') >= 0, `capture: a capturing state on the screen before the recording (the line live with its moving mark, Stop at the top, the note in the waveform's middle: ${seen.order.join(' > ')}; live ${Math.round((seen.live ?? NaN) - seen.pressed)} ms after the press, recorded ${Math.round((seen.recorded ?? NaN) - seen.pressed)} ms)`);
    check(before('working', 'buses'), `capture: the line says the recording is being read, with its moving mark, until the buses are there (${seen.order.join(' > ')})`);
    check(await page.evaluate(() => !document.querySelector('[data-wave-note]') && !document.querySelector('[data-result-line="live"]') && !!document.querySelector('.top [data-capture].go')), 'capture: once done, the note gone, the line the results\', Capture a button again');
  }
  const named = await page.evaluate(() => window.__wsk.state()?.doc?.title);
  check(/^demo-buses-\d+\.wireskein$/.test(named ?? ''), `start: named as the desktop names it (${named})`);
  // the band's own fields open the full controls: the grid of lines, the ways with their numbers, the trigger's
  // rows for every line taken; every setting of the capture is beside "Capture", saying what is in it
  {
    const openField = async (f) => {
      await bandPress(page, `[data-field-open="${f}"]`);
      return until(() => page.evaluate((f) => !!document.querySelector(`[data-band="capture"] [data-pop$="/f:${f}"].open .field-pop`), f), 4000);
    };
    check(await openField('lines') && (await page.evaluate(() => document.querySelectorAll('[data-band="capture"] .field-pop [data-channel-grid] [data-line]').length)) >= 8, 'band: Lines used opens the grid of lines');
    await page.keyboard.press('Escape');
    check(await openField('how') && (await page.evaluate(() => [...document.querySelectorAll('[data-band="capture"] .field-pop [data-choice]')].filter((e) => /\d/.test(e.textContent)).length)) >= 2, 'band: Rate and length lists the ways with their numbers');
    await page.keyboard.press('Escape');
    const trig = (await openField('trigger')) && (await page.evaluate(() => ({
      rows: document.querySelectorAll('[data-band="capture"] .field-pop [data-trigger-line]').length,
      marks: [...document.querySelectorAll('[data-band="capture"] .field-pop [data-trigger-line]:first-child [data-trigger-mark]')].map((e) => e.dataset.triggerMark).join(''),
      lines: window.__wsk.state()?.setup?.lines.filter((l) => l.on).length,
    })));
    check(trig && trig.rows === trig.lines && trig.marks === '↑↓HL', `band: Trigger opens a condition for every line taken, ↑ ↓ H L (${JSON.stringify(trig)})`);
    await page.evaluate(() => document.querySelector('[data-band="capture"] .field-pop [data-trigger-line]:nth-child(2) [data-trigger-mark="H"]').click());
    check(await until(() => page.evaluate(() => window.__wsk.state()?.setup?.trigger?.kind === 'high')), 'band: a condition pressed there is the trigger');
    await page.evaluate(() => document.querySelector('[data-band="capture"] .field-pop [data-trigger-line]:nth-child(2) [data-trigger-mark="H"]').click());
    await until(() => page.evaluate(() => window.__wsk.state()?.setup?.trigger === null));
    await page.keyboard.press('Escape');
    const all = await page.evaluate(() => {
      const e = document.querySelector('[data-band="capture"] [data-group="go"] [data-open="capture"]');
      return e ? { title: e.title, text: e.textContent.trim(), repeat: !!document.querySelector('[data-band="capture"] [data-group="go"] [data-cmd="capture.repeat"]') } : null;
    });
    check(all && /threshold/.test(all.title) && /presets/.test(all.title) && !all.repeat, `band: every setting of the capture beside Capture, saying what is in it; "again" not beside it (${JSON.stringify(all)})`);
  }
  // captured again with its recording open: taken in a tab of its own, nothing asked, the first as it was
  {
    const before = await page.evaluate(() => ({ tabs: window.__wsk.tabs().length, title: window.__wsk.state()?.doc?.title }));
    await page.evaluate(() => document.querySelector('.top [data-capture]').click());
    check(await until(() => page.evaluate((b) => {
      const st = window.__wsk.state();
      return window.__wsk.tabs().length === b.tabs + 1 && !!st?.doc && !st?.setup?.capturing && st.doc.changes > 0 && st.doc.title !== b.title;
    }, before), 60000), 'capture: again with a recording open, taken in a new tab');
    check(await page.evaluate(() => !document.querySelector('.modal.unsaved') && !window.__wsk.state()?.confirm), 'capture: starting a capture asks nothing');
    const names = await page.evaluate(() => [...document.querySelectorAll('nav.tabs .tab')].map((e) => e.textContent));
    check(names.some((n) => n.includes(before.title)), `capture: the recording before stays in its tab (${JSON.stringify(names)})`);
    // (back to the first for what follows)
    await page.evaluate(() => window.__wsk.switchTab(window.__wsk.tabs()[0]));
    await until(() => page.evaluate((t) => window.__wsk.state()?.doc?.title === t, before.title));
  }
  // a bus's rows hidden and shown again, one at a time: this recording has UARTs
  {
    const S = (f, ...a) => page.evaluate(f, ...a);
    const claims = () => S(() => (window.__wsk.state().claims?.claims ?? []).map((c, i) => ({ i, protocol: c.protocol, rows: c.rows ?? [] })));
    const cs = (await until(async () => { const c = await claims(); return c.some((x) => x.protocol === 'uart') ? c : null; }, 60000)) ?? [];
    const uart = cs.find((c) => c.protocol === 'uart' && c.rows.length >= 2);
    check(!!uart, `rows: a UART has its text's row and its bytes' (${JSON.stringify(cs.map((c) => [c.protocol, c.rows.length]))})`);
    if (uart) {
      const key = uart.rows[1].key;
      await S((c, row) => window.__wsk.cmd({ HideRow: { claim: c, row, hidden: true } }), uart.i, key);
      check(await until(() => S((c, row) => {
        const st = window.__wsk.state();
        return st.claims.claims[c].rows.find((r) => r.key === row)?.shown === false && (st.layout.hidden_rows ?? []).some((h) => h.protocol === 'uart' && h.rows.includes(row));
      }, uart.i, key)), `rows: a UART's ${key} hidden, kept in the layout by the kind of bus`);
      // the last row shown of a bus is not hidden
      const last = await S(async (c, rows) => {
        const out = [];
        for (const r of rows) out.push((await window.__wsk.cmd({ HideRow: { claim: c, row: r, hidden: true } }))?.ok);
        return { out, left: window.__wsk.state().claims.claims[c].rows.filter((r) => r.shown).length };
      }, uart.i, uart.rows.map((r) => r.key).filter((k) => k !== key));
      check(await until(() => S((c) => window.__wsk.state().claims.claims[c].rows.filter((r) => r.shown).length === 1, uart.i)) && last.out.at(-1) === false, `rows: a bus's last row is not hidden (${JSON.stringify(last)})`);
      // the bus's details: a tick each, as the core has them; ticked, the row is back
      await S((c) => window.__wsk.cmd({ Choose: { Bus: c } }), uart.i);
      check(await until(() => S((row) => {
        const e = document.querySelector(`[data-bus-rows] [data-bus-row="${row}"]`);
        return !!e && e.checked === false && document.querySelectorAll('[data-bus-rows] [data-bus-row]').length >= 2;
      }, key)), 'rows: the bus\'s details have a tick for each row, the hidden ones unticked');
      await S((row) => document.querySelector(`[data-bus-rows] [data-bus-row="${row}"]`).click(), key);
      check(await until(() => S((c, row) => window.__wsk.state().claims.claims[c].rows.find((r) => r.key === row)?.shown === true, uart.i, key)), 'rows: ticked again, the row is shown');
      await S((c) => window.__wsk.cmd({ ShowRows: { claim: c } }), uart.i);
      check(await until(() => S(() => !(window.__wsk.state().layout.hidden_rows ?? []).length)), 'rows: all shown again, nothing kept');
      await S(() => window.__wsk.cmd({ Choose: 'Recording' }));
    }
  }
  const verdict = await until(() => page.evaluate(() => {
    const v = window.__wsk.state()?.summary?.doc?.verdict;
    return v && !window.__wsk.state()?.busy ? v : null;
  }), 60000);
  check(verdict && verdict.ng === 0 && verdict.ok === 3, `start: judged by the conditions (${JSON.stringify(verdict)})`);
  if (shots) await page.screenshot({ path: path.join(shots, 'smoke-start.png') });
  await page.close();
});

// 2c'. "Try the demo" is one press: pressed with a real pointer, the demo device is chosen and captured, no panel
// dropped in its place
await section('2c', async () => {
  const page = await open('?gpu=webgl2&lang=en', 'start-demo', null, false);
  await until(() => page.evaluate(() => !!document.querySelector('[data-start] [data-start-demo]')));
  const b = await page.evaluate(() => {
    const e = document.querySelector('[data-start] [data-start-demo]');
    e.scrollIntoView({ block: 'center' });
    const r = e.getBoundingClientRect();
    const [x, y] = [r.left + r.width / 2, r.top + r.height / 2];
    const at = document.elementFromPoint(x, y);
    return { x, y, hit: !!at && (at === e || e.contains(at)) };
  });
  check(b.hit, 'start: Try the demo is what is under the pointer at its centre');
  await page.mouse.click(b.x, b.y);
  check(await until(() => page.evaluate(() => {
    const st = window.__wsk.state();
    return !!st?.doc && !st?.setup?.capturing && st.doc.changes > 0 && /^demo-buses-\d+\.wireskein$/.test(st.doc.title ?? '');
  }), 60000), 'start: Try the demo, one press to a recording');
  check(await page.evaluate(() => !document.querySelector('.rdrop[data-drop="capture"]') && !document.querySelector('.modal.unsaved')), 'start: no panel and no question on the way');
  await page.close();
});

// 2c''. the demo device's voltages, a device with no logic line: its analog channels are the grid's, all taken; one let
// go and taken again; captured, its buses read from the digital lines made of the voltages, those shown as a part of them
await section('2c', async () => {
  const page = await open('?gpu=webgl2&lang=en', 'demo-analog', null, false);
  const cap = (c) => page.evaluate((x) => window.__wsk.cmd({ Capture: x }), c);
  await cap({ OpenDevice: 'demo:analog' });
  check(await until(() => page.evaluate(() => window.__wsk.state()?.setup?.device && window.__wsk.state().setup.analog.length === 4 && window.__wsk.state().setup.can_start), 30000), 'demo voltages: opened, four analog channels');
  const quick = () => page.evaluate(() => window.__wsk.state().quick.find((q) => q.kind === 'channels').value);
  check((await quick()) === '4/4', `demo voltages: all taken (${await quick()})`);
  await cap({ SetAnalog: { id: 'A3', on: false } });
  check(await until(async () => (await quick()) === '3/4', 5000), 'demo voltages: one let go');
  await cap({ SetAnalog: { id: 'A3', on: true } });
  await cap('Start');
  const names = () => page.evaluate(() => (window.__wsk.state()?.results?.buses ?? []).map((b) => `${b.name} ${b.lines}`).join(', '));
  check(await until(async () => /UART.*A0/.test(await names()) && /I2C.*A1.*A2|I2C.*A2.*A1/.test(await names()), 60000), `demo voltages: read from the voltages (${await names()})`);
  if (shots) await page.screenshot({ path: path.join(shots, 'smoke-demo-analog.png') });
  await page.close();
});

// 2d. the panels moved freely ("Fixed arrangement" off): an arrangement kept by the app before this screen opens as it
// was, the ribbon over it (a panel a group asks for is the dock's), one that cannot be read gives the dock as the
// screen is, and back to the fixed one; a panel dropped below the band, its item pressed again: gone
await section('2d', async () => {
  const page = await open('?file=files/examples/mixed-1.wireskein&gpu=webgl2&lang=en', 'arrange');
  const S = (f, ...a) => page.evaluate(f, ...a);
  await S(() => {
    const panel = (id, params = {}) => [id, { id, contentComponent: id.split('-')[0], title: id, params }];
    const leaf = (id, views, size) => ({ type: 'leaf', data: { views, activeView: views[views.length - 1], id }, size });
    const old = {
      grid: { root: { type: 'branch', data: [leaf('1', ['wave-1'], 900), leaf('2', ['list-2', 'claims-3', 'keys-4', 'summary-5'], 400)], size: 700 }, width: 1300, height: 700, orientation: 'HORIZONTAL' },
      panels: Object.fromEntries([panel('wave-1', { view: 1 }), panel('list-2', { list: 1 }), panel('claims-3'), panel('keys-4'), panel('summary-5')]),
      activeGroup: '1',
    };
    const gone = JSON.parse(JSON.stringify(old).replaceAll('keys-4', 'gone-4').replaceAll('"keys"', '"gone"'));
    localStorage.setItem('wireskein-web-layouts', JSON.stringify({ old: JSON.stringify(old), gone: JSON.stringify(gone), broken: '{"grid":{}}' }));
  });
  await page.reload({ waitUntil: 'load' });
  await page.waitForFunction('window.__ready === true', { timeout: timeoutS * 1000, polling: 200 });
  const pick = async (sel) => {
    await openMenu(page, 'menu.view');
    // (the arrangements: the last menu within View)
    if (!(await S((q) => !!document.querySelector(q), sel))) await S(() => [...document.querySelectorAll('.menu-pop .mitem.deep[aria-expanded]')].pop().click());
    return until(() => S((q) => (document.querySelector(q)?.click(), !!document.querySelector(q) || !document.querySelector('.pop')), sel));
  };
  const tabs = () => S(() => [...document.querySelectorAll('.dock .dv-default-tab')].map((e) => e.textContent));
  await pick('[data-arrange="old"]');
  const t0 = await until(async () => (await tabs()).length === 5 && (await tabs()));
  check(!!t0, `arrange: one kept before opens in the dock (${t0 || (await tabs())})`);
  check(await until(async () => (await colours(page)) > 4), 'arrange: its waveform drawn');
  if (shots) await page.screenshot({ path: path.join(shots, 'smoke-dock.png') });
  check(await S(() => !!document.querySelector('.under-cover > .ribbon') && !document.querySelector('.rline-bar')), 'arrange: the ribbon over the dock');
  await ribbonTab(page, 'tools');
  await bandPress(page, '[data-open="search"]');
  check(await until(async () => (await tabs()).length === 6 && (await S(() => !!document.querySelector('.dock [data-search], .dock input')))), `arrange: a panel the band asks for is the dock's (${await tabs()})`);
  await S(() => window.__wsk.showPanel('channels'));
  check(await until(() => S(() => !!document.querySelector('.dock [data-chan-table] tr[data-chan-row]') && !!document.querySelector('.dock .channels .crow'))), 'arrange: the channels\' table a panel of the dock');
  for (const k of ['gone', 'broken']) {
    await pick(`[data-arrange="${k}"]`);
    check(await until(async () => (await tabs()).length >= 4 && (await S(() => !!document.querySelector('.dock .canvas-box')))), `arrange: "${k}" leaves a dock that works (${await tabs()})`);
  }
  await pick('.pop [data-fixed]');
  check(await until(() => S(() => !document.querySelector('.dock') && !!document.querySelector('.arranged .canvas-box'))), 'arrange: fixed again');
  check(await until(async () => (await colours(page)) > 4), 'arrange: the waveform drawn again');
  await ribbonTab(page, 'tools');
  await bandPress(page, '[data-open="search"]');
  check(await until(() => S(() => !!document.querySelector('.rdrop[data-drop="search"] [data-panel="search"]'))), 'arrange: Find dropped below the band');
  await bandPress(page, '[data-open="search"]');
  check(await until(() => S(() => !document.querySelector('.rdrop'))), 'arrange: pressed again, gone');
  await page.close();
});

// 2e. the screen of docs/design.md §6: the ribbon's tabs and its band (folded: a tab unfolds it), the
// line of results, the lists below (the channels' table with its rows ticked and changed together, the buses' table,
// folded), a lane's eye, a window too narrow for the band (groups folded to buttons, the rest under »), and a
// phone's width (every group a button that opens a sheet from below); nothing wider than the window
await section('2e', async () => {
  const page = await open('?file=files/examples/mixed-1.wireskein&gpu=webgl2&lang=en', 'screen');
  const S = (f, ...a) => page.evaluate(f, ...a);
  const screen = () => S(() => window.__wsk.state().screen);
  const press = (sel) => S((q) => (document.querySelector(q)?.click(), !!document.querySelector(q)), sel);
  const fitsWindow = () => S(() => document.documentElement.scrollWidth <= window.innerWidth && [...document.querySelectorAll('.top, .ribbon, .rline-bar, .under-head, .status')].every((e) => e.getBoundingClientRect().right <= window.innerWidth + 1));
  check(await until(async () => (await colours(page)) > 4), 'screen: the waveform is drawn');
  const tabs = await S(() => [...document.querySelectorAll('.ribbon [data-rtab]')].map((e) => e.dataset.rtab));
  check(tabs.join() === 'capture,analysis,tools,view', `screen: the ribbon's four tabs, none of them a channel's (${tabs})`);
  check(await S(() => !document.querySelector('.rail') && !document.querySelector('aside.side') && !!document.querySelector('.top [data-menu="all"]') && !!document.querySelector('.top nav.tabs') && !!document.querySelector('.top [data-capture]')), 'screen: no bar at the left; Menu, the recordings and Capture on the line at the top');
  const summary = await S(() => document.querySelector('.top [data-capture-summary]')?.getAttribute('aria-label') ?? '');
  check(/^Capture: /.test(summary), `screen: what the next capture takes, on the line at the top (${summary})`);
  await press('[data-rtab="view"]');
  check(await until(async () => (await screen()).tab === 'view' && (await S(() => !!document.querySelector('[data-band="view"] [data-group], [data-band="view"] [data-group-fold]')))), 'ribbon: a tab pressed shows its band');
  // a field of the band sends the core's command: the radix (its group may be folded to a button at this width:
  // then the one that opens with the field in it)
  if (!(await S(() => !!document.querySelector('[data-band="view"] [data-field="radix"]')))) {
    const folds = await S(() => [...document.querySelectorAll('[data-band="view"] [data-band-row] [data-group-fold]')].map((e) => e.dataset.groupFold));
    for (const f of folds) {
      await S((f) => document.querySelector(`[data-band-row] [data-group-fold="${f}"]`).click(), f);
      if (await until(() => S(() => !!document.querySelector('.group-pop [data-field="radix"]')), 1500)) break;
      await page.keyboard.press('Escape');
    }
  }
  await S(() => [...document.querySelectorAll('[data-field="radix"] [data-choice]')].find((b) => !b.classList.contains('on'))?.click());
  await S(() => document.querySelector('[data-field-open="radix"]')?.click());
  await until(() => S(() => !!document.querySelector('.field-pop [data-choice]') || window.__wsk.state().layout.radix !== 'Hex'), 3000);
  await S(() => [...document.querySelectorAll('.field-pop [data-choice]')].find((b) => b.getAttribute('aria-pressed') !== 'true')?.click());
  check(await until(() => S(() => window.__wsk.state().layout.radix !== 'Hex')), 'ribbon: a field\'s choice is the core\'s command (the radix)');
  await S(() => window.__wsk.cmd({ SetRadix: 'Hex' }));
  // folded: only the tabs; a tab pressed unfolds the band at it (the waveform moves down: the band is not laid over
  // it), the tab shown pressed again folds it, another tab is switched to with the band open
  const tabsTop = () => S(() => ({ tabs: document.querySelector('.rtabs').getBoundingClientRect().top, top: document.querySelector('.top').getBoundingClientRect().bottom }));
  const openTop = await tabsTop();
  await press('[data-ribbon-fold]');
  check(await until(async () => (await screen()).folded && (await S(() => !document.querySelector('.band')))), 'ribbon: folded to its tabs');
  {
    // the tabs' row stands where it stood: nothing over it moves with the band
    const foldTop = await tabsTop();
    check(Math.abs(foldTop.tabs - openTop.tabs) < 0.5 && Math.abs(foldTop.top - openTop.top) < 0.5, `ribbon: the tabs' row at the same place folded and open (${JSON.stringify(openTop)} / ${JSON.stringify(foldTop)})`);
  }
  {
    const top = () => S(() => document.querySelector('.canvas-box').getBoundingClientRect().top);
    const foldedTop = await top();
    await press('[data-rtab="tools"]');
    check(await until(async () => { const c = await screen(); return !c.folded && c.tab === 'tools' && (await S(() => !!document.querySelector('[data-band="tools"]'))); }), 'ribbon: folded, a tab pressed unfolds the band at it');
    const band = await S(() => { const b = document.querySelector('.band').getBoundingClientRect(); return { bottom: b.bottom, wave: document.querySelector('.canvas-box').getBoundingClientRect().top }; });
    check(band.wave >= band.bottom - 1 && band.wave > foldedTop, `ribbon: the band unfolded pushes the waveform down, not over it (${JSON.stringify(band)}, folded ${foldedTop})`);
    await press('[data-rtab="view"]');
    check(await until(async () => { const c = await screen(); return !c.folded && c.tab === 'view' && (await S(() => !!document.querySelector('[data-band="view"]'))); }), 'ribbon: open, another tab is switched to');
    await press('[data-rtab="view"]');
    check(await until(async () => (await screen()).folded && (await S(() => !document.querySelector('.band')))), 'ribbon: the tab shown pressed again folds the band');
    await press('[data-rtab="view"]');
    check(await until(async () => !(await screen()).folded && (await S(() => !!document.querySelector('[data-band="view"]')))), 'ribbon: and unfolds it again');
    await press('[data-ribbon-fold]');
    check(await until(async () => (await screen()).folded && (await S(() => !document.querySelector('.band')))), 'ribbon: folded by its button');
  }
  await press('[data-ribbon-fold]');
  check(await until(async () => !(await screen()).folded && (await S(() => !!document.querySelector('.band')))), 'ribbon: open again');
  // left open, it is open the next time the page is opened, and in a tab made from now on
  {
    const next = await browser.newPage();
    await next.goto(`${base}?gpu=webgl2&lang=en`, { waitUntil: 'load' });
    check(await next.waitForFunction('window.__wsk?.state()?.screen?.folded === false', { timeout: 30000, polling: 200 }).then(() => true, () => false), 'ribbon: left open, open the next time too');
    await next.close();
    check(await S(() => JSON.parse(localStorage.getItem('wireskein.screen') ?? '{}').band === true), 'ribbon: kept in this browser');
  }
  // a zoom by a button keeps the view's left edge (docs/design.md §6): the tick at the left is the same after "+"
  // on the line over the waveform, and after "Zoom in" on the "View" tab, whatever the pointer was over last
  {
    const view = () => S(() => { const v = window.__wsk.state().views.find((v) => v.focus) ?? window.__wsk.state().views[0]; return { t0: v.t0, span: v.t1 - v.t0 }; });
    await S(() => window.__wsk.cmd('Fit'));
    const whole = (await view()).span;
    await S(() => window.__wsk.cmd({ ZoomAt: { x: 300, factor: 4 } }));
    // (the state waited for: the buttons are measured from the view the zoom came to)
    await until(async () => { const v = await view(); return v.span < whole * 0.3 && v.t0 > 0; }, 4000);
    const box = await S(() => { const r = document.querySelector('.canvas-box').getBoundingClientRect(); return { x: r.left + r.width * 0.7, y: r.top + r.height / 2 }; });
    await page.mouse.move(box.x, box.y);
    await page.mouse.move(box.x + 3, box.y);
    const v0 = await view();
    await S(() => document.querySelector('.wave .bar [data-zoom="in"]').click());
    check(await until(async () => { const v = await view(); return Math.abs(v.span - v0.span / 2) < v0.span * 0.01 && Math.abs(v.t0 - v0.t0) < v0.span * 0.002; }, 4000), `zoom: "+" on the line over the waveform keeps the left edge (${JSON.stringify(v0)} -> ${JSON.stringify(await view())})`);
    await S(() => document.querySelector('.wave .bar [data-zoom="out"]').click());
    check(await until(async () => { const v = await view(); return Math.abs(v.span - v0.span) < v0.span * 0.01 && Math.abs(v.t0 - v0.t0) < v0.span * 0.002; }, 4000), `zoom: "−" too (${JSON.stringify(await view())})`);
    await ribbonTab(page, 'view');
    check(await bandPress(page, '[data-cmd="view.zoom_in"]'), 'zoom: "Zoom in" on the View tab');
    check(await until(async () => { const v = await view(); return Math.abs(v.span - v0.span / 2) < v0.span * 0.01 && Math.abs(v.t0 - v0.t0) < v0.span * 0.002; }, 4000), `zoom: the View tab's button keeps the left edge (${JSON.stringify(await view())})`);
    await page.keyboard.press('Escape');
    await S(() => window.__wsk.cmd('Fit'));
  }
  // the lanes' height (docs/design.md §6): "Auto" leaves the field where it is, with the scale it came to, and the
  // line over the waveform as wide as it was; a value typed or a step leaves "Auto"
  {
    const lh = () => S(() => { const g = document.querySelector('.wave .bar [data-lane-height]'); const b = document.querySelector('.wave .bar'); return g && { mode: g.dataset.laneHeight, value: g.querySelector('[data-lanes="value"]')?.value ?? null, w: g.getBoundingClientRect().width, right: [...b.children].filter((e) => !e.classList.contains('grow')).map((e) => Math.round(e.getBoundingClientRect().left)).join(), scale: window.__wsk.state().layout.lane_scale ?? null }; });
    await S(() => window.__wsk.cmd({ SetLaneScale: { scale: null } }));
    check(await until(async () => (await lh())?.mode === 'auto'), 'lanes: fitted to the view at first ("Auto" pressed)');
    const auto = await lh();
    check(!!auto.value && auto.scale === null && (await S(() => document.querySelector('.wave .bar [data-lanes="auto"]').getAttribute('aria-pressed'))) === 'true', `lanes: fitted, the field is there with the scale it came to (${JSON.stringify(auto)})`);
    await S(() => document.querySelector('.wave .bar [data-lanes="taller"]').click());
    check(await until(async () => { const l = await lh(); return l.mode === 'hand' && l.scale !== null; }), 'lanes: a step leaves "Auto"');
    const hand = await lh();
    check(Math.abs(hand.w - auto.w) < 1 && hand.right === auto.right, `lanes: the line over the waveform is as wide set by hand as fitted (${JSON.stringify(auto)} / ${JSON.stringify(hand)})`);
    await S(() => { const i = document.querySelector('.wave .bar [data-lanes="value"]'); i.value = '1.5'; i.dispatchEvent(new Event('change', { bubbles: true })); });
    check(await until(async () => (await lh()).scale === 1.5), `lanes: a value typed is the scale (${JSON.stringify(await lh())})`);
    await S(() => document.querySelector('.wave .bar [data-lanes="auto"]').click());
    check(await until(async () => { const l = await lh(); return l.mode === 'auto' && l.scale === null && !!l.value; }), 'lanes: "Auto" again, the field still there');
    const again = await lh();
    check(Math.abs(again.w - auto.w) < 1 && again.right === auto.right, `lanes: and nothing beside it moved (${JSON.stringify(again)})`);
    // the "View" tab's is the same control
    await ribbonTab(page, 'view');
    check(await onBand(page, '[data-field="lane_scale"] [data-lanes="auto"][aria-pressed="true"]'), 'lanes: the same control on the View tab, "Auto" pressed');
    await page.keyboard.press('Escape');
  }
  // the line of results: at the right of the ribbon's tabs at this width; the headline, Add a bus and Analyze again;
  // the buses as chips only while the lists below are folded (open, they are the results list's)
  check(await S(() => !!document.querySelector('.rtabs [data-result-line]') && document.querySelectorAll('[data-result-line]').length === 1), 'line: at the right of the tabs, no row of its own');
  check(await until(() => S(() => !document.querySelector('[data-line-bus]') && !!document.querySelector('[data-pick-bus]'))), 'line: the buses not said twice');
  await S(() => window.__wsk.cmd({ Screen: { ListsOpen: false } }));
  await until(() => S(() => !window.__wsk.state().busy && document.querySelectorAll('[data-line-bus]').length > 0));
  const line = await S(() => ({ head: document.querySelector('[data-result-line] [data-headline]')?.textContent.trim() ?? '', buses: document.querySelectorAll('[data-line-bus]').length, add: !!document.querySelector('[data-line-add]'), again: !!document.querySelector('[data-line-again]') }));
  check(!!line.head && line.buses > 0 && line.add && line.again, `line: the headline, the buses, Add a bus, Analyze again (${JSON.stringify(line)})`);
  await press('[data-line-bus]');
  check(await until(() => S(() => { const s = window.__wsk.state().detail?.subject; return !!s && typeof s === 'object' && ('Bus' in s || 'Item' in s); })), 'line: a bus pressed is chosen');
  check(await until(() => S(() => !!document.querySelector('.under > aside.details .detail'))), 'lists: what is chosen at their right');
  // what the results list shows is chosen in steps: the buses as chips, the layers of the one chosen as buttons
  // (there was one drop-down of every bus × layer, which showed its first entry whatever was chosen). What is
  // pressed in is what the state says is shown, after every press
  {
    const pk = () => S(() => {
      const l = window.__wsk.state().lists?.[0];
      const box = document.querySelector('.upanel.front [data-listpick]');
      if (!l?.pick || !box) return null;
      const on = (q, k) => [...box.querySelectorAll(q)].filter((e) => e.getAttribute('aria-pressed') === 'true' && e.classList.contains('on')).map((e) => Number(e.dataset[k]));
      return { claim: l.claim, layer: l.layer, said: l.pick.said, dom: box.dataset.pickSaid, bus: on('[data-pick-bus]', 'pickBus'), lay: on('[data-pick-layer]', 'pickLayer'), sure: l.pick.buses.filter((b) => b.sure).map((b) => b.claim), layers: l.pick.layers.length, chips: box.querySelectorAll('[data-pick-bus]').length, old: !!document.querySelector('.list .bar select[data-list-show]') };
    });
    const agrees = (p) => !!p && p.bus.join() === String(p.claim) && p.lay.join() === String(p.layer) && p.dom === p.said && p.said.length > 3;
    const p0 = await until(async () => { const p = await pk(); return p && agrees(p) ? p : null; }, 5000);
    check(!!p0 && p0.chips > 0 && p0.layers >= 1 && !p0.old, `pick: the buses as chips and the layers as buttons, the ones chosen pressed in and in words (${JSON.stringify(p0 ?? (await pk()))})`);
    const other = p0?.sure.find((c) => c !== p0.claim);
    if (p0 && other !== undefined && (await S((c) => !!document.querySelector(`.upanel.front [data-pick-bus="${c}"]`), other))) {
      await press(`.upanel.front [data-pick-bus="${other}"]`);
      const p1 = await until(async () => { const p = await pk(); return p && p.claim === other ? p : null; }, 5000);
      // (the fault this replaces: the list changed and the drop-down still showed its first entry)
      check(!!p1 && (await until(async () => agrees(await pk()), 3000)), `pick: another bus's chip pressed, the list shows it and its chip is the one pressed in (${JSON.stringify(await pk())})`);
      // the line of results' chip of the first bus chooses it here as well
      await S(() => window.__wsk.cmd({ Screen: { ListsOpen: false } }));
      await until(() => S(() => !!document.querySelector('[data-line-bus]')));
      await press(`[data-line-bus="${p0.claim}"]`);
      check(await until(async () => { const p = await pk(); return !!p && p.claim === p0.claim && agrees(p); }, 5000), `pick: a chip of the line of results chooses the same bus here (${JSON.stringify(await pk())})`);
    }
    const p2 = await pk();
    if (p2 && p2.layers > 1) {
      const to = p2.layer === 1 ? 0 : 1;
      await press(`.upanel.front [data-pick-layer="${to}"]`);
      check(await until(async () => { const p = await pk(); return !!p && p.layer === to && agrees(p); }, 5000), `pick: a layer's button pressed, the list shows it (${JSON.stringify(await pk())})`);
      // Right on the layers moves to the next one (around at the end), in the order of the waveform's rows
      const order = await S(() => window.__wsk.state().lists[0].pick.layers.map((l) => l.layer));
      await S((to) => document.querySelector(`.upanel.front [data-pick-layer="${to}"]`).dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true })), to);
      check(await until(async () => { const p = await pk(); return !!p && p.layer === order[(order.indexOf(to) + 1) % order.length] && agrees(p); }, 5000), `pick: Right moves to the next layer (${JSON.stringify(await pk())})`);
      await S(() => window.__wsk.cmd({ ListShow: { list: window.__wsk.state().lists[0].id, claim: window.__wsk.state().lists[0].claim, layer: 0 } }));
    }
    // the table's tools: the way values are written shows the one in force and changes the rows; the columns' ticks have
    // the headings' names; the table copied says how many rows
    {
      const L1 = () => S(() => { const l = window.__wsk.state().lists[0]; const s = document.querySelector('.upanel.front [data-list-radix]'); return { id: l.id, own: l.radix ?? null, does: l.in_radix, shown: s?.value, off: s?.disabled }; });
      const l0 = await L1();
      check(l0.off === !l0.does && !!l0.shown, `list: how values are written is shown, and can be chosen where it matters (${JSON.stringify(l0)})`);
      if (l0.does) {
        const body = () => S(() => document.querySelector('.upanel.front .lbody')?.textContent ?? '');
        // (the layer chosen above is drawn a moment after the core has it: the rows read once they hold still)
        let b0 = '';
        await until(async () => { const a = await body(); await pause(300); return !!a && a === (await body()) && ((b0 = a), true); }, 8000);
        const to = l0.shown === 'Bin' ? 'Hex' : 'Bin';
        await S((to) => { const s = document.querySelector('.upanel.front [data-list-radix]'); s.value = to; s.dispatchEvent(new Event('change', { bubbles: true })); }, to);
        check(await until(async () => (await L1()).own === to && (await body()) !== b0, 5000), `list: another way chosen, the rows are written so (${JSON.stringify(await L1())})`);
        await S(() => { const s = document.querySelector('.upanel.front [data-list-radix]'); s.value = window.__wsk.state().layout.radix; s.dispatchEvent(new Event('change', { bubbles: true })); });
        check(await until(async () => (await L1()).own === null && (await body()) === b0, 5000), `list: the screen's own way chosen, it follows the screen again (${JSON.stringify(await L1())}; ${JSON.stringify([b0.slice(0, 90), (await body()).slice(0, 90)])})`);
      }
      await press('.upanel.front [data-list-columns]');
      const names = await until(() => S(() => { const c = [...document.querySelectorAll('.upanel.front .cols label')].map((e) => e.textContent.trim()); return c.length ? c : null; }));
      check(!!names && !names.some((n) => /_/.test(n)), `list: the columns' ticks have names in words (${JSON.stringify(names)})`);
      await press('.upanel.front [data-list-columns]');
      const r = await S(() => window.__wsk.cmd({ CopyTable: { list: window.__wsk.state().lists[0].id } }));
      check(r?.copy?.text?.split('\n').length > 2 && r.copy.text.includes('\t'), `list: the table as text to copy (${JSON.stringify(r?.copy?.text?.slice(0, 80))})`);
    }
    // the table below says there is more of it: its scroll bar has a width of its own (not one laid over the rows
    // that shows only while they move)
    // (a headless Chrome is started with --hide-scrollbars: a bar takes no width there whatever the page asks for,
    // so what is looked at is the width the page gives its bar)
    const bar = await S(() => { const b = document.querySelector('.upanel.front .lbody'); return b ? { bar: parseFloat(getComputedStyle(b, '::-webkit-scrollbar').width) || 0, thin: getComputedStyle(b).scrollbarWidth, more: b.scrollHeight > b.clientHeight + 1 } : null; });
    check(!!bar && (bar.bar > 0 || bar.thin === 'thin'), `lists: a table below has a scroll bar of its own, in sight while there is more (${JSON.stringify(bar)})`);
  }
  // the lists below: the channels' table, two rows ticked changed together
  await press('[data-under="channels"]');
  check(await until(async () => (await screen()).bottom === 'channels' && (await S(() => document.querySelectorAll('[data-upanel="channels"].front [data-chan-row]').length > 1))), 'lists: the channels\' table in front');
  const keys = await S(() => [...document.querySelectorAll('[data-chan-row]')].slice(0, 2).map((e) => e.dataset.chanRow));
  for (const k of keys) await S((k) => document.querySelector(`[data-pick="${k}"]`).click(), k);
  check(await until(() => S(() => document.querySelector('tr.bulk')?.dataset.bulk === '2')), 'table: two rows ticked, the row that changes them together');
  await S(() => document.querySelector('tr.bulk td[data-col="shown"] input').click());
  const hidden = (ks) => S((ks) => ks.map((k) => !!window.__wsk.state().layout.channels.find((c) => c.key === k)?.hidden), ks);
  check(await until(async () => (await hidden(keys)).every(Boolean)), `table: both hidden by the row at the top (${await hidden(keys)})`);
  await S(() => document.querySelector('tr.bulk td[data-col="shown"] input').click());
  check(await until(async () => (await hidden(keys)).every((h) => !h)), 'table: both shown again');
  await press('[data-pick-all]');
  await until(() => S(() => window.__wsk.state().picked.length > 2));
  await press('[data-pick-all]');
  check(await until(() => S(() => window.__wsk.state().picked.length === 0 && !document.querySelector('tr.bulk'))), 'table: all ticked by the head, none again');
  // the head is one row (what a run of columns is about before its first); a column's name pressed puts the table
  // in its order (the core's `ChanView`: the lanes stay), again the other way, again back; the rows narrowed to words
  {
    const order = () => S(() => [...document.querySelectorAll('[data-upanel="channels"].front [data-chan-row]')].map((e) => e.dataset.chanRow));
    const lanes = await order();
    check((await S(() => document.querySelectorAll('[data-chan-table] thead tr').length)) === 1 && (await S(() => document.querySelectorAll('[data-chan-table] thead [data-section]').length)) >= 2, 'table: its head one row, the sections said in it');
    await press('[data-sort="name"]');
    check(await until(() => S(() => window.__wsk.state().chan_table.cols[0].sorted === false && document.querySelector('th[data-col="name"]')?.getAttribute('aria-sort') === 'ascending')), 'table: sorted by the name');
    await press('[data-sort="name"]');
    check(await until(async () => (await S(() => window.__wsk.state().chan_table.cols[0].sorted === true)) && (await order())[0] !== lanes[0]), `table: the other way (${(await order()).slice(0, 3)})`);
    await press('[data-sort="name"]');
    check(await until(async () => (await order()).join() === lanes.join()), 'table: the lanes\' order again');
    const laneKeys = await S(() => window.__wsk.state().lane_marks.map((m) => m.key));
    await S((w) => {
      const e = document.querySelector('[data-chan-filter]');
      e.value = w;
      e.dispatchEvent(new InputEvent('input', { bubbles: true }));
    }, lanes[1]);
    check(await until(async () => (await order()).length >= 1 && (await order()).length < lanes.length && (await order()).includes(lanes[1])), `table: narrowed to "${lanes[1]}" (${await order()})`);
    check((await S(() => window.__wsk.state().lane_marks.map((m) => m.key))).join() === laneKeys.join(), 'table: narrowed, the lanes as they were');
    await S(() => {
      const e = document.querySelector('[data-chan-filter]');
      e.value = '';
      e.dispatchEvent(new InputEvent('input', { bubbles: true }));
    });
    check(await until(async () => (await order()).length === lanes.length), 'table: every row again');
  }
  // a lane's eye hides it (the first lane's, at the label's right end): the lane stays as a thin one of its name,
  // and the thin lane's eye, pressed where it was hidden, brings it back
  {
    const a = await S(() => window.__wsk.areas(1));
    const r = await (await page.$('.canvas-box')).boundingBox();
    const first = await S(() => window.__wsk.state().lane_marks[0].key);
    const isHidden = () => S((k) => ({ layout: !!window.__wsk.state().layout.channels.find((c) => c.key === k)?.hidden, mark: window.__wsk.state().lane_marks.find((m) => m.key === k)?.hidden === true, marks: window.__wsk.state().lane_marks.length }), first);
    const marks0 = (await isHidden()).marks;
    await page.mouse.click(r.x + a.plot_l - 12, r.y + a.lanes_top + 9);
    const hid = await until(async () => { const h = await isHidden(); return h.layout && h.mark; }, 4000);
    check(hid && a.label_r < a.plot_l, `label: the eye hides its lane (label_r ${a.label_r}, plot_l ${a.plot_l})`);
    check((await isHidden()).marks === marks0, `label: the hidden lane is still there, a thin one of its name (${JSON.stringify(await isHidden())})`);
    // (hidden lanes left out: said on the line of results, with both ways back)
    await S(() => window.__wsk.cmd({ OmitHidden: true }));
    check(await until(() => S(() => !!document.querySelector('[data-line-note="rows"]') && !!document.querySelector('[data-note-action="rows_thin"]'))), 'label: hidden lanes left out are said on the line of results');
    await press('[data-note-action="rows_thin"]');
    check(await until(() => S(() => !window.__wsk.state().layout.omit_hidden && !document.querySelector('[data-line-note="rows"]'))), 'label: "show them thin" brings the thin lanes back');
    // (the press is read by the core against its lanes as they stand: the state above is all it waits for)
    await page.mouse.click(r.x + a.plot_l - 12, r.y + a.lanes_top + 9);
    check(await until(async () => { const h = await isHidden(); return !h.layout && !h.mark; }, 4000), 'label: the thin lane\'s eye shows it again');
    await S(() => { const s = window.__wsk.state(); const keys = s.layout.channels.filter((c) => c.hidden).map((c) => c.key); return keys.length ? window.__wsk.cmd({ EditChannels: { keys, edit: { Shown: true } } }) : null; });
    check((await S(() => window.__wsk.state().lane_marks?.length ?? 0)) > 0, 'label: each lane\'s marks in the state');
  }
  // a channel's name pressed on its lane's label (docs/design.md §6): the channel chosen and its card open at the
  // label, over the waveform at the right of the labels; an edit on the card is the channel's; Escape and a press
  // outside close it; with several chosen (Ctrl and a press) one card goes to all; its foot opens the table below
  {
    const a = await S(() => window.__wsk.areas(1));
    const r = await (await page.$('.canvas-box')).boundingBox();
    const first = await S(() => window.__wsk.state().lane_marks[0].key);
    const card = () => S(() => { const e = document.querySelector('[data-chan-card]'); const b = e?.getBoundingClientRect(); return e ? { keys: e.dataset.chanCard, title: e.querySelector('[data-card-title]')?.dataset.cardTitle ?? '', rows: [...e.querySelectorAll('[data-card-row]')].map((x) => x.dataset.cardRow), left: b.left, top: b.top, bottom: b.bottom, core: window.__wsk.state().screen.card } : null; });
    const gone = () => until(() => S(() => !document.querySelector('[data-chan-card]') && !window.__wsk.state().screen.card), 4000);
    const style = (k) => S((k) => window.__wsk.state().layout.channels.find((c) => c.key === k) ?? null, k);
    await S(() => window.__wsk.cmd({ SetLaneScale: { scale: null } }));
    await page.mouse.click(r.x + 40, r.y + a.lanes_top + 9);
    check(await until(async () => (await card())?.keys === first, 5000), `card: a name pressed opens the channel's card (${JSON.stringify(await card())}, wanted ${first})`);
    const c1 = await card();
    check(!!c1 && c1.core && c1.left >= r.x + a.plot_l - 1 && c1.top >= r.y && c1.bottom <= (await S(() => window.innerHeight)) + 1, `card: at the label, over the waveform at the right of the labels' column, inside the window (${JSON.stringify(c1)}, plot from ${r.x + a.plot_l})`);
    check(['basic', 'arrange', 'role', 'capture', 'filter', 'tools'].every((x) => c1?.rows.includes(x)), `card: a row for everything that is set of a channel (${c1?.rows})`);
    check(await S(() => [...document.querySelectorAll('[data-chan-card] [data-card-row]')].every((e) => e.querySelector('.card-cap')?.textContent.trim())), 'card: every row has its caption');
    // an edit on the card: the name typed, the lane hidden and shown again
    await S(() => { const i = document.querySelector('[data-chan-card] [data-typed="Name"]'); i.value = 'CARD'; i.dispatchEvent(new Event('change', { bubbles: true })); });
    check(await until(async () => (await style(first))?.label === 'CARD', 4000), `card: a name typed on it is the channel's (${JSON.stringify(await style(first))})`);
    check(await until(async () => (await card())?.title === 'CARD', 4000), 'card: and its head says the new name');
    await S(() => { const i = document.querySelector('[data-chan-card] [data-typed="Name"]'); i.value = ''; i.dispatchEvent(new Event('change', { bubbles: true })); });
    await S(() => document.querySelector('[data-chan-card] [data-check="shown"]').click());
    check(await until(async () => (await style(first))?.hidden === true, 4000), 'card: "Shown" unticked hides the lane');
    check(!!(await card()), 'card: it stays open while it is edited');
    await S(() => document.querySelector('[data-chan-card] [data-check="shown"]').click());
    check(await until(async () => !(await style(first))?.hidden, 4000), 'card: and ticked shows it again');
    // the channel after, by its head: the card follows (and says where that lane is)
    await S(() => document.querySelector('[data-chan-card] [data-card-act="next"]').click());
    check(await until(async () => { const c = await card(); return c && c.keys !== first && !c.keys.includes(' '); }, 4000), `card: ▶ goes to the channel after (${(await card())?.keys})`);
    const second = (await card()).keys;
    await until(() => S(() => !!window.__wsk.card(1)), 3000);
    const at2 = await S(() => window.__wsk.card(1));
    // Escape closes it
    await page.keyboard.press('Escape');
    check(await gone(), 'card: Escape closes it');
    check((await S(() => window.__wsk.state().chan_bulk?.keys?.join())) === second, 'card: the channel stays chosen');
    // a press outside it closes it (on the waveform)
    await page.mouse.click(r.x + 40, r.y + a.lanes_top + 9);
    await until(async () => (await card())?.keys === first, 4000);
    await page.mouse.click(r.x + r.width - 30, r.y + a.lanes_top + 9);
    check(await gone(), 'card: a press outside closes it');
    // several: Ctrl and a press on another name; one card for both, a change goes to each
    if (at2) {
      // the channel chosen, its name pressed again: let go (no card, nothing chosen)
      await page.mouse.click(r.x + 40, r.y + a.lanes_top + 9);
      check(await until(() => S(() => (window.__wsk.state().chan_bulk?.keys ?? []).length === 0 && !document.querySelector('[data-chan-card]')), 4000), 'card: the name of the channel chosen pressed again lets it go');
      await new Promise((r) => setTimeout(r, 600)); // (not a double click)
      await page.mouse.click(r.x + 40, r.y + a.lanes_top + 9);
      await until(async () => (await card())?.keys === first, 4000);
      await page.keyboard.down('Control');
      await page.mouse.click(r.x + 40, r.y + at2[1] + Math.min(9, at2[2] / 2));
      await page.keyboard.up('Control');
      check(await until(async () => (await card())?.keys === `${first} ${second}`, 4000), `card: Ctrl and a press on another name, one card for both (${(await card())?.keys})`);
      check(/2/.test((await card())?.title ?? ''), `card: its head says how many (${(await card())?.title})`);
      await S(() => document.querySelector('[data-chan-card] [data-check="shown"]').click());
      check(await until(async () => (await style(first))?.hidden === true && (await style(second))?.hidden === true, 4000), 'card: a change goes to every channel chosen');
      await S(() => document.querySelector('[data-chan-card] [data-check="shown"]').click());
      await until(async () => !(await style(first))?.hidden && !(await style(second))?.hidden, 4000);
    } else check(false, 'card: where the second lane is (the frame says no card)');
    // its foot: the channels' table below, the card closed
    await S(() => document.querySelector('[data-chan-card] [data-card-table]')?.click());
    check((await gone()) && (await until(async () => (await screen()).bottom === 'channels' && (await screen()).bottom_open)), 'card: its foot opens the channels\' table below');
    await S(() => window.__wsk.cmd({ PickChannels: { keys: [] } }));
    await S(() => window.__wsk.cmd({ Screen: { Bottom: 'results' } }));
  }
  // more lanes than the view holds (made taller for it): "▼ N more" beside the ruler, a press scrolls a
  // view's height and "▲ N more" is beside it; a bar at the right says where the view is
  {
    await S(() => window.__wsk.cmd({ SetLaneScale: { scale: 5 } }));
    const more = (k) => S((k) => { const e = document.querySelector(`[data-lanes-more="${k}"]`); if (!e) return null; const r = e.getBoundingClientRect(); const top = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2); return { text: e.textContent.trim(), front: e.contains(top) }; }, k);
    const below = await until(() => more('below'), 5000);
    check(!!below && /^▼ .*\d/.test(below.text) && below.front && !(await more('above')), `lanes: those below the view are said beside the ruler (${JSON.stringify(below)})`);
    check(await S(() => { const b = document.querySelector('[data-lanes-bar] i'); return !!b && b.getBoundingClientRect().height > 0; }), 'lanes: a bar at the right for where the view is');
    const n0 = Number(below?.text.match(/\d+/)?.[0] ?? 0);
    await press('[data-lanes-more="below"]');
    const above = await until(() => more('above'), 5000);
    const after = await more('below');
    check(!!above && /^▲ .*\d/.test(above.text) && above.front && Number(after?.text.match(/\d+/)?.[0] ?? 0) < n0, `lanes: a press scrolls a view's height (${JSON.stringify(above)}, below ${JSON.stringify(after)})`);
    await press('[data-lanes-more="above"]');
    check(await until(async () => !(await more('above'))), 'lanes: and back to the top');
    await S(() => window.__wsk.cmd({ SetLaneScale: { scale: null } }));
    check(await until(async () => !(await more('below')) && !(await more('above'))), 'lanes: all in sight again, nothing said');
  }
  // where the clocked buses took their bits: small arrows on the clocks' lanes (up: read on the rising edge), and
  // what was read, a 0 or a 1 on the data's; only once each has room; the View tab's switch takes them away
  {
    const reads = () => S(() => window.__wsk.reads(1) ?? []);
    const bus = await S(() => { const cs = window.__wsk.state().claims?.claims ?? []; const i = cs.findIndex((c) => c.reads && c.reads.head.length >= 9); return i < 0 ? null : { claim: i, protocol: cs[i].protocol, ...cs[i].reads }; });
    check(!!bus, `reads: a clocked bus's reading has the instants it took its bits at (${JSON.stringify(bus && { claim: bus.claim, protocol: bus.protocol, n: bus.n, rise: bus.rise })})`);
    if (bus) {
      const a = await S(() => window.__wsk.areas(1));
      const r = await (await page.$('.canvas-box')).boundingBox();
      const width = r.width - a.plot_l;
      const n = await S(() => window.__wsk.state().doc.n_ticks);
      const show = (vp) => S((vp) => window.__wsk.cmd({ SetViewport: vp }), vp);
      await show({ t0: 0, tpp: n / width, width });
      check(await until(async () => (await reads()).length === 0, 3000), `reads: the whole recording in view, no mark (none has room) (${JSON.stringify(await reads())})`);
      const pitch = (bus.head[8] - bus.head[0]) / 8;
      await show({ t0: bus.head[0] - 3 * pitch, tpp: (14 * pitch) / width, width });
      const m = await until(async () => (await reads()).find((x) => x.claim === bus.claim) ?? null, 5000);
      check(!!m && m.n >= 9 && m.rise === bus.rise && m.x >= a.plot_l && /\S/.test(m.said ?? ''), `reads: zoomed on its first clocks, a mark at each on its clock's lane (${JSON.stringify(m)})`);
      const bits = () => S((claim) => (window.__wsk.bits(1) ?? []).filter((x) => x.claim === claim), bus.claim);
      const d = await until(async () => (await bits())[0] ?? null, 5000);
      check(!!d && /^[01]{8,}$/.test(d.bits) && d.x >= a.plot_l && d.said?.includes(`${d.line} ${d.bits[0]}`), `reads: and what was read, on its data line's lane (${JSON.stringify(d)})`);
      if (shots) await page.screenshot({ path: path.join(shots, 'smoke-reads.png') });
      await ribbonTab(page, 'view');
      await bandPress(page, '[data-cmd="view.read_marks"]');
      check(await until(async () => (await S(() => window.__wsk.state().layout.read_marks_off === true)) && (await reads()).length === 0 && (await bits()).length === 0, 5000), 'reads: the View tab\'s switch takes the marks away');
      await bandPress(page, '[data-cmd="view.read_marks"]');
      check(await until(async () => (await S(() => !window.__wsk.state().layout.read_marks_off)) && (await reads()).some((x) => x.claim === bus.claim), 5000), 'reads: and brings them back');
      await show({ t0: 0, tpp: n / width, width });
    }
  }
  // a bus's rows on the waveform (the core's `rows`): an I2C bus has one, what it carried; a row hidden
  // (the eye of its name, the menu over it, the tick of the bus's details: one command) is said by the bus's rows
  // and kept in the layout by the kind of bus; the tick of the bus's details brings it back
  {
    const cs = await S(() => (window.__wsk.state().claims?.claims ?? []).map((c, i) => ({ i, protocol: c.protocol, rows: c.rows ?? [] })));
    const i2c = cs.find((c) => c.protocol === 'i2c');
    check(!!i2c && JSON.stringify(i2c.rows.map((r) => r.key)) === '["transactions"]' && i2c.rows[0].label === 'I2C' && i2c.rows.every((r) => r.shown), `rows: an I2C bus is one row (${JSON.stringify(i2c?.rows)})`);
  }
  // the buses' table; the lists folded to their head and open again
  await press('[data-under="claims"]');
  check(await until(() => S(() => document.querySelectorAll('[data-upanel="claims"].front [data-bus-table] tr[data-bus-at]').length > 0)), 'lists: the buses\' table in front');
  await press('[data-under-toggle]');
  check(await until(async () => !(await screen()).bottom_open && (await S(() => !!document.querySelector('.under.shut')))), 'lists: folded to their head');
  await press('[data-under-toggle]');
  check(await until(async () => (await screen()).bottom_open), 'lists: open again');
  // a command brings a list forward here as on the desktop
  await S(() => window.__wsk.cmd({ Screen: { Bottom: 'results' } }));
  check(await until(() => S(() => !!document.querySelector('[data-upanel^="list-"].front'))), 'lists: one brought forward by a command');
  check(await fitsWindow(), 'screen: nothing wider than the window (1400)');
  if (shots) await page.screenshot({ path: path.join(shots, 'smoke-screen.png') });
  // a narrower window: the groups that do not fit are buttons of their caption and value (one opens below it), the
  // rest under "More"
  await ribbonTab(page, 'capture');
  await page.setViewport({ width: 820, height: 800 });
  const folded = await until(() => S(() => document.querySelectorAll('[data-band-row] [data-group-fold]').length), 5000);
  check(folded > 0 && (await S(() => document.querySelector('[data-band-row]').scrollWidth <= document.querySelector('[data-band-row]').clientWidth + 1)), `ribbon: narrower, groups folded to buttons (${folded}), the band within its room`);
  await S(() => document.querySelector('[data-band-row] [data-group-fold]')?.click());
  check(await until(() => S(() => !!document.querySelector('.group-pop [data-group]'))), 'ribbon: a folded group opens below its button');
  await page.keyboard.press('Escape');
  check(await until(() => S(() => !document.querySelector('.group-pop'))), 'ribbon: closed by Escape');
  check(await fitsWindow(), 'screen: nothing wider than the window (820)');
  // a phone's width: every group a button, a sheet from below; the lists foldable; what is chosen one of them
  await page.setViewport({ width: 390, height: 800 });
  check(await until(() => S(() => !!document.querySelector('.screen.phone') && !document.querySelector('[data-band-row] > [data-group]') && document.querySelectorAll('[data-band-row] [data-group-fold]').length >= 4), 5000), 'phone: every group of the band a button');
  const tall = await S(() => Math.min(...[...document.querySelectorAll('[data-band-row] [data-group-fold], .ribbon [data-rtab], .under-tabs button, .top [data-capture]')].map((e) => e.getBoundingClientRect().height)));
  check(tall >= 40, `phone: what is pressed a finger's size (${tall} px at least)`);
  await S(() => document.querySelector('[data-group-fold="how"]').click());
  check(await until(() => S(() => !!document.querySelector('.sheet[data-sheet="how"] [data-field="how"]'))), 'phone: a group opens as a sheet from below');
  await press('[data-sheet-close]');
  check(await until(() => S(() => !document.querySelector('.sheet'))), 'phone: the sheet closed');
  check(await S(() => !!document.querySelector('[data-under="detail"]') && !document.querySelector('.under > aside.details')), 'phone: what is chosen one of the lists');
  // the buses' chips that find no room are under "N more" (the one chosen stays in the row): it lists every bus,
  // narrowed by words typed, and one pressed there is shown
  {
    await press('[data-under="results"]');
    const narrow = await until(() => S(() => { const box = document.querySelector('.upanel.front [data-listpick]'); const m = box?.querySelector('[data-pick-more]'); return box ? { more: m?.textContent.trim() ?? '', on: box.querySelectorAll('[data-pick-bus].on').length, chips: box.querySelectorAll('[data-pick-bus]').length, buses: window.__wsk.state().lists[0]?.pick?.buses?.length ?? 0, wide: box.scrollWidth <= box.clientWidth + 1 } : null; }), 5000);
    // (a recording of two buses has room for both chips on a phone's width: then none is under "N more")
    check(!!narrow && narrow.on === 1 && (/\d/.test(narrow.more) || narrow.chips === narrow.buses), `pick: narrow, the chips with no room are under "N more", the one chosen stays (${JSON.stringify(narrow)})`);
    if (narrow?.more) {
      await press('.upanel.front [data-pick-more]');
      const all = await until(() => S(() => (document.querySelector('[data-pick-filter]') ? document.querySelectorAll('[data-pick-any]').length : 0)), 5000);
      const buses = await S(() => window.__wsk.state().lists[0].pick.buses.map((b) => ({ claim: b.claim, chip: b.chip, on: b.on })));
      check(all === buses.length, `pick: "N more" lists every bus (${all} of ${buses.length})`);
      const want = buses.find((b) => !b.on) ?? buses[0];
      const word = want.chip.split(' ')[0];
      await S((w) => { const e = document.querySelector('[data-pick-filter]'); e.value = w; e.dispatchEvent(new Event('input', { bubbles: true })); }, word);
      const hits = buses.filter((b) => b.chip.toLowerCase().includes(word.toLowerCase())).length;
      check(await until(() => S((n) => document.querySelectorAll('[data-pick-any]').length === n, hits), 3000), `pick: narrowed by the words typed ("${word}": ${hits})`);
      await press(`[data-pick-any="${want.claim}"]`);
      check(await until(() => S((c) => window.__wsk.state().lists[0].claim === c && !document.querySelector('[data-pick-filter]') && document.querySelector('.upanel.front [data-pick-bus].on')?.dataset.pickBus === String(c), want.claim), 5000), 'pick: one pressed there is shown, its chip in the row');
    }
  }
  // the rows of tabs that do not fit scroll sideways and say so (the edge with more past it fades), the tab chosen
  // in view
  {
    const rows = await S(() => ['.rtabs-in', '.under-tabs'].map((q) => {
      const e = document.querySelector(q);
      const sel = e.querySelector('[aria-selected="true"]')?.getBoundingClientRect();
      const b = e.getBoundingClientRect();
      return { q, over: e.scrollWidth > e.clientWidth + 1, more: e.dataset.more ?? '', seen: !sel || (sel.left >= b.left - 1 && sel.right <= b.right + 1) };
    }));
    for (const r of rows) check((r.over ? r.more !== '' : r.more === '') && r.seen, `phone: ${r.q} ${r.over ? `says there is more (${r.more})` : 'fits'}, the tab chosen in view`);
    await ribbonTab(page, 'view');
    check(await until(() => S(() => {
      const e = document.querySelector('.rtabs-in');
      const [r, b] = [document.querySelector('[data-rtab="view"]').getBoundingClientRect(), e.getBoundingClientRect()];
      return r.right <= b.right + 1 && r.left >= b.left - 1;
    })), 'phone: the last tab pressed is brought into view whole');
  }
  check(await fitsWindow(), 'screen: nothing wider than the window (390)');
  if (shots) await page.screenshot({ path: path.join(shots, 'smoke-phone.png') });
  await page.close();
});

// 2g. the ribbon says what to do, and the lists below say what they are (docs/design.md §6): at 1366 px no group
// of any band folds, in Japanese and in English; every control of a band has a sentence of what a press does, and
// one that cannot be pressed says why; "More" at the band's end holds the rest of the tab (the same kind of
// items; one pressed there does its work and the menu goes); the Range group's own "More"; the lists below in
// the order results, then the two tables of settings (after a divider), named by the core; a list with nothing
// to show says what it is for; a results list read as a table or as text in its own text view (no tab, no choice
// of a bus of its own); the button of what is chosen named for it, pressed while open
await section('2g', async () => {
  for (const lang of ['ja', 'en']) {
    const page = await open(`?file=files/examples/mixed-1.wireskein&gpu=webgl2&lang=${lang}`, `says-${lang}`);
    await page.setViewport({ width: 1366, height: 768 });
    const S = (f, ...a) => page.evaluate(f, ...a);
    check(await until(async () => (await colours(page)) > 4), `says (${lang}): the waveform is drawn`);
    for (const tab of ['capture', 'analysis', 'tools', 'view']) {
      await ribbonTab(page, tab);
      // (measured once drawn: the fit is asked of the core after the groups' widths are known)
      const fit = await until(() => S((tab) => {
        const row = document.querySelector(`[data-band="${tab}"] [data-band-row]`);
        const band = window.__wsk.state().ribbon.find((b) => b.tab === tab);
        if (!row || row.querySelectorAll('[data-group]').length + row.querySelectorAll('[data-group-fold]').length !== band.groups.length) return null;
        return { folded: row.querySelectorAll('[data-group-fold]').length, said: row.dataset.bandFolded, groups: band.groups.length, more: !!row.querySelector('[data-band-more]'), fits: row.scrollWidth <= row.clientWidth + 1 };
      }, tab), 5000);
      check(!!fit && fit.folded === 0 && fit.said === '0' && fit.more && fit.fits && fit.groups >= 4 && fit.groups <= 5, `says (${lang}): at 1366 px no group of "${tab}" folds, "More" at its end (${JSON.stringify(fit)})`);
      // every control: a sentence under the pointer; greyed, why
      const mute = await S((tab) => {
        const row = document.querySelector(`[data-band="${tab}"] [data-band-row]`);
        const out = [];
        for (const e of row.querySelectorAll('[data-group] .ritem[data-cmd], [data-group] .ritem[data-open], [data-group] [data-field]')) {
          const name = e.dataset.cmd ?? e.dataset.open ?? e.dataset.field;
          if ((e.getAttribute('title') ?? '').length < 8) out.push(`${name}: no sentence`);
          const off = e.matches('button') ? e.disabled : e.classList.contains('off');
          if (off && !(e.dataset.why ?? '').length) out.push(`${name}: greyed, no reason`);
        }
        return out;
      }, tab);
      check(mute.length === 0, `says (${lang}): every control of "${tab}" says what it does, and why it cannot be used (${mute.join('; ')})`);
      // a button's label is not a key of the catalogue
      const keys = await S((tab) => [...document.querySelectorAll(`[data-band="${tab}"] [data-band-row] .ritem`)].map((e) => e.textContent.trim()).filter((x) => /^(rb|tip|panel|menu)\.[a-z_.]+$/.test(x)), tab);
      check(keys.length === 0, `says (${lang}): the labels of "${tab}" are words (${keys})`);
    }
    // the tabs by their names: what one wants to do
    const names = await S(() => [...document.querySelectorAll('.ribbon [data-rtab]')].map((e) => e.textContent.trim()));
    check(names.join() === (lang === 'ja' ? '取り込み,解析,測定,表示' : 'Capture,Analysis,Measure,View'), `says (${lang}): the tabs' names (${names})`);
    // "More" of the View tab: the rest of the tab in groups with captions, as the core has them
    await ribbonTab(page, 'view');
    await S(() => document.querySelector('[data-band-more]').click());
    const more = await until(() => S(() => {
      const pop = document.querySelector('.more-pop');
      if (!pop) return null;
      const want = window.__wsk.state().ribbon.find((b) => b.tab === 'view').more;
      const got = [...pop.querySelectorAll('[data-more-group]')];
      return { want: want.map((g) => g.id).join(), got: got.map((e) => e.dataset.moreGroup).join(), caps: got.every((e) => (e.querySelector('.rcap')?.textContent ?? '').length > 0), said: [...pop.querySelectorAll('.ritem')].every((e) => (e.getAttribute('title') ?? '').length >= 8), unsaid: [...pop.querySelectorAll('.ritem')].filter((e) => (e.getAttribute('title') ?? '').length < 8).map((e) => `${e.tagName} ${e.className} "${e.textContent.trim().slice(0, 30)}" title="${e.getAttribute('title')}"`), inside: pop.getBoundingClientRect().right <= window.innerWidth + 1 && pop.getBoundingClientRect().bottom <= window.innerHeight + 1 };
    }), 4000);
    check(!!more && more.want === more.got && more.got.length > 0 && more.caps && more.said && more.inside, `says (${lang}): "More" has the rest of the tab in groups with captions, each item with its sentence (${JSON.stringify(more)})`);
    // one pressed there does its work, and the menu goes
    const marksOff = () => S(() => !!window.__wsk.state().layout.read_marks_off);
    const was = await marksOff();
    await S(() => document.querySelector('.more-pop [data-cmd="view.read_marks"]').click());
    check(await until(async () => (await marksOff()) !== was && (await S(() => !document.querySelector('.more-pop')))), `says (${lang}): an item of "More" pressed does its work and the menu goes`);
    if ((await marksOff()) !== was) await bandPress(page, '[data-cmd="view.read_marks"]');
    await page.keyboard.press('Escape');
    // nothing of a band is in its "More" as well
    const twice = await S(() => window.__wsk.state().ribbon.map((b) => {
      const id = (i) => JSON.stringify(i.kind);
      const on = new Set(b.groups.flatMap((g) => g.items.map(id)));
      return b.more.flatMap((g) => g.items.map(id)).filter((k) => on.has(k));
    }).flat());
    check(twice.length === 0, `says (${lang}): nothing is twice in a tab (${twice})`);
    // the Range group's own "More": with no range selected, each greyed and saying why
    await S(() => window.__wsk.cmd('ClearRange'));
    check(await onBand(page, '[data-field-open="range_more"]'), `says (${lang}): the Range group has a "More" of its own`);
    await S(() => document.querySelector('[data-field-open="range_more"]').click());
    const rm = await until(() => S(() => {
      const b = [...document.querySelectorAll('.field-pop [data-cmd]')];
      return b.length ? b.map((e) => ({ cmd: e.dataset.cmd, off: e.disabled, title: e.getAttribute('title') ?? '' })) : null;
    }), 3000);
    check(!!rm && rm.map((x) => x.cmd).join() === 'export.range,range.open_tab,range.crop' && rm.every((x) => x.title.length >= 8) && rm.filter((x) => x.cmd !== 'range.open_tab').every((x) => x.off), `says (${lang}): save as, open in a new tab and keep only the selection are there, each with its sentence or its reason (${JSON.stringify(rm)})`);
    await page.keyboard.press('Escape');
    await page.keyboard.press('Escape');

    // the lists below: results first, then the two tables of settings after a divider, named by the core
    const tabs = await S(() => {
      const b = window.__wsk.state().bottoms;
      return { tabs: [...document.querySelectorAll('.under-tabs [data-under]')].map((e) => ({ k: e.dataset.under.split('-')[0], text: e.textContent.trim(), title: e.getAttribute('title') ?? '', settings: e.parentElement.classList.contains('forsetting') })), names: [b.results.name, b.channels.name, b.buses.name] };
    });
    const kinds = tabs.tabs.map((x) => x.k).join();
    check(/^list(,list)*,channels,claims/.test(kinds) && !/terminal/.test(kinds), `lists (${lang}): what was read, then the two tables of settings (${kinds})`);
    const named = tabs.tabs.filter((x) => ['list', 'channels', 'claims'].includes(x.k));
    check(named.every((x) => x.title.length >= 8 && tabs.names.some((n) => x.text.startsWith(n))) && named.every((x) => x.settings === (x.k !== 'list')), `lists (${lang}): each named for what it is, with its sentence; the tables of settings marked as such (${JSON.stringify(named)})`);
    check(tabs.names.join() === (lang === 'ja' ? '読んだ結果,チャンネルの設定,バスの設定' : 'Results read,Channel settings,Bus settings'), `lists (${lang}): their names (${tabs.names})`);
    // with rows to show, no line of help
    await S(() => window.__wsk.cmd({ Screen: { Bottom: 'results' } }));
    check(await until(() => S(() => !!document.querySelector('[data-upanel^="list-"].front') && !document.querySelector('[data-under-help]'))), `lists (${lang}): a list with rows says nothing more`);
    // what is chosen: the button named for it, a sentence, pressed while open
    const det = async () => S(() => { const b = document.querySelector('[data-detail-toggle]'); return b ? { text: b.textContent.trim(), title: b.getAttribute('title') ?? '', on: b.getAttribute('aria-pressed') === 'true', open: !!document.querySelector('.under > aside.details') } : null; });
    const d0 = await det();
    check(!!d0 && d0.text === (lang === 'ja' ? '選んだものの詳細' : 'Details of what is chosen') && d0.title.length >= 8 && d0.on === d0.open, `lists (${lang}): the button of what is chosen says what opens (${JSON.stringify(d0)})`);
    await S(() => document.querySelector('[data-detail-toggle]').click());
    check(await until(async () => { const d = await det(); return d.on !== d0.on && d.on === d.open; }), `lists (${lang}): pressed, it is shown pressed while the details are open`);
    await S(() => document.querySelector('[data-detail-toggle]').click());

    // a results list read as a table or as text
    const pickOf = () => S(() => window.__wsk.state().lists[0]?.pick ?? null);
    const p0 = await until(pickOf, 5000);
    check(!!p0 && p0.modes.map((m) => m.id).join() === 'table,text' && p0.modes[0].on && !p0.text, `text (${lang}): after the bus and the layer, "table | text", a table at first (${JSON.stringify(p0?.modes?.map((m) => [m.id, m.on, m.enabled]))})`);
    const sw = await S(() => [...document.querySelectorAll('.upanel.front [data-pick-mode]')].map((e) => ({ id: e.dataset.pickMode, title: e.getAttribute('title') ?? '', on: e.getAttribute('aria-pressed') === 'true', off: e.disabled, after: !!(document.querySelector('.upanel.front .pick-layers')?.compareDocumentPosition(e) & Node.DOCUMENT_POSITION_FOLLOWING) })));
    check(sw.length === 2 && sw.every((x) => x.title.length >= 8 && x.after) && sw[0].on, `text (${lang}): the switch stands after the layers, each side with its sentence (${JSON.stringify(sw)})`);
    // a bus with bytes (a UART) chosen by its chip, then "text"
    let withText = null;
    for (const b of p0.buses) {
      await S((c) => window.__wsk.cmd(c), b.cmd);
      const p = await until(async () => { const p = await pickOf(); return p?.buses.find((x) => x.claim === b.claim)?.on ? p : null; }, 3000);
      if (p?.modes[1].enabled) { withText = b; break; }
      if (p) check(!p.text && (await S(() => document.querySelector('.upanel.front [data-pick-mode="text"]')?.disabled === true)), `text (${lang}): a bus without bytes cannot be read as text (${b.chip}: ${p.modes[1].tip})`);
    }
    if (withText) {
      await S(() => document.querySelector('.upanel.front [data-pick-mode="text"]').click());
      const shown = await until(() => S(() => {
        const p = window.__wsk.state().lists[0].pick;
        const el = document.querySelector('.upanel.front [data-term-owned]');
        if (!p.text || !el || !el.querySelectorAll('.trow').length) return null;
        return { term: p.term, own: el.dataset.term === String(p.term), source: !!el.querySelector('[data-term-source]'), tabs: [...document.querySelectorAll('.under-tabs [data-under^="terminal"]')].length, table: document.querySelector('.upanel.front .list-table').classList.contains('gone'), of: window.__wsk.state().terminals.find((t) => t.id === p.term)?.of_list, list: window.__wsk.state().lists[0].id, said: document.querySelector('.upanel.front [data-listpick]').dataset.pickSaid };
      }), 6000);
      check(!!shown && shown.own && !shown.source && shown.tabs === 0 && shown.table && shown.of === shown.list, `text (${lang}): "text" shows the bus's bytes in the list's own text view: no tab of its own, no choice of a bus (${JSON.stringify(shown)})`);
      if (shots) await page.screenshot({ path: path.join(shots, `smoke-list-text-${lang}.png`) });
      await S(() => document.querySelector('.upanel.front [data-pick-mode="table"]').click());
      check(await until(() => S(() => !window.__wsk.state().lists[0].pick.text && !document.querySelector('.upanel.front [data-term-owned]') && !document.querySelector('.upanel.front .list-table').classList.contains('gone'))), `text (${lang}): "table" brings the rows back`);
    } else {
      check(true, `text (${lang}): this recording has no bus with bytes`);
    }
    if (shots) await page.screenshot({ path: path.join(shots, `smoke-says-${lang}.png`) });
    await page.close();
  }
  // with nothing open: what cannot be used says why, and the list in front says what it is for
  // (nothing is opened: the page is not waited for as one with a recording is)
  const page = await open('?gpu=webgl2&lang=en', 'says-empty', null, false);
  await until(() => page.evaluate(() => !!window.__wsk?.state?.()?.ribbon), 30000);
  await page.setViewport({ width: 1366, height: 768 });
  const S = (f, ...a) => page.evaluate(f, ...a);
  await ribbonTab(page, 'tools');
  const why = await until(() => S(() => { const b = document.querySelector('[data-band="tools"] [data-open="stats"]'); return b ? { off: b.disabled, why: b.dataset.why ?? '', title: b.getAttribute('title') ?? '' } : null; }), 5000);
  check(!!why && why.off && why.why === 'Usable once a recording is open or captured' && why.title === why.why, `says: with nothing open, a tool says why it cannot be used (${JSON.stringify(why)})`);
  await ribbonTab(page, 'capture');
  const dev = await until(() => S(() => { const f = (k) => document.querySelector(`[data-band="capture"] [data-field="${k}"]`); return f('device') && f('lines') ? { notes: [...document.querySelectorAll('[data-band="capture"] [data-band-row] [data-group] .rnote, [data-band="capture"] [data-band-row] [data-group] .rline .dim')].map((e) => e.textContent.trim()).filter(Boolean), lines: f('lines').getAttribute('title') ?? '' } : null; }), 5000);
  check(!!dev && dev.notes.filter((n) => /device/i.test(n)).length <= 1 && dev.lines.length >= 8, `says: that no device is open is said once on the band, the other fields say why under the pointer (${JSON.stringify(dev)})`);
  // the lists below folded while nothing is open (the steps have the height), unfolded by a press
  check(await S(() => window.__wsk.state().lists_open === false && !!document.querySelector('.under.shut')), 'lists: folded while nothing is open');
  const steps = await S(() => { const box = document.querySelector('[data-start]').getBoundingClientRect(); return [...document.querySelectorAll('[data-start] [data-step]')].filter((e) => e.getBoundingClientRect().bottom <= box.bottom).length; });
  check(steps === 4, `start: the four steps in sight at 1366 x 768 (${steps})`);
  await S(() => document.querySelector('[data-under="channels"]').click());
  const help = await until(() => S(() => { const h = document.querySelector('[data-under-help]'); return h ? { of: h.dataset.underHelp, text: h.textContent.trim() } : null; }), 5000);
  check(!!help && help.text.length > 20, `lists: one with nothing to show says what it is for (${JSON.stringify(help)})`);
  await S(() => document.querySelector('[data-under-toggle]').click());
  await until(() => S(() => window.__wsk.state().lists_open === false));
  // a device chosen by a real pointer: the steps filled in, still all in sight above "Capture"
  const devAt = await S(() => { const r = document.querySelector('[data-start-device]').getBoundingClientRect(); return [r.left + r.width / 2, r.top + r.height / 2]; });
  await page.mouse.click(devAt[0], devAt[1]);
  check(await until(() => S(() => document.querySelectorAll('[data-start] [data-step][data-step-on]').length === 4), 10000), 'start: a device chosen by a real pointer, every step open');
  const filled = await S(() => { const foot = document.querySelector('[data-start-foot]').getBoundingClientRect().top; return [...document.querySelectorAll('[data-start] [data-step]')].map((e) => Math.round(foot - e.getBoundingClientRect().bottom)); });
  check(filled.length === 4 && filled.every((d) => d >= -1), `start: the four steps filled in and in sight above Capture at 1366 x 768 (${filled})`);
  // by a real wheel and a real pointer (the waveform's box under the start screen took both: a click reached no
  // button of it): the start screen scrolled, "Try the demo" pressed
  await page.setViewport({ width: 1366, height: 500 });
  const mid = await S(() => { const r = document.querySelector('[data-start]').getBoundingClientRect(); return [r.left + r.width / 2, r.top + 20]; });
  await page.mouse.move(mid[0], mid[1]);
  // (the window's new height is laid out first: a wheel over a screen that still fits scrolls nothing)
  const box = () => S(() => { const e = document.querySelector('[data-start]'); return { top: e.scrollTop, all: e.scrollHeight, seen: e.clientHeight }; });
  await until(async () => { const b = await box(); return b.all > b.seen + 1; }, 8000);
  await page.mouse.wheel({ deltaY: 120 });
  check(await until(async () => (await box()).top > 0, 5000), `start: scrolled by the wheel (${JSON.stringify(await box())})`);
  await page.setViewport({ width: 1366, height: 768 });
  const demo = await S(() => { const e = document.querySelector('[data-start-demo]'); e.scrollIntoView({ block: 'center' }); const r = e.getBoundingClientRect(); return [r.left + r.width / 2, r.top + r.height / 2]; });
  await page.mouse.click(demo[0], demo[1]);
  check(await until(() => S(() => !!window.__wsk.state()?.doc && !window.__wsk.state()?.setup?.capturing && window.__wsk.state().doc.changes > 0), 60000), 'start: "Try the demo" pressed by a real pointer captures');
  await page.close();
});

// 3. markers not saved: opening another file asks first; cancel keeps the first, save downloads it with its marker
await section('3', async () => {
  const page = await open('?file=files/examples/mixed-1.wireskein&gpu=webgl2&lang=en', 'unsaved');
  check(await until(async () => (await colours(page)) > 4), 'unsaved: the waveform is drawn');
  const client = await page.createCDPSession();
  const dl = tempDir('wsk-smoke-');
  await client.send('Browser.setDownloadBehavior', { behavior: 'allow', downloadPath: dl });
  const box = await (await page.$('.canvas-box')).boundingBox();
  await page.mouse.move(box.x + box.width * 0.5, box.y + box.height * 0.5);
  await page.keyboard.press('KeyM');
  const unsaved = await until(() => page.evaluate(() => window.__wsk.state()?.unsaved?.markers === true));
  check(unsaved, 'unsaved: a marker put is not saved');
  const title = () => page.evaluate(() => window.__wsk.state()?.doc?.title);
  const asked = () => page.evaluate(() => !!document.querySelector('.modal.unsaved'));
  const answer = (a) => page.evaluate((a) => document.querySelector(`.modal.unsaved [data-answer="${a}"]`)?.click(), a);
  await page.evaluate(() => window.__wsk.openUrl('files/examples/mixed-0.wireskein', 0, true));
  check(await until(asked), 'unsaved: opening another file asks first');
  check((await title()) === 'mixed-1.wireskein', 'unsaved: nothing let go while asked');
  await answer('cancel');
  check(await until(async () => !(await asked())), 'unsaved: cancel closes the question');
  await pause(300);
  check((await title()) === 'mixed-1.wireskein', `unsaved: cancel keeps the first (${await title()})`);
  check(await page.evaluate(() => window.__wsk.state()?.markers.length === 1), 'unsaved: its marker still there');
  // asked again, Esc cancels too; then save: the recording with its marker downloaded, the other opened
  await page.evaluate(() => window.__wsk.openUrl('files/examples/mixed-0.wireskein', 0, true));
  check(await until(asked), 'unsaved: asked again');
  await page.keyboard.press('Escape');
  check(await until(async () => !(await asked())), 'unsaved: Esc cancels');
  await page.evaluate(() => window.__wsk.openUrl('files/examples/mixed-0.wireskein', 0, true));
  await until(asked);
  await answer('save');
  const files = await until(() => fs.readdirSync(dl).filter((f) => !f.endsWith('.crdownload')).length && fs.readdirSync(dl));
  const kept = files ? files.find((f) => f.endsWith('.wireskein')) : null;
  check(!!kept, `unsaved: save downloads the recording (${files ? files.join(', ') : ''})`);
  if (kept) {
    const b = fs.readFileSync(path.join(dl, kept));
    check(b[0] === 0x50 && b[1] === 0x4b && b.includes('markers/markers.json'), 'unsaved: the download is a WireSkein file with its markers');
  }
  check(await until(async () => (await title()) === 'mixed-0.wireskein'), 'unsaved: then the other file opened');
  check(await page.evaluate(() => !window.__wsk.state()?.unsaved && !window.__wsk.state()?.confirm), 'unsaved: nothing left to ask');
  fs.rmSync(dl, { recursive: true, force: true });
  await page.close();
});

// 3b. the waveform tools (the measurements table, every period, a pattern, a span typed) and tabs: a second recording
// in a tab of its own, switched, a tab with a marker not saved closed through the question
await section('3b', async () => {
  const page = await open('?file=files/examples/mixed-1.wireskein&gpu=webgl2&lang=en', 'tools');
  check(await until(async () => (await colours(page)) > 4), 'tools: the waveform is drawn');
  const S = (f, ...a) => page.evaluate(f, ...a);
  // the measurements: their panel shown, the table over the view
  await S(() => window.__wsk.showPanel('stats'));
  const lines = await until(() => S(() => window.__wsk.state()?.tools?.measures?.view?.lines?.length));
  check(lines > 0 && (await S(() => window.__wsk.state().tools.measures.on)), `tools: the measurements table (${lines} lines)`);
  check(await until(() => S(() => document.querySelectorAll('.stat-line').length)), 'tools: its lines drawn');
  // every period of the first line: rows, histogram, a row clicked puts the cursors on it
  await S(() => window.__wsk.showPanel('periods'));
  await until(() => S(() => !!document.querySelector('select[data-periods-line]')));
  await S(() => {
    const s = document.querySelector('select[data-periods-line]');
    s.value = window.__wsk.state().doc.lines[0];
    s.dispatchEvent(new Event('change', { bubbles: true }));
  });
  const rows = await until(() => S(() => window.__wsk.state()?.tools?.periods?.view?.rows));
  check(rows > 0, `tools: every period of the first line (${rows} cycles)`);
  check(await until(() => S(() => document.querySelector('.hist')?.dataset.hist > 0)), 'tools: the histogram drawn');
  // (the rows are asked for again as the state changes: the row clicked as it is when found)
  check(
    await until(() =>
      S(() => {
        const s = window.__wsk.state();
        if (s?.tools?.periods?.shown === 1 && s?.measure?.cursors?.[1]) return true;
        document.querySelector('tr.prow[data-prow="1"]')?.click();
        return false;
      }),
    ),
    'tools: a row clicked shows the cycle (the cursors on it)',
  );
  // a pattern: the first line changing either way, searched, gone to
  await S(() => window.__wsk.showPanel('pattern'));
  await until(() => S(() => !!document.querySelector('tr[data-pattern-line] button[data-edge="Any"]')));
  await S(() => document.querySelector('tr[data-pattern-line] button[data-edge="Any"]').click());
  await until(() => S(() => window.__wsk.state()?.tools?.pattern?.pattern?.terms?.length));
  await S(() => document.querySelector('button[data-pattern-run]').click());
  const hits = await until(() => S(() => window.__wsk.state()?.tools?.pattern?.count));
  check(hits > 0, `tools: the pattern searched (${hits} hits)`);
  await until(() => S(() => !!document.querySelector('button[data-pattern-next]')));
  await S(() => document.querySelector('button[data-pattern-next]').click());
  check(await until(() => S(() => Number.isInteger(window.__wsk.state()?.tools?.pattern?.cur))), 'tools: the next hit shown');
  // the overview above the ruler says what it is under the pointer (the core's words, the canvas's title)
  {
    const a = await S(() => window.__wsk.areas(1));
    const r = await (await page.$('.canvas-box')).boundingBox();
    await page.mouse.move(r.x + a.plot_l + (r.width - a.plot_l) * 0.5, r.y + (a.mm_t + a.mm_b) / 2);
    await page.mouse.move(r.x + a.plot_l + (r.width - a.plot_l) * 0.5 + 3, r.y + (a.mm_t + a.mm_b) / 2);
    const tip = await until(() => S(() => { const t = document.querySelector('.canvas-box')?.title ?? ''; return /whole recording/i.test(t) && t; }));
    check(!!tip && /changes/.test(tip) && /frame/.test(tip), `overview: under the pointer it says what it shows (${tip})`);
    await page.mouse.move(r.x + a.plot_l + 40, r.y + a.lanes_top + 30);
    check(await until(() => S(() => !/whole recording/i.test(document.querySelector('.canvas-box')?.title ?? ''))), 'overview: its tip gone over the lanes');
  }
  // the waveform's menu puts things where it was opened: a right click a fifth along the plot, "Cursor A here"
  // chosen from the menu (the pointer is on the menu by then, off the waveform); cursor B at seven tenths
  {
    const a = await S(() => window.__wsk.areas(1));
    const r = await (await page.$('.canvas-box')).boundingBox();
    const width = r.width - a.plot_l;
    const got = {};
    for (const [item, which, f] of [['cursor.a', 0, 0.2], ['cursor.b', 1, 0.7]]) {
      await S(() => window.__wsk.cmd('ClearCursors'));
      await until(() => S(() => (window.__wsk.state().measure.cursors ?? []).every((c) => c == null)));
      const v = await S(() => window.__wsk.state().views[0]);
      await page.mouse.click(r.x + a.plot_l + width * f, r.y + a.lanes_top + 30, { button: 'right' });
      const has = await until(() => S((q) => !!document.querySelector(`.menu button[data-item="${q}"]`), item));
      // (the pointer moved onto the entry, as a hand does, then pressed)
      const b = has ? await (await page.$(`.menu button[data-item="${item}"]`)).boundingBox() : null;
      if (b) await page.mouse.move(b.x + b.width / 2, b.y + b.height / 2, { steps: 4 });
      if (b) await page.mouse.click(b.x + b.width / 2, b.y + b.height / 2);
      const t = await until(() => S((k) => window.__wsk.state().measure.cursor_ticks?.[k] ?? null, which));
      const want = v.t0 + (v.t1 - v.t0) * f;
      const px = typeof t === 'number' ? (Math.abs(t - want) / (v.t1 - v.t0)) * width : null;
      got[item] = { t, want: Math.round(want), middle: Math.round((v.t0 + v.t1) / 2), px };
    }
    check(
      Object.values(got).every((g) => g.px !== null && g.px <= 12),
      `menu: "Cursor A here" and "Cursor B here" put them where the right click was, not at the middle (${JSON.stringify(got)})`,
    );
    const menu = await (async () => {
      await page.mouse.click(r.x + a.plot_l + width * 0.4, r.y + a.lanes_top + 30, { button: 'right' });
      await until(() => S(() => !!document.querySelector('.menu button[data-item]')));
      const ids = await S(() => [...document.querySelectorAll('.menu button[data-item]')].map((b) => b.dataset.item));
      await page.keyboard.press('Escape');
      await until(() => S(() => !document.querySelector('.menu')));
      return ids;
    })();
    check(['cursor.a', 'cursor.b', 'marker.add', 'callout.add', 'view.fit'].every((i) => menu.includes(i)), `menu: its entries are the core's (${menu})`);
    await S(() => window.__wsk.cmd('ClearCursors'));
  }
  // the tools' tabs below: one height whichever is in front, and one closed stays closed until it is asked for again
  {
    const underH = () => S(() => Math.round(document.querySelector('section.under')?.getBoundingClientRect().height ?? 0));
    const tabsNow = () => S(() => [...document.querySelectorAll('.under-tabs [data-under]')].map((e) => e.dataset.under));
    const front = (k) => until(() => S((q) => document.querySelector('section.under')?.dataset.underFront === q, k));
    const hs = [];
    for (const k of ['results', 'stats', 'periods', 'pattern', 'channels', 'claims', 'periods']) {
      if (k === 'results') await S(() => window.__wsk.cmd({ Screen: { Bottom: 'results' } }));
      else await S((q) => document.querySelector(`.under-tabs [data-under="${q}"]`)?.click(), k);
      if (k === 'results') await until(() => S(() => !!document.querySelector('[data-upanel^="list-"].front')));
      else await front(k);
      await new Promise((r) => setTimeout(r, 120));
      hs.push(await underH());
    }
    check(hs[0] > 40 && hs.every((h) => Math.abs(h - hs[0]) <= 1), `below: one height whichever tab is in front (${hs.join(', ')})`);
    // periods is in front: closed, the lists come forward and the height stays
    await S(() => document.querySelector('[data-under-close="periods"]')?.click());
    check(await until(async () => !(await tabsNow()).includes('periods') && !(await S(() => window.__wsk.state().screen.tools)).includes('periods')), 'below: a tool closed is gone from the tabs and from the state');
    const afterClose = await S(() => window.__wsk.state().screen.bottom);
    check(afterClose === 'results', `below: the results come forward in its place (${JSON.stringify(afterClose)})`);
    // other tabs pressed, the area folded and opened, the fixed arrangement left and come back to: still closed
    for (const k of ['stats', 'channels', 'pattern']) {
      await S((q) => document.querySelector(`.under-tabs [data-under="${q}"]`)?.click(), k);
      await front(k);
    }
    await S(() => document.querySelector('[data-under-toggle]')?.click());
    await until(() => S(() => !!document.querySelector('section.under.shut')));
    await S(() => document.querySelector('[data-under-toggle]')?.click());
    await until(() => S(() => !document.querySelector('section.under.shut') && !!document.querySelector('section.under')));
    await new Promise((r) => setTimeout(r, 200));
    const still = await tabsNow();
    check(!still.includes('periods') && still.includes('stats') && still.includes('pattern'), `below: it stays closed, the others stay (${still})`);
    check(Math.abs((await underH()) - hs[0]) <= 1, `below: the height as it was (${await underH()} / ${hs[0]})`);
    // asked for again: back, in front, the same height
    await S(() => window.__wsk.showPanel('periods'));
    check((await front('periods')) && (await tabsNow()).includes('periods') && Math.abs((await underH()) - hs[0]) <= 1, 'below: asked for again it is back, the height the same');
  }
  // a span typed in the view's bar: a quarter of the recording to a half of it (in seconds), Enter
  const before = await S(() => window.__wsk.state().tools.spans[0].text);
  const span = await S(() => {
    const d = window.__wsk.state().doc;
    const len = d.n_ticks / d.tick_hz;
    return `${len / 4}..${len / 2}`;
  });
  const field = await page.$('input[data-span="1"]');
  await field.click();
  await page.keyboard.down('Control');
  await page.keyboard.press('KeyA');
  await page.keyboard.up('Control');
  await field.type(span);
  await field.press('Enter');
  const after = await until(async () => {
    const t = await S(() => window.__wsk.state().tools.spans[0].text);
    return t !== before && t;
  });
  check(!!after, `tools: a span typed shows it (${span} -> ${after})`);
  // tabs: another recording opens in a tab of its own; switched back, the first as it was
  const first = await S(() => window.__wsk.activeTab());
  await S(() => window.__wsk.openUrl('files/examples/mixed-0.wireskein'));
  check(await until(() => S(() => window.__wsk.tabs().length === 2 && window.__wsk.state()?.doc?.title === 'mixed-0.wireskein')), 'tabs: a second recording in a tab of its own');
  check(await until(async () => (await colours(page)) > 4), 'tabs: the second drawn');
  check(await S(() => document.querySelectorAll('nav.tabs .tab').length === 2), 'tabs: the bar shows both');
  // a panel of the tab behind: brought to the front while it is made, then the one in front again
  const behind = await S(async (k) => {
    const index = window.__wsk.tabs().indexOf(k);
    const r = await window.wireskein.request('GET', `/api/screenshot?panel=pattern&tab=${index}&width=480&height=320&scale=1`);
    if (r.status !== 200) return { status: r.status, error: r.body?.error };
    const im = await createImageBitmap(r.body);
    return { type: r.body.type, w: im.width, h: im.height, front: window.__wsk.activeTab() !== k };
  }, first);
  check(behind.type === 'image/png' && behind.w === 480 && behind.h === 320 && behind.front, `tabs: a panel of the tab behind drawn, the other still in front (${JSON.stringify(behind)})`);
  check(await until(() => S(() => window.__wsk.state()?.doc?.title === 'mixed-0.wireskein')), 'tabs: the state shown again the one in front');
  await S((k) => window.__wsk.switchTab(k), first);
  check(await until(() => S(() => window.__wsk.state()?.doc?.title === 'mixed-1.wireskein' && window.__wsk.state()?.tools?.pattern?.count > 0)), 'tabs: switched back, the first as it was (its pattern hits)');
  check(await until(async () => (await colours(page)) > 4), 'tabs: the first drawn again');
  // a marker not saved: closing the tab asks; cancelled it stays, discarded it goes
  const box = await (await page.$('.canvas-box')).boundingBox();
  await page.mouse.move(box.x + box.width * 0.5, box.y + box.height * 0.5);
  await page.keyboard.press('KeyM');
  await until(() => S(() => window.__wsk.state()?.unsaved?.markers === true));
  check(await until(() => S(() => document.querySelector(`nav.tabs .tab[data-tab="${window.__wsk.activeTab()}"]`)?.textContent.includes('•'))), 'tabs: an unsaved tab shows a dot');
  const asked = () => S(() => !!document.querySelector('.modal.unsaved'));
  await S((k) => document.querySelector(`button[data-tab-close="${k}"]`).click(), first);
  check(await until(asked), 'tabs: closing a tab with a marker not saved asks');
  await S(() => document.querySelector('.modal.unsaved [data-answer="cancel"]').click());
  await until(async () => !(await asked()));
  await pause(300);
  check((await S(() => window.__wsk.tabs().length)) === 2, 'tabs: cancelled, the tab stays');
  await S((k) => document.querySelector(`button[data-tab-close="${k}"]`).click(), first);
  await until(asked);
  await S(() => document.querySelector('.modal.unsaved [data-answer="discard"]').click());
  check(await until(() => S(() => window.__wsk.tabs().length === 1 && window.__wsk.state()?.doc?.title === 'mixed-0.wireskein')), 'tabs: discarded, the tab goes, the other in front');
  if (shots) await page.screenshot({ path: path.join(shots, 'smoke-tools.png') });
  await page.close();
});

// 3c. the measurements' limits (their failures marked and gone through), the delay between two lines with a limit, a
// pattern in two stages, tabs renamed and moved by a drag
await section('3c', async () => {
  const page = await open('?file=files/examples/mixed-1.wireskein&gpu=webgl2&lang=en', 'checks');
  check(await until(async () => (await colours(page)) > 4), 'checks: the waveform is drawn');
  const S = (f, ...a) => page.evaluate(f, ...a);
  const pick = (sel, value) =>
    S(
      ([sel, value]) => {
        const s = document.querySelector(sel);
        if (!s) return false;
        s.value = value;
        s.dispatchEvent(new Event('change', { bubbles: true }));
        return true;
      },
      [sel, value],
    );
  // a limit on the first line's period (at most 1 ns: every period fails), over the whole part
  await S(() => window.__wsk.showPanel('stats'));
  await until(() => S(() => window.__wsk.state()?.tools?.measures?.view?.lines?.length));
  await until(() => pick('select[data-scope="stats"]', 'Whole'));
  await until(() => S(() => window.__wsk.state()?.tools?.measures?.scope === 'Whole'));
  const line0 = await S(() => window.__wsk.state().doc.lines[0]);
  await until(() => S((n) => !!document.querySelector(`[data-stat-line="${n}"] tr[data-quantity="period"] input[data-limit-hi]`), line0));
  await S((n) => {
    const row = document.querySelector(`[data-stat-line="${n}"] tr[data-quantity="period"]`);
    row.querySelector('input[data-limit-hi]').value = '1ns';
    row.querySelector('button[data-limit-set]').click();
  }, line0);
  const fails = await until(() => S(() => window.__wsk.state()?.tools?.measures?.view?.fails_total));
  check(fails > 0, `checks: a limit set, its failures counted (${fails})`);
  check(await until(() => S(() => !!document.querySelector('td[data-verdict="fail"]'))), 'checks: the row marked as failed');
  await S(() => document.querySelector('button[data-limit-next]').click());
  check(await until(() => S(() => Number.isInteger(window.__wsk.state()?.tools?.measures?.view?.cur_fail))), 'checks: the next failure shown');
  // items of one's own: one over the range (the first line's edges over the table's count of them: 1), one on each
  // of its cycles with a limit none meets, edited from its row, then taken away
  {
    const q = /^[A-Za-z_][A-Za-z0-9_]*$/.test(line0) ? line0 : `"${line0}"`;
    const type = (k, x) =>
      S(
        ([k, x]) => {
          const i = document.querySelector(`[data-custom-form] [data-custom="${k}"]`);
          i.value = x;
          i.dispatchEvent(new Event(i.tagName === 'SELECT' ? 'change' : 'input', { bubbles: true }));
        },
        [k, x],
      );
    const item = (n) => S((n) => (window.__wsk.state()?.tools?.measures?.view?.lines ?? []).find((l) => l.name === n), n);
    await S(() => (document.querySelector('[data-custom-form]').open = true));
    await type('name', 'ratio');
    await type('expr', `edges(${q}) / ${q}.edges`);
    await S(() => document.querySelector('[data-custom-keep]').click());
    const r = await until(() => item('ratio'));
    check(r?.values?.[0]?.[1] === '1.0000' && !r.custom.error, `custom: an item over the range worked out (${JSON.stringify(r?.values)})`);
    check((await S(() => document.querySelector('[data-custom="name"]').value)) === '', 'custom: the form emptied once kept');
    await type('name', 'hi');
    await type('unit', 's');
    await type('each', line0);
    await type('expr', `high(${q})`);
    await S(() => document.querySelector('[data-custom-keep]').click());
    const h = await until(async () => {
      const x = await item('hi');
      return x?.stats?.[0] ? x : null;
    });
    check(h?.stats?.[0]?.n > 0 && h.custom.each === line0, `custom: an item on each cycle (${h?.stats?.[0]?.n} cycles, mean ${h?.stats?.[0]?.mean})`);
    await until(() => S(() => !!document.querySelector('[data-stat-line="hi"] tr[data-quantity="custom"] input[data-limit-hi]')));
    await S(() => {
      const row = document.querySelector('[data-stat-line="hi"] tr[data-quantity="custom"]');
      row.querySelector('input[data-limit-hi]').value = '1ps';
      row.querySelector('button[data-limit-set]').click();
    });
    const c = await until(async () => {
      const x = await item('hi');
      return x?.stats?.[0]?.check?.fail === true ? x.stats[0].check : null;
    });
    check(c && c.failed === c.checked && c.checked > 0, `custom: its limit checked on each cycle (${c?.failed} / ${c?.checked})`);
    await S(() => document.querySelector('[data-custom-row="ratio"] [data-custom-edit]').click());
    check((await S(() => document.querySelector('[data-custom="expr"]').value)) === `edges(${q}) / ${q}.edges`, 'custom: edited from its row into the form');
    await type('expr', `edges(${q}) / ${q}.edges * 2`);
    await S(() => document.querySelector('[data-custom-keep]').click());
    check(await until(async () => (await item('ratio'))?.values?.[0]?.[1] === '2.0000'), 'custom: put in place of the one of its name');
    const e = await S(() => window.__wsk.cmd({ Measure: { Custom: { name: 'bad', expr: 'mean(nope)', provider: 'expr' } } }));
    check(!e.ok && /nope is not an analog line/.test(e.error), `custom: one naming no line refused (${e.error})`);
    // another item read by its name; one reading itself through it refused
    await S(() => window.__wsk.cmd({ Measure: { Custom: { name: 'twice', expr: 'ratio * 2', provider: 'expr' } } }));
    check(await until(async () => (await item('twice'))?.values?.[0]?.[1] === '4.0000'), 'custom: an item read by another');
    const l = await S(() => window.__wsk.cmd({ Measure: { Custom: { name: 'ratio', expr: 'twice / 2', provider: 'expr' } } }));
    check(!l.ok && /reads itself: ratio → twice → ratio/.test(l.error), `custom: a loop of items refused (${l.error})`);
    await S(() => window.__wsk.cmd({ Measure: { RemoveCustom: 'twice' } }));
    await S(() => document.querySelector('[data-custom-row="hi"] [data-custom-remove]').click());
    await S(() => document.querySelector('[data-custom-row="ratio"] [data-custom-remove]').click());
    check(await until(async () => !(await item('hi')) && !(await item('ratio'))), 'custom: taken away');
  }
  // the delay of the first line's rising edges to the second's next change
  await S(() => window.__wsk.showPanel('delays'));
  await until(() => S(() => !!document.querySelector('select[data-delay-line="From"]')));
  const line1 = await S(() => window.__wsk.state().doc.lines[1]);
  await pick('select[data-delay-line="From"]', line0);
  await until(() => S(() => window.__wsk.state()?.tools?.delays?.from));
  await pick('select[data-delay-line="To"]', line1);
  await until(() => S(() => window.__wsk.state()?.tools?.delays?.to));
  await S(() => document.querySelector('button[data-delay-edge="To:Any"]').click());
  const n = await until(() => S(() => window.__wsk.state()?.tools?.delays?.view?.n));
  check(n > 0, `checks: the delay between two lines (${n})`);
  await S(() => {
    document.querySelector('input[data-delay-lo]').value = '10s';
    document.querySelector('button[data-delay-set]').click();
  });
  check(await until(() => S(() => { const v = window.__wsk.state()?.tools?.delays?.view; return v?.fails === v?.n && v?.n > 0; })), 'checks: a delay limit no delay meets: every one fails');
  check(
    await until(() =>
      S(() => {
        if (window.__wsk.state()?.tools?.delays?.shown === 0) return true;
        document.querySelector('tr.drow[data-drow="0"]')?.click();
        return false;
      }),
    ),
    'checks: a delay clicked shows it',
  );
  // a pattern in two stages: the first line changing, then the second
  await S(() => window.__wsk.showPanel('pattern'));
  await until(() => S(() => !!document.querySelector('button[data-add-stage]')));
  await S(() => document.querySelector('table[data-stage="1"] tr[data-pattern-line] button[data-edge="Any"]').click());
  await until(() => S(() => window.__wsk.state()?.tools?.pattern?.pattern?.terms?.length));
  await S(() => document.querySelector('button[data-add-stage]').click());
  await until(() => S(() => !!document.querySelector('table[data-stage="2"]')));
  await S(() => document.querySelectorAll('table[data-stage="2"] tr[data-pattern-line] button[data-edge="Any"]')[1].click());
  await until(() => S(() => window.__wsk.state()?.tools?.pattern?.stages?.[0]?.pattern?.terms?.length));
  // the second stage's time after the first, typed in its field, then taken away (at any time later)
  await S(() => {
    const i = document.querySelector('input[data-within="0"]');
    i.value = '5ms';
    i.dispatchEvent(new Event('change', { bubbles: true }));
  });
  const within = await until(() => S(() => window.__wsk.state()?.tools?.pattern?.stages?.[0]?.within));
  check(Math.abs(within - 5e-3) < 1e-12, `checks: a stage's time typed (${within})`);
  await S(() => {
    const i = document.querySelector('input[data-within="0"]');
    i.value = '';
    i.dispatchEvent(new Event('change', { bubbles: true }));
  });
  await until(() => S(() => window.__wsk.state()?.tools?.pattern?.stages?.[0]?.within === null));
  await S(() => document.querySelector('button[data-pattern-run]').click());
  const seq = await until(() => S(() => window.__wsk.state()?.tools?.pattern?.count));
  check(seq > 0, `checks: a pattern in two stages searched (${seq} sequences)`);
  // tabs: a second one; the first renamed with a double click, then dragged after the second
  await S(() => window.__wsk.openUrl('files/examples/mixed-0.wireskein'));
  await until(() => S(() => window.__wsk.tabs().length === 2 && window.__wsk.state()?.doc?.title === 'mixed-0.wireskein'));
  await until(async () => (await colours(page)) > 4);
  const [k1, k2] = await S(() => window.__wsk.tabs());
  // (the field typed in as soon as it is there: the name given, Enter)
  await until(() =>
    S((k) => {
      const i = document.querySelector(`input[data-tab-name="${k}"]`);
      if (!i) {
        document.querySelector(`nav.tabs .tab[data-tab="${k}"] a`)?.dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));
        return false;
      }
      i.value = 'renamed';
      i.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
      return true;
    }, k1),
  );
  check(await until(() => S((k) => document.querySelector(`nav.tabs .tab[data-tab="${k}"]`)?.textContent.includes('renamed'), k1)), 'tabs: renamed with a double click');
  await S(
    ([a, b]) => {
      const dt = new DataTransfer();
      const from = document.querySelector(`nav.tabs .tab[data-tab="${a}"]`);
      const to = document.querySelector(`nav.tabs .tab[data-tab="${b}"]`);
      const r = to.getBoundingClientRect();
      const at = { bubbles: true, cancelable: true, dataTransfer: dt, clientX: r.right - 2, clientY: r.top + 4 };
      from.dispatchEvent(new DragEvent('dragstart', at));
      to.dispatchEvent(new DragEvent('dragover', at));
      to.dispatchEvent(new DragEvent('drop', at));
      from.dispatchEvent(new DragEvent('dragend', at));
    },
    [k1, k2],
  );
  check(await until(() => S(([a, b]) => JSON.stringify(window.__wsk.tabs()) === JSON.stringify([b, a]), [k1, k2])), 'tabs: dragged after the other');
  if (shots) await page.screenshot({ path: path.join(shots, 'smoke-checks.png') });
  await page.close();
});

// 3d. the tools' tables downloaded (the measurements, the limits' failures, a pattern's hits), their findings as bands
// under the ruler (a band clicked shows its failure), a parallel bus's value in the pattern and the measurements, a
// tab's name kept for its recording in this browser
await section('3d', async () => {
  const page = await open('?file=files/examples/mixed-1.wireskein&gpu=webgl2&lang=en', 'tables');
  check(await until(async () => (await colours(page)) > 4), 'tables: the waveform is drawn');
  const S = (f, ...a) => page.evaluate(f, ...a);
  const client = await page.createCDPSession();
  const dl = tempDir('wsk-smoke-');
  await client.send('Browser.setDownloadBehavior', { behavior: 'allow', downloadPath: dl });
  const downloaded = (end) => until(() => fs.readdirSync(dl).find((f) => f.endsWith(end) && !f.endsWith('.crdownload')));
  // autoset on a recording of digital lines only: by the first one shown's rising edges (D0's period is longer than
  // the recording, so the view stays; D0 hidden, D1's: about 1 µs a period); ≈ there, the view on five of them
  const back0 = await S(() => window.__wsk.state()?.views?.[0]?.back ?? 0);
  check((await S(() => (window.__wsk.state()?.doc?.analog ?? []).length === 0)) && (await S(() => !!document.querySelector('button[data-autoset]'))), 'autoset: ≈ on a recording of digital lines only');
  await S(() => window.__wsk.cmd({ HideChannel: { key: 'D0', hidden: true } }));
  await S(() => document.querySelector('button[data-autoset]')?.click());
  check(
    await until(() => S((b) => (window.__wsk.state()?.views?.[0]?.back ?? 0) > b, back0)),
    `autoset: the view on the first digital line's periods (${JSON.stringify(await S(() => window.__wsk.state()?.tools?.spans?.[0]))})`,
  );
  await S(() => window.__wsk.cmd({ HideChannel: { key: 'D0', hidden: false } }));
  await S(() => window.__wsk.cmd('Fit'));
  const [line0, line1] = await S(() => window.__wsk.state().doc.lines);
  await S(() => window.__wsk.showPanel('stats'));
  await until(() => S(() => window.__wsk.state()?.tools?.measures?.view?.lines?.length));
  await S(([n]) => window.__wsk.cmd({ Measure: { Scope: 'Whole' } }).then(() => window.__wsk.cmd({ Measure: { LimitText: { line: n, quantity: 'period', min: '', max: '1ns' } } })), [line0]);
  check(await until(() => S(() => window.__wsk.state()?.tools?.measures?.view?.fails_total > 0)), 'tables: a limit failing');
  await until(() => S(() => !!document.querySelector('[data-export="measures"] button[data-export-csv]')));
  await S(() => document.querySelector('[data-export="measures"] button[data-export-csv]').click());
  const mcsv = await downloaded('-measurements.csv');
  check(!!mcsv && fs.readFileSync(path.join(dl, mcsv), 'utf8').startsWith('line,kind,quantity'), `tables: the measurements as CSV (${mcsv})`);
  await S(() => document.querySelector('button[data-export-fails]')?.click());
  check(!!(await downloaded('-limit-failures.csv')), 'tables: the limits\' failures as CSV');
  // the bands' strip under the ruler; a click on the first failure's band shows it
  const view = await S(() => (window.__wsk.state().views.find((v) => v.focus) ?? window.__wsk.state().views[0]).id);
  const areas = await until(() => S((v) => { const a = window.__wsk.areas(v); return a && a.band_b > a.band_t && a; }, view));
  check(!!areas, 'tables: the bands drawn under the ruler');
  const f0 = await S(() => window.__wsk.state().tools.measures.view.fails > 0);
  if (areas && f0) {
    // the first failure in the view's middle, zoomed in until its band stands alone; the cursors cleared
    await S(() => window.__wsk.cmd({ Measure: { ShowFail: 0 } }));
    // (about the middle, where the failure was put: a zoom by the command keeps the left edge)
    for (let i = 0; i < 8; i++) await S((l) => window.__wsk.cmd({ ZoomAt: { x: (document.querySelectorAll('.canvas-box')[0].getBoundingClientRect().width - l) / 2, factor: 2 } }), areas.plot_l);
    await S(() => window.__wsk.cmd('ClearCursors'));
    await until(() => S(() => window.__wsk.state()?.measure?.cursors?.every((c) => c === null)));
    await pause(300);
    const box = await page.evaluate(() => {
      const c = document.querySelectorAll('.canvas-box')[0].getBoundingClientRect();
      return { x: c.left, y: c.top, w: c.width };
    });
    await page.mouse.click(box.x + areas.plot_l + (box.w - areas.plot_l) / 2, box.y + areas.band_t + 3);
    check(
      await until(() => S(() => window.__wsk.state()?.measure?.cursors?.[0] !== null && Number.isInteger(window.__wsk.state()?.tools?.measures?.view?.cur_fail))),
      'tables: a band clicked shows its failure',
    );
  }
  // a parallel bus of the first two lines: its value as a row with a limit, and in the pattern
  await S(([a, b]) => window.__wsk.cmd({ AddBus: { name: 'AB', lines: [a, b], radix: 'Hex' } }), [line0, line1]);
  await until(() => S(() => (window.__wsk.state()?.tools?.buses ?? []).some((b) => b.label === 'AB')));
  await until(() => S(() => !!document.querySelector('input[data-measure-bus="AB"]')));
  await S(() => document.querySelector('input[data-measure-bus="AB"]').click());
  check(await until(() => S(() => window.__wsk.state()?.tools?.measures?.view?.lines?.some((l) => l.name === 'AB' && l.bus))), 'tables: a bus\'s value measured');
  await S(() => window.__wsk.showPanel('pattern'));
  await until(() => S(() => !!document.querySelector('[data-pattern-bus="1"] select')));
  await S(() => {
    const row = document.querySelector('[data-pattern-bus="1"]');
    const sel = row.querySelector('select');
    sel.value = [...sel.options].find((o) => o.textContent === 'AB').value;
    const i = row.querySelector('input[data-bus-value]');
    i.value = '0x3';
    i.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
  });
  check(await until(() => S(() => window.__wsk.state()?.tools?.pattern?.pattern?.bus?.cmp?.Eq === 3)), 'tables: a bus value asked of the pattern');
  await S(() => document.querySelector('button[data-pattern-run]').click());
  const hits = await until(() => S(() => window.__wsk.state()?.tools?.pattern?.searched && !window.__wsk.state()?.tools?.pattern?.busy && (window.__wsk.state().tools.pattern.count ?? 0) + 1));
  check(hits > 1, `tables: the pattern on the bus's value (${hits - 1} hits)`);
  await until(() => S(() => !!document.querySelector('[data-export="pattern"] button[data-export-json]')));
  await S(() => document.querySelector('[data-export="pattern"] button[data-export-json]').click());
  check(!!(await downloaded('-pattern-hits.json')), 'tables: the pattern\'s hits as JSON');
  // a tab's name kept for its recording: renamed, closed, opened again
  const k = await S(() => window.__wsk.activeTab());
  await S((key) => window.__wsk.renameTab(key, 'kept name'), k);
  check(await S(() => (localStorage.getItem('wireskein.tabNames') ?? '').includes('kept name')), 'tabs: the name kept in the browser');
  // one right after the other, each in a tab of its own, its state and its tab's name there as soon as it is open
  // (the second once went into the first's tab: the tab's state came only with the next frame)
  await S(() => window.__wsk.openUrl('files/examples/mixed-0.wireskein'));
  check(await S(() => window.__wsk.tabs().length === 2 && window.__wsk.state()?.doc?.origin?.endsWith('mixed-0.wireskein')), 'tabs: a recording opened is in front at once');
  await S(() => window.__wsk.openUrl('files/examples/mixed-1.wireskein'));
  const named = await S(() => window.__wsk.tabs().length === 3 && window.__wsk.tabNames().filter((n) => n === 'kept name').length === 2);
  const namesNow = named || (await S(() => JSON.stringify({ names: window.__wsk.tabNames(), kept: localStorage.getItem('wireskein.tabNames'), origin: window.__wsk.state()?.doc?.origin })));
  check(named, `tabs: the recording opened again gets its tab's name${named ? '' : ` (${namesNow})`}`);
  check((wasmFetches.get('tables') ?? 0) <= 1, `tabs: the wasm fetched once for three tabs and their workers (${wasmFetches.get('tables') ?? 0})`);
  // a tab opened in a new window: the app with its recording's URL, the recording read there, the tab let go here
  const n0 = await S(() => window.__wsk.tabs().length);
  const kw = await S(() => window.__wsk.activeTab());
  const opened = new Promise((res) => browser.once('targetcreated', res));
  await until(() => S((key) => !!document.querySelector(`button[data-tab-window="${key}"]`), kw));
  await S((key) => document.querySelector(`button[data-tab-window="${key}"]`).click(), kw);
  const target = await Promise.race([opened, new Promise((r) => setTimeout(() => r(null), 15000))]);
  const p2 = target && (await target.page());
  check(!!p2, 'tabs: a new window opened');
  if (p2) {
    check(await until(() => p2.evaluate(() => !!window.__wsk?.state()?.doc), 30000), 'tabs: the new window read the recording');
    check(p2.url().includes('file=') && p2.url().includes('mixed-'), `tabs: the new window's URL (${p2.url()})`);
    await p2.close();
  }
  check(await until(() => S((n) => window.__wsk.tabs().length === n - 1, n0)), 'tabs: the tab opened elsewhere let go here');
  fs.rmSync(dl, { recursive: true, force: true });
  if (shots) await page.screenshot({ path: path.join(shots, 'smoke-tables.png') });
  await page.close();
});

// 3d'. automated actions (crates/wireskein-view automation.rs): a rule made in the automation panel's form (a limit's
// failures, a marker at each, once), acting on the failures of a limit set after it; turned off by its times; kept in
// this browser's storage and given to the page opened again
await section('3d', async () => {
  const page = await open('?file=files/examples/mixed-1.wireskein&gpu=webgl2&lang=en', 'auto');
  const S = (f, ...a) => page.evaluate(f, ...a);
  const field = (sel, value, ev = 'input') =>
    S(
      ([sel, value, ev]) => {
        const s = document.querySelector(sel);
        if (!s) return false;
        s.value = value;
        s.dispatchEvent(new Event(ev, { bubbles: true }));
        return true;
      },
      [sel, value, ev],
    );
  await S(() => localStorage.removeItem('wireskein.auto_rules'));
  await S(() => window.__wsk.showPanel('auto'));
  await until(() => S(() => window.__wsk.state()?.tools?.auto?.events?.length === 3));
  await until(() => field('input[data-auto-name]', 'limits'));
  await until(() => field('select[data-auto-event]', 'limit_fail', 'change'));
  await until(() => field('input[data-auto-times]', '1'));
  // a count that is not one from 1: refused in the form
  await until(() => field('input[data-auto-every]', '0'));
  await S(() => document.querySelector('button[data-auto-add-action]').click());
  check(await until(() => S(() => !!document.querySelector('[data-auto-action="0"]'))), 'auto: the mark added to the form');
  // a sound and a notice too; the notices by the browser too (its Notification stood in for: granted)
  await until(() => field('select[data-auto-kind]', 'sound', 'change'));
  await S(() => document.querySelector('button[data-auto-add-action]').click());
  await until(() => field('select[data-auto-kind]', 'notify', 'change'));
  await S(() => document.querySelector('button[data-auto-add-action]').click());
  check(await until(() => S(() => !!document.querySelector('[data-auto-action="2"]'))), 'auto: the sound and the notice added to the form');
  await S(() => {
    window.__notes = [];
    window.Notification = class {
      static permission = 'default';
      static async requestPermission() {
        window.Notification.permission = 'granted';
        return 'granted';
      }
      constructor(title, o) {
        window.__notes.push(`${title}: ${o.body}`);
      }
    };
  });
  await S(() => document.querySelector('input[data-auto-browser]').click());
  check(await until(() => S(() => document.querySelector('input[data-auto-browser]').checked)), 'auto: the browser notices on, once allowed');
  const beeps0 = await S(() => window.__wsk.beeps());
  await S(() => document.querySelector('button[data-auto-submit]').click());
  check(await until(() => S(() => !!document.querySelector('[data-auto-said]'))), 'auto: a count of 0 refused');
  await until(() => field('input[data-auto-every]', ''));
  await S(() => document.querySelector('button[data-auto-submit]').click());
  const rule = await until(() => S(() => window.__wsk.state()?.tools?.auto?.rules?.[0]?.rule));
  check(rule?.on === 'limit_fail' && rule?.times === 1 && rule?.then?.[0] === 'mark', `auto: the rule added (${JSON.stringify(rule)})`);
  // a limit every period fails (at most 1 ns), over the whole part: a marker at each failure (at most 100)
  const markers0 = await S(() => window.__wsk.state().markers?.length ?? 0);
  const line0 = await S(() => window.__wsk.state().doc.lines[0]);
  await S(() => window.__wsk.cmd({ Measure: { On: true } }));
  await S(() => window.__wsk.cmd({ Measure: { Scope: 'Whole' } }));
  await S((n) => window.__wsk.cmd({ Measure: { LimitText: { line: n, quantity: 'period', min: '', max: '1ns' } } }), line0);
  const fired = await until(() => S(() => window.__wsk.state()?.tools?.auto?.rules?.[0]?.state?.fired));
  check(fired === 1, `auto: the rule acted on the failures (${fired})`);
  check(await until(() => S((b) => window.__wsk.beeps() === b + 1, beeps0)), 'auto: its sound played');
  const notes = await until(() => S(() => window.__notes.length && window.__notes));
  check(notes?.length === 1 && notes[0].startsWith('WireSkein: '), `auto: its notice by the browser (${JSON.stringify(notes)})`);
  const fails = await S(() => window.__wsk.state()?.tools?.measures?.view?.fails_total);
  const markers = await until(() => S((m0) => (window.__wsk.state().markers?.length ?? 0) > m0 && window.__wsk.state().markers.length, markers0));
  check(markers - markers0 === Math.min(fails, 100), `auto: a marker at each failure (${markers - markers0} of ${fails})`);
  check(await until(() => S(() => window.__wsk.state()?.tools?.auto?.rules?.[0]?.rule?.enabled === false)), 'auto: off after its times');
  check(await until(() => S(() => /Done 1\/1/.test(document.querySelector('[data-rule-fired="0"]')?.textContent ?? ''))), 'auto: its count in the table');
  const kept = await until(() => S(() => JSON.parse(localStorage.getItem('wireskein.auto_rules') ?? '[]')[0]));
  check(kept?.name === 'limits' && kept?.enabled === false, `auto: kept in this browser (${JSON.stringify(kept)})`);
  // a rule of a tab behind: its notice taken at once, said with the tab's name (gui study §18.137)
  await S(() => window.__wsk.newTab());
  check(await until(() => S(() => window.__wsk.tabs().length === 2 && window.__wsk.tabs()[0] !== window.__wsk.activeTab())), 'auto: the recording\'s tab behind a new one');
  await S(() =>
    window.wireskein.command(
      { Auto: { Add: { name: 'behind', on: 'analysis_end', at_least: null, every: null, times: 1, when: null, then: [{ notify: 'behind {count}' }], enabled: true } } },
      { tab: 0 },
    ),
  );
  await S(() => window.wireskein.command({ Analyze: { hints: {} } }, { tab: 0 }));
  // its name: the recording's title, or the name kept for the recording (a section before named it)
  const name0 = (await S(() => window.wireskein.tabs()))[0].title;
  const behind = await until(() => S(() => window.__notes.find((n) => n.includes('behind ')) ?? null));
  check((behind ?? '').startsWith(`WireSkein: ${name0}: behind `), `auto: a tab behind's notice with its name (${behind})`);
  const said = await until(() => S((n) => (window.__wsk.notice() ?? '').startsWith(`${n}: behind `) && window.__wsk.notice(), name0));
  check(!!said, `auto: in the status line too (${said})`);
  check(await S(() => window.__wsk.tabs()[0] !== window.__wsk.activeTab()), 'auto: the tab left behind');
  // the page opened again (a new one: the markers the rule added are unsaved, and this one would ask before it
  // goes): the rule given back from the storage
  await page.close();
  const again = await open('?file=files/examples/mixed-1.wireskein&gpu=webgl2&lang=en', 'auto-again');
  const A = (f, ...a) => again.evaluate(f, ...a);
  const back = await until(() => A(() => window.__wsk.state()?.tools?.auto?.rules?.[0]?.rule?.name));
  check(back === 'limits', `auto: given back when the page opens again (${back})`);
  await A(() => window.__wsk.cmd({ Auto: { Remove: 0 } }));
  check(await until(() => A(() => localStorage.getItem('wireskein.auto_rules') === null)), 'auto: taken away, not kept');
  await again.close();
});

// 3e. scripts in the page (`window.wireskein`, the desktop's automation API without a network): the core's answers,
// a command waiting for its jobs, the events, a picture of the view as PNG; device packs chosen in the browser
await section('3e', async () => {
  const page = await open('?file=files/examples/mixed-1.wireskein&gpu=webgl2&lang=en', 'script');
  const S = (f, ...a) => page.evaluate(f, ...a);
  check(await until(() => S(() => !!window.wireskein)), 'script: window.wireskein');
  const info = await S(() => window.wireskein.info());
  check(info.app === 'wireskein-web' && info.api === 1 && info.tabs === 1, `script: info (${JSON.stringify(info)})`);
  const st = await S(() => window.wireskein.request('GET', '/api/state'));
  check(st.status === 200 && st.body.recording?.title === 'mixed-1.wireskein', 'script: the state as the API gives it');
  const nClaims = await until(() => S(() => window.wireskein.claims().then((c) => c.claims.length)));
  check(nClaims > 0, `script: the claims (${nClaims})`);
  check((await S(() => window.wireskein.request('GET', '/api/nothing'))).status === 404, 'script: an unknown path is 404');
  // the events: a marker told as it comes, and by a long poll
  await S(() => {
    window.__seen = [];
    window.wireskein.on('*', (e) => window.__seen.push(e.kind));
  });
  await S(() => window.wireskein.command({ AddMarker: { t: 1000, name: 'from a script' } }));
  check(await until(() => S(() => window.__seen.includes('marker'))), 'script: the marker told as an event');
  const ev = await S(() => window.wireskein.events({ since: 0, kinds: ['marker'], timeout: 5 }));
  check(ev.events.length === 1 && ev.events[0].name === 'from a script' && ev.next >= ev.events[0].id, 'script: the marker by a long poll');
  // the header's undo names the edit; clicked, the marker gone, the redo names it, clicked, back
  // (the state waited for: the event comes before the page's copy of the state has the marker)
  await until(() => S(() => window.__wsk.state().markers.some((m) => m.name === 'from a script')), 4000);
  const nm = await S(() => window.__wsk.state().markers.length);
  // (in the Edit menu)
  const inEdit = async (sel) => {
    await openMenu(page, 'menu.edit');
    return until(() => S((q) => document.querySelector(`${q}:not([disabled]) .grow`)?.textContent?.trim(), sel));
  };
  const undoText = await inEdit('button[data-undo]');
  check(/: /.test(undoText ?? ''), `undo: the menu names the edit (${undoText})`);
  await S(() => document.querySelector('button[data-undo]').click());
  check(await until(() => S((n) => window.__wsk.state().markers.length === n - 1, nm)), 'undo: the menu undid the marker');
  const redoText = await inEdit('button[data-redo]');
  check(redoText === undoText.replace(/^[^:]*/, (v) => (v === 'Undo' ? 'Redo' : 'やり直す')), `undo: the redo names it (${redoText})`);
  await S(() => document.querySelector('button[data-redo]').click());
  check(await until(() => S((n) => window.__wsk.state().markers.length === n, nm)), 'undo: the menu did it again');
  // a note undone: a withdrawal written at the browser's time (notes are never removed), the note struck through
  await S(() => window.wireskein.command({ AddNoteAt: { text: 'undone note', time: '2026-12-10T10:00:00+09:00' } }));
  await inEdit('button[data-undo]');
  check(await until(() => S(() => /Add a note|メモの追加/.test(document.querySelector('button[data-undo]')?.textContent ?? ''))), 'undo: the menu names the note');
  await S(() => document.querySelector('button[data-undo]').click());
  check(
    await until(() => S(() => window.__wsk.state().doc.notes.some((n) => n.text === 'undone note' && n.withdrawn))),
    `undo: the note withdrawn, not removed (${JSON.stringify(await S(() => window.__wsk.state().doc.notes))})`,
  );
  await S(() => window.__wsk.showPanel('info'));
  check(await until(() => S(() => [...document.querySelectorAll('s[data-withdrawn]')].some((e) => e.textContent === 'undone note'))), 'undo: the withdrawn note struck through');
  // a command that waits for its jobs: what they made with it
  const ex = await S(() => window.wireskein.command('ExportAnalysis', { wait: true }));
  check(ex.ok && ex.deliveries?.[0]?.kind === 'text' && ex.deliveries[0].name.endsWith('.analysis.json'), 'script: the analysis exported, waited for');
  // a picture: a range and a size, the user's views as they were
  const views = await S(() => JSON.stringify(window.__wsk.state().views));
  const pic = await S(async () => {
    const b = await window.wireskein.screenshot({ from: '0', to: '2ms', width: 800, height: 300, scale: 1 });
    const im = await createImageBitmap(b);
    const c = document.createElement('canvas');
    c.width = im.width;
    c.height = im.height;
    const x = c.getContext('2d');
    x.drawImage(im, 0, 0);
    const d = x.getImageData(0, 0, c.width, c.height).data;
    const seen = new Set();
    for (let i = 0; i < d.length; i += 4 * 31) seen.add((d[i] << 16) | (d[i + 1] << 8) | d[i + 2]);
    return { type: b.type, w: im.width, h: im.height, colours: seen.size };
  });
  check(pic.type === 'image/png' && pic.w === 800 && pic.h === 300 && pic.colours > 4, `script: a picture of the view (${JSON.stringify(pic)})`);
  check((await S(() => JSON.stringify(window.__wsk.state().views))) === views, 'script: the views as they were');
  const bad = await S(() => window.wireskein.request('GET', '/api/screenshot?view=99'));
  check(bad.status === 409, 'script: no such view');
  // a range analyzed alone (the selection's, from the analysis panel; the worker reads it), then all of the part
  await S(() => window.__wsk.showPanel('analysis'));
  await S(() => window.wireskein.command({ SelectRange: { t0: 0, t1: 2000 } }));
  check(!!(await until(() => S(() => document.querySelector('button[data-analyze-selection]') && !document.querySelector('button[data-analyze-selection]').disabled))), 'range: the selection by a script shown');
  await S(() => document.querySelector('button[data-analyze-selection]').click());
  const ar = await until(() => S(() => window.__wsk.state()?.analysis_range));
  check(ar?.t0 === 0 && ar?.t1 === 2000, `range: the selection analyzed alone (${JSON.stringify(ar)})`);
  await S(() => document.querySelector('button[data-analyze-whole]').click());
  check(await until(() => S(() => window.__wsk.state()?.analysis_range === null)), 'range: all of the part again');
  check(!!(await until(() => S((n) => (window.__wsk.state()?.claims?.claims?.length ?? 0) === n, nClaims))), 'range: the claims as before');
  // device packs chosen in the browser: read by the analysis, kept for the next time
  const dir = tempDir('wsk-defs-');
  const sht = fs.readFileSync(path.join(here, '..', '..', 'src', 'wireskein', 'decl', 'devices', 'i2c', 'sensirion', 'sht30.toml'), 'utf8');
  fs.writeFileSync(path.join(dir, 'acme30.toml'), sht.replace('"SHT30"', '"ACME30"'));
  await S(() => document.querySelector('.top [data-open-settings]').click());
  await until(() => S(() => (document.querySelector('.settings [data-page="analysis"]')?.click(), !!document.querySelector('button[data-def-files]'))));
  const [chooser] = await Promise.all([page.waitForFileChooser(), S(() => document.querySelector('button[data-def-files]').click())]);
  await chooser.accept([path.join(dir, 'acme30.toml')]);
  check(
    await until(() => S(() => window.__wsk.state()?.definitions?.[0]?.packs?.[0] === 'i2c/acme30.toml')),
    'defs: a device pack chosen is read',
  );
  check(await S(() => (localStorage.getItem('wireskein.definitions') ?? '').includes('ACME30')), 'defs: kept in the browser');
  check(await until(() => S(() => !!document.querySelector('[data-definition="acme30.toml"]'))), 'defs: shown in the panel');
  await S(() => document.querySelector('[data-definition="acme30.toml"] button').click());
  check(await until(() => S(() => window.__wsk.state()?.definitions?.length === 0 && !localStorage.getItem('wireskein.definitions'))), 'defs: removed');
  fs.rmSync(dir, { recursive: true, force: true });
  // a directory's protocol table and marker dialect (as chosen in the browser): run here, each with its outcome
  const exampleText = (f) => fs.readFileSync(path.join(here, '..', '..', 'examples', f), 'utf8');
  const dialect = [
    'format = "wireskein-marker-dialect/1"',
    '[dialect]',
    'name = "my.cases"',
    'levels = ["case"]',
    '[[marker]]',
    "pattern = '^CASE (?P<name>.+)$'",
    'action = "point"',
    'level = "case"',
  ].join('\n');
  await S(
    (link, dialect) =>
      window.__wsk.cmd({
        SetDefinitionFiles: [{ name: 'examples', files: [{ path: 'protocols/demo_link.toml', text: link }, { path: 'markers/cases.toml', text: dialect }] }],
      }),
    exampleText('protocols/demo_link.toml'),
    dialect,
  );
  check(
    await until(() =>
      S(() => {
        const t = window.__wsk.state()?.definitions?.[0]?.tables ?? [];
        return (
          t.length === 2 &&
          t.every((r) => r.lines.length >= 2 && !r.lines.some((x) => x.tone === 'fail') && r.lines[1].text !== 'not analysed with it yet') &&
          !!document.querySelector('[data-definition-table="markers/cases.toml"]')
        );
      }),
    ),
    "defs: a directory's protocol table and marker dialect run here, each with its outcome",
  );
  await S(() => window.__wsk.cmd({ SetDefinitionFiles: [] }));
  await S(() => window.__wsk.showPanel('analysis'));
  check(await until(() => S(() => window.__wsk.state()?.definitions?.length === 0)), 'defs: let go');
  // the marker segments (§18.151): the block with the stream's choices (the recording's UART data lines, WireSkein's
  // heading); a line chosen from the list goes to the core (the part read again with it), none found here; the
  // stream let go; a segment that is not there: the analysis says so, then all of the part again
  check(
    await until(() => S(() => !!document.querySelector('[data-marker-segments] select[data-marker-line]') && window.__wsk.state()?.marker_segments?.dialects?.[0] === 'heading')),
    'segments: the marker stream offered (heading among the dialects)',
  );
  // (this recording has no UART: no line to offer; the dialect chosen from its list)
  const segLines = await S(() => window.__wsk.state().marker_segments.lines);
  check(Array.isArray(segLines), `segments: the UART lines a stream may be on (${JSON.stringify(segLines)})`);
  await S(() => {
    const el = document.querySelector('select[data-marker-dialect]');
    el.value = 'heading';
    el.dispatchEvent(new Event('change', { bubbles: true }));
  });
  check(
    await until(() => S(() => window.__wsk.state()?.marker_segments?.stream?.dialect === 'heading' && !window.__wsk.state().busy && !!document.querySelector('[data-marker-none]'))),
    'segments: a dialect chosen, no marker stream read with it here',
  );
  check(await S(() => document.querySelector('button[data-segments-export]').disabled), 'segments: nothing to write out');
  await S(() => window.__wsk.cmd({ AnalyzeSegment: 'nope' }));
  check(
    await until(() => S(() => /no segment matches|no marker stream/.test(window.__wsk.state()?.claims?.error ?? '') && window.__wsk.state()?.marker_segments?.asked === 'nope')),
    `segments: one not there said (${await S(() => window.__wsk.state()?.claims?.error)})`,
  );
  await S(() => document.querySelector('button[data-segment-whole]').click());
  await S(() => window.__wsk.cmd({ SetMarkerStream: null }));
  check(
    await until(() => S((n) => !window.__wsk.state()?.marker_segments?.asked && !window.__wsk.state()?.claims?.error && (window.__wsk.state()?.claims?.claims?.length ?? 0) === n, nClaims)),
    'segments: all of the part again, the stream let go',
  );
  // definitions written here ("Written here", a tool under the waveform): a template applied, kept in the browser and
  // listed with what it is; one refused keeps the fields and says why; a protocol table run here
  const typed = (sel, v) =>
    S((sel, v) => {
      const el = document.querySelector(sel);
      el.value = v;
      el.dispatchEvent(new Event('input', { bubbles: true }));
    }, sel, v);
  await S(() => window.__wsk.showPanel('drafts'));
  await until(() => S(() => !!document.querySelector('button[data-draft-template="ui.draft_device"]')));
  await S(() => document.querySelector('button[data-draft-template="ui.draft_device"]').click());
  check(await until(() => S(() => document.querySelector('input[data-draft-path]').value === 'devices/i2c/my/sensor.toml')), 'drafts: a template in the fields');
  await S(() => document.querySelector('button[data-draft-apply]').click());
  check(
    await until(() => S(() => (window.__wsk.state()?.drafts?.[0]?.lines ?? []).some((l) => l.text === 'Device pack MySensor (i2c)'))),
    'drafts: a device pack kept and listed',
  );
  check(await S(() => (localStorage.getItem('wireskein.drafts') ?? '').includes('MySensor')), 'drafts: kept in the browser');
  await typed('input[data-draft-path]', 'sensor.toml');
  await S(() => document.querySelector('button[data-draft-apply]').click());
  const why = await until(() => S(() => document.querySelector('[data-draft-error]')?.textContent));
  check(why?.includes('holds devices/') && (await S(() => window.__wsk.state().drafts.length)) === 1, `drafts: one refused says why (${why})`);
  await S(() => document.querySelector('button[data-draft-template="ui.draft_frame"]').click());
  await until(() => S(() => document.querySelector('input[data-draft-path]').value === 'protocols/link.toml'));
  await S(() => document.querySelector('button[data-draft-apply]').click());
  check(
    await until(() =>
      S(() => {
        const l = window.__wsk.state()?.drafts?.[1]?.lines ?? [];
        return l.length >= 2 && !l.some((x) => x.tone === 'fail') && l[1].text !== 'not analysed with it yet';
      }),
    ),
    'drafts: a protocol table run here (by the core, as in the desktop app)',
  );
  check(!(await S(() => document.querySelector('[data-draft-error]'))), 'drafts: the refusal gone once one is kept');
  await S(() => document.querySelector('[data-draft="protocols/link.toml"] button[title]').click());
  await S(() => document.querySelector('[data-draft="devices/i2c/my/sensor.toml"] button[title]').click());
  check(await until(() => S(() => window.__wsk.state()?.drafts?.length === 0 && !localStorage.getItem('wireskein.drafts'))), 'drafts: removed');
  // the text coloured as TOML and what may be written at the cursor (the core's draft_text), one chosen put in
  await typed('input[data-draft-path]', 'protocols/x.toml');
  await S(() => {
    const ta = document.querySelector('textarea[data-draft-text]');
    ta.focus();
    ta.value = 'fo';
    ta.dispatchEvent(new Event('input', { bubbles: true }));
    ta.setSelectionRange(2, 2);
    ta.dispatchEvent(new KeyboardEvent('keyup', { key: 'o', bubbles: true }));
  });
  const keyNamed = (name) => S((name) => [...document.querySelectorAll('[data-draft-complete] button')].some((b) => b.textContent === name), name);
  check(await until(() => keyNamed('format')), 'drafts: the keys that may be written at the cursor');
  await S(() => [...document.querySelectorAll('[data-draft-complete] button')].find((b) => b.textContent === 'format').click());
  check(await until(() => S(() => document.querySelector('textarea[data-draft-text]').value === 'format = ')), 'drafts: one chosen put in');
  check(await until(() => keyNamed('"wireskein-protocol/1"')), "drafts: then the values of its key");
  check(await until(() => S(() => document.querySelector('.draft-hl .tk-key')?.textContent === 'format')), 'drafts: the text coloured');
  // with the keys alone (draft_text::Pick): Ctrl+Space opens the list with the first picked, down twice and Enter put
  // the third in; Esc closes it
  await S(() => {
    const ta = document.querySelector('textarea[data-draft-text]');
    ta.focus();
    ta.value = '';
    ta.dispatchEvent(new Event('input', { bubbles: true }));
    ta.setSelectionRange(0, 0);
    ta.dispatchEvent(new KeyboardEvent('keyup', { key: 'Backspace', bubbles: true }));
  });
  const listed = () => S(() => [...document.querySelectorAll('[data-draft-complete] button')].map((b) => b.textContent));
  check(await until(async () => (await listed()).length > 3), 'drafts: the keys at the top listed');
  const names = await listed();
  const key = (k, o = {}) =>
    S(
      ([k, o]) =>
        document
          .querySelector('textarea[data-draft-text]')
          .dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true, ...o })),
      [k, o],
    );
  const picked = () => S(() => document.querySelector('[data-draft-complete] button.on')?.textContent ?? null);
  await key(' ', { ctrlKey: true });
  check(await until(async () => (await picked()) === names[0]), 'drafts: Ctrl+Space opens the list, the first picked');
  await key('ArrowDown');
  await key('ArrowDown');
  check(await until(async () => (await picked()) === names[2]), 'drafts: the arrows pick');
  await key('Enter');
  check(
    await until(() => S((n) => document.querySelector('textarea[data-draft-text]').value === `${n} = `, names[2])),
    'drafts: Enter puts the one picked in',
  );
  check((await picked()) === null, 'drafts: the list closed after it');
  await page.close();
});

// 3z. ranges and markers by what is wanted (docs/design.md §6.1): a cut in place undone (F), markers in the table
// below (B), the view narrowed to a marker's stretch and back with the recording as it is, said in words on the line
// of results (A, C), a marker hidden and shown, a range in a tab of its own (E), saved under another name (D)
await section('3z', async () => {
  // (a recording of a file: a made-up one has no lines to cut a range from)
  const page = await open('?file=files/examples/mixed-1.wireskein&gpu=webgl2&lang=en', 'ranges');
  check(await until(async () => (await colours(page)) > 4), 'ranges: the waveform is drawn');
  const S = (f, ...a) => page.evaluate(f, ...a);
  const n = await S(() => window.__wsk.state().doc.n_ticks);
  const [a, b] = [Math.round(n * 0.3), Math.round(n * 0.6)];
  // F. a cut in place, then undone: the recording as it was (nothing unsaved yet: no question); what is read of the
  // cut is the cut's, not the whole recording's (its engine is given the cut)
  const bitsRead = () => S(() => (window.__wsk.state()?.busy ? null : (window.__wsk.state()?.claims?.claims ?? []).reduce((sum, c) => sum + (c.reads?.n ?? 0), 0)));
  const whole = await until(bitsRead);
  await S((a, b) => window.__wsk.cmd({ SelectRange: { t0: a, t1: b } }), a, b);
  await S(() => window.__wsk.cmd('CropToRange'));
  check(await until(() => S((len) => window.__wsk.state()?.doc?.n_ticks === len, b - a)), 'ranges: cut in place to the selection');
  const cut = await until(async () => { const k = await bitsRead(); return k !== null && k !== whole && { k }; });
  check(whole > 0 && cut && cut.k < whole, `ranges: the cut is read by itself (${whole} bits read of the whole, ${JSON.stringify(cut)} of the cut)`);
  check(!!(await S(() => window.__wsk.state()?.edits?.undo)), 'ranges: the cut can be undone');
  await S(() => window.__wsk.cmd('Undo'));
  check(await until(() => S((n) => window.__wsk.state()?.doc?.n_ticks === n, n)), 'ranges: undone, the whole recording back');
  // B. two markers, listed in the table below with their time and length
  await S((a, b) => window.__wsk.cmd({ AddMarker: { t: a, name: 'first' } }).then(() => window.__wsk.cmd({ AddMarker: { t: b, name: 'second' } })), a, b);
  await S(() => window.__wsk.showPanel('markers'));
  check(await until(() => S(() => document.querySelectorAll('[data-markers-table] tr[data-marker-row]').length === 2)), 'ranges: the markers in the table');
  check(await S(() => document.querySelector('[data-markers-help]')?.getAttribute('aria-expanded') === 'false'), 'ranges: how markers are used is behind a button (no lines of words over the table)');
  const first = await S(() => window.__wsk.state().markers.find((m) => m.name === 'first'));
  check(first && first.t === a && first.end === b && !first.span && first.length, `ranges: a point's stretch reaches to the next marker (${JSON.stringify(first)})`);
  // A / C. the row's "Narrow": the view, the overview and the lists of that stretch only; the recording as it is
  await S((id) => document.querySelector(`tr[data-marker-row="${id}"] [data-marker-act="narrow"]`).click(), first.id);
  check(await until(() => S((a, b) => window.__wsk.state()?.shown?.t0 === a && window.__wsk.state()?.shown?.t1 === b, a, b)), 'ranges: narrowed to the marker\'s stretch');
  check((await S(() => window.__wsk.state().doc.n_ticks)) === n, 'ranges: the recording as it is');
  const said = await until(() => S(() => document.querySelector('[data-line-note="shown"] .rl-note-text')?.textContent));
  check(/^Showing .* of /.test(said ?? ''), `ranges: the line of results says so in words (${said})`);
  check(await S(() => [...document.querySelectorAll('.wave .bar select option')].some((o) => o.value === '"Shown"')), 'ranges: time from the start of the range offered');
  // the way back on the line
  await S(() => document.querySelector('[data-note-action="shown"]').click());
  check(await until(() => S(() => window.__wsk.state()?.shown === null && !document.querySelector('[data-line-note="shown"]'))), 'ranges: back to the whole recording');
  // B. a marker hidden (not removed), said with its count, and shown again from the line
  await S((id) => document.querySelector(`tr[data-marker-row="${id}"] [data-marker-act="hide"]`).click(), first.id);
  check(await until(() => S(() => window.__wsk.state()?.markers_hidden?.n === 1 && window.__wsk.state().markers.length === 2)), 'ranges: a marker hidden, not removed');
  check(await until(() => S(() => /1/.test(document.querySelector('[data-line-note="hidden"] .rl-note-text')?.textContent ?? ''))), 'ranges: the line says a marker is hidden');
  await S(() => document.querySelector('[data-note-action="hidden"]').click());
  check(await until(() => S(() => window.__wsk.state()?.markers_hidden?.n === 0)), 'ranges: shown again from the line');
  // E. the stretch in a tab of its own; the tab it came from as it was
  const tab0 = await S(() => window.__wsk.activeTab());
  await S((id) => document.querySelector(`tr[data-marker-row="${id}"] [data-marker-act="tab"]`).click(), first.id);
  check(await until(() => S(() => window.__wsk.tabs().length === 2)), 'ranges: a new tab');
  check(await until(() => S((len) => window.__wsk.state()?.doc?.n_ticks === len, b - a)), 'ranges: the new tab holds the range only');
  await S((k) => window.__wsk.switchTab(k), tab0);
  check(await until(() => S((n) => window.__wsk.state()?.doc?.n_ticks === n && window.__wsk.state().markers.length === 2, n)), 'ranges: the first tab as it was');
  // D. the stretch saved under another name: a WireSkein file downloaded, the recording as it is
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'wsk-ranges-'));
  const cdp = await page.createCDPSession();
  await cdp.send('Browser.setDownloadBehavior', { behavior: 'allow', downloadPath: dir });
  await S((id) => document.querySelector(`tr[data-marker-row="${id}"] [data-marker-act="save"]`).click(), first.id);
  const got = await until(() => fs.readdirSync(dir).find((f) => f.endsWith('.wireskein')));
  check(!!got, `ranges: the stretch downloaded as a file (${got})`);
  check((await S(() => window.__wsk.state().doc.n_ticks)) === n, 'ranges: saving a range leaves the recording as it is');
  // the view narrowed while the recording is read again and an analysis to keep is worked out: the older reading is
  // stopped with its worker, the file still comes
  for (const c of [{ AnalyzeRange: { range: null } }, 'ExportAnalysis', { Narrow: { Ticks: [a, b] } }]) await S((c) => window.__wsk.cmd(c), c);
  check(await until(() => S(() => !!window.__wsk.state()?.shown && !window.__wsk.state().busy)), 'ranges: narrowed while the recording is read, and the work ends');
  const kept = await until(() => fs.readdirSync(dir).find((f) => f.endsWith('.analysis.json')));
  check(!!kept, `ranges: the analysis asked for before it still comes (${kept})`);
  fs.rmSync(dir, { recursive: true, force: true });
  if (shots) await page.screenshot({ path: path.join(shots, 'smoke-ranges.png') });
  await page.close();
});

// 3y. a link to a recording that is not there: said with its name, on the start screen, the server's page not opened; a
// new tab's language
await section('3y', async () => {
  const page = await open('?file=files/examples/not-there.wireskein&gpu=webgl2&lang=en', 'missing', null, false);
  const said = await until(() => page.evaluate(() => document.querySelector('[data-start-error]')?.textContent));
  check(/^not-there\.wireskein is not there \(.* answered 404\)$/.test(said ?? ''), `missing: a link to no recording says so (${said})`);
  check(await page.evaluate(() => !window.__wsk.state()?.doc), 'missing: nothing opened');
  // (a command that goes well takes the status bar's line away in time, not this one: the page gives some as it starts)
  await page.evaluate(() => window.__wsk.cmd({ Screen: { Fold: true } }));
  await until(() => page.evaluate(() => !document.querySelector('footer .message .err')));
  const still = await page.evaluate(() => document.querySelector('[data-start-error]')?.textContent);
  check(!!said && still === said, `missing: it stays on the start screen after another command (${still})`);
  // the language of a new tab: the browser's where none was chosen, the one chosen since then
  for (const [cmd, lang] of [[{ SetLocale: ['ja-JP', 'en'] }, 'ja'], [{ SetLang: 'en' }, 'en']]) {
    await page.evaluate((c) => window.__wsk.cmd(c).then(() => window.__wsk.newTab()), cmd);
    const got = await until(() => page.evaluate((l) => window.__wsk.state()?.lang === l && l, lang));
    check(got === lang, `tabs: a new tab in the page's language (${Object.keys(cmd)[0]}: ${got || (await page.evaluate(() => window.__wsk.state()?.lang))})`);
  }
  check(await until(() => page.evaluate(() => !!document.querySelector('[data-start]') && !document.querySelector('[data-start-error]'))), 'missing: not said in another tab');
  // a file dropped that is no recording, and one cut short: named, with why, in the page's language
  const drop = (files) => page.evaluate((files) => {
    const dataTransfer = new DataTransfer();
    for (const [name, bytes] of files) dataTransfer.items.add(new File([bytes], name));
    window.dispatchEvent(new DragEvent('drop', { dataTransfer, bubbles: true, cancelable: true }));
  }, files);
  for (const [lang, name, bytes, want] of [
    ['en', 'notes.txt', 'hello', /^notes\.txt could not be opened: it is not a recording/],
    ['ja', 'cut.sr', 'PK\x03\x04', /^cut\.sr を開けませんでした。ファイルが壊れているか、途中で切れています/],
  ]) {
    await page.evaluate((l) => window.__wsk.cmd({ SetLang: l }), lang);
    await drop([[name, bytes]]);
    const why = await until(() => page.evaluate((n) => ((t) => t?.startsWith(n) && t)(document.querySelector('[data-start-error]')?.textContent), name));
    check(want.test(why || ''), `missing: a file that is no recording says why (${lang}: ${why || (await page.evaluate(() => document.querySelector('[data-start-error]')?.textContent))})`);
  }
  // two that do not open: both named, a line each
  await drop([['notes.txt', 'hello'], ['cut.sr', 'PK\x03\x04']]);
  const both = await until(() => page.evaluate(() => ((t) => /notes\.txt[^]*\n[^]*cut\.sr/.test(t) && t)(document.querySelector('[data-start-error]')?.textContent)));
  check(!!both, `missing: two files that do not open are both named (${await page.evaluate(() => document.querySelector('[data-start-error]')?.textContent)})`);
  // several dropped at once: each in a tab of its own, one between them that does not open still named
  const had = await page.evaluate(() => window.__wsk.tabs().length);
  const rows = 'Time [s],A,B\n0,0,1\n0.001,1,1\n0.002,0,0\n';
  await drop([['one.csv', rows], ['notes.txt', 'hello'], ['two.csv', rows]]);
  const names = await until(() => page.evaluate((n) => ((x) => x.length > n && x.filter((t) => /one|two/.test(t)).length === 2 && x)([...document.querySelectorAll('[role=tab]')].map((x) => x.textContent)), had));
  check(!!names, `missing: two files dropped open in two tabs (${names || (await page.evaluate(() => [...document.querySelectorAll('[role=tab]')].map((x) => x.textContent)))})`);
  const left = await until(() => page.evaluate(() => ((t) => /notes\.txt/.test(t) && t)(document.querySelector('footer .message .err')?.textContent)));
  check(!!left, `missing: the one between them that did not open is named (${left})`);
  // (the screen's own commands for the files opened leave it there to be read)
  await page.evaluate(() => window.__wsk.cmd({ Screen: { Fold: false } }));
  await pause(500);
  check(await page.evaluate(() => /notes\.txt/.test(document.querySelector('footer .message .err')?.textContent ?? '')), 'missing: and it stays long enough to be read');
  // an oscilloscope's CSVs of one shot, a channel each: one recording
  const wave = (k) => 'Time,V\n' + Array.from({ length: 40 }, (_, i) => `${i / 1000},${(i >> k) & 1 ? 3.28 : 0.04}\n`).join('');
  await drop([['F0007CH2.CSV', wave(2)], ['F0007CH1.CSV', wave(1)]]);
  const shot = await until(() => page.evaluate(() => { const d = window.__wsk.state()?.doc; return d?.title === 'F0007.csv' && JSON.stringify(d.analog?.map((a) => a.name ?? a)); }));
  check(!!shot && /CH1.*CH2/.test(shot), `missing: two channels' files of one shot open as one recording (${shot})`);
  await page.close();
});

// 3x. files with their places (Chrome's file access, on files of the page's own store in place of the system's
// dialogs): one chosen is saved back to itself; changed by another tool, it is told, read again, and not written over
// unasked; a first save asks where, let go it is unsaved still, and the next goes back there
await section('3x', async () => {
  const page = await open('?gpu=webgl2&lang=en', 'places', null, false);
  const S = (f, ...a) => page.evaluate(f, ...a);
  await S(async () => {
    const root = await navigator.storage.getDirectory();
    const file = (n) => root.getFileHandle(n, { create: true });
    const put = async (n, bytes) => {
      const w = await (await file(n)).createWritable();
      await w.write(bytes);
      await w.close();
    };
    // every file asked for: the names chosen, or null (the dialog closed)
    const closed = () => Promise.reject(new DOMException('', 'AbortError'));
    // (a file taken just as the app puts what it saved in its place is there no longer: taken again)
    const read = async (n, tries = 5) => {
      try {
        return await (await (await file(n)).getFile()).text();
      } catch (e) {
        if (!tries || !['NotFoundError', 'NotReadableError'].includes(e.name)) throw e;
        await new Promise((r) => setTimeout(r, 50));
        return read(n, tries - 1);
      }
    };
    window.__files = { put, open: null, save: null, asked: 0, read };
    window.showOpenFilePicker = async () => (window.__files.open ? Promise.all(window.__files.open.map(file)) : closed());
    window.showSaveFilePicker = async () => (window.__files.asked++, window.__files.save ? file(window.__files.save) : closed());
    await put('kept.wireskein', await (await fetch('files/examples/mixed-1.wireskein')).arrayBuffer());
    await put('lines.csv', 'Time [s],A,B\n0,0,1\n0.001,1,1\n0.002,0,0\n');
  });
  const title = () => S(() => window.__wsk.state()?.doc?.title);
  const unsaved = () => S(() => !!window.__wsk.state()?.unsaved);
  const has = (n, text) => S(async (n, text) => (await window.__files.read(n)).includes(text), n, text);
  const run = (cmd) => S((c) => window.__wsk.cmd(c), cmd);
  const mark = async (t) => {
    await run({ AddMarker: { t, name: null } });
    await until(unsaved);
  };
  const ctrlS = async () => {
    await page.keyboard.down('Control');
    await page.keyboard.press('KeyS');
    await page.keyboard.up('Control');
  };
  const pick = async (names) => {
    await S((n) => { window.__files.open = n; document.querySelector('[data-start-open]')?.click(); }, names);
  };
  // the dialog closed: nothing; a file chosen: open
  await pick(null);
  check(await S(() => !document.querySelector('[data-start-error]')), 'places: the dialog closed, nothing said');
  await pick(['kept.wireskein']);
  check(await until(async () => (await title()) === 'kept.wireskein'), `places: a file chosen opens (${await title()})`);
  check(!(await has('kept.wireskein', 'markers/markers.json')), 'places: it has no marker yet');
  await mark(1000);
  await ctrlS();
  check(await until(() => has('kept.wireskein', 'markers/markers.json')), 'places: saved into the file itself');
  check(await until(async () => !(await unsaved()) && (await S(() => window.__wsk.notice() ?? '')).includes('kept.wireskein')), 'places: and said so');
  check(await S(() => window.__files.asked === 0), 'places: nothing asked');
  // changed by another tool: told; a save asks and writes nothing until answered
  const bar = () => S(() => !!document.querySelector('.disk-changed'));
  await S(async () => window.__files.put('kept.wireskein', await (await fetch('files/examples/mixed-0.wireskein')).arrayBuffer()));
  check(await until(bar, 10000), 'places: another tool\'s change told in a bar');
  await mark(2000);
  await ctrlS();
  const asked = () => S(() => !!document.querySelector('.modal.unsaved.changed'));
  check(await until(asked), 'places: a save over it asks');
  check(!(await has('kept.wireskein', 'markers/markers.json')), 'places: nothing written while asked');
  await S(() => document.querySelector('.modal.unsaved.changed [data-answer="overwrite"]').click());
  check(await until(() => has('kept.wireskein', 'markers/markers.json')), 'places: overwritten when told to');
  check(await until(async () => !(await bar())), 'places: the bar gone');
  // another format's: the first save asks where; let go, unsaved still; given a place, the next goes back there
  await run('Close');
  await until(() => S(() => !!document.querySelector('[data-start-open]')));
  await pick(['lines.csv']);
  check(await until(async () => (await title()) === 'lines.csv'), 'places: a CSV chosen');
  await mark(1);
  await ctrlS();
  check(await until(() => S(() => window.__files.asked === 1)), 'places: its first save asks where');
  check(await until(unsaved), 'places: the dialog closed, it is unsaved still');
  await S(() => { window.__files.save = 'mine.wireskein'; });
  await ctrlS();
  check(await until(async () => (await title()) === 'mine.wireskein'), `places: saved where the user says, under that name (${await title()})`);
  check(await has('mine.wireskein', 'markers/markers.json'), 'places: with its marker');
  await until(async () => !(await unsaved()));
  const size = () => S(async () => (await window.__files.read('mine.wireskein')).length);
  const was = await size();
  await mark(2);
  await ctrlS();
  check(await until(async () => (await size()) !== was && !(await unsaved())), 'places: the next save goes back there');
  check(await S(() => window.__files.asked === 2), 'places: without asking');
  check((await S(() => window.__files.read('lines.csv'))).startsWith('Time [s]'), 'places: the CSV as it was');
  // the recent files, each once, the last first; one pressed opens; the list let go
  await run('Close');
  const recent = () => S(() => [...document.querySelectorAll('[data-start-recent]')].map((x) => x.textContent).join(','));
  check(await until(async () => (await recent()) === 'mine.wireskein,lines.csv,kept.wireskein'), `places: the recent files (${await recent()})`);
  await S(() => document.querySelector('[data-start-recent="kept.wireskein"]').click());
  check(await until(async () => (await title()) === 'kept.wireskein'), `places: a recent file pressed opens (${await title()})`);
  await run('Close');
  check(await until(async () => (await recent()) === 'kept.wireskein,mine.wireskein,lines.csv'), `places: and is the first of them (${await recent()})`);
  await S(() => document.querySelector('[data-start-forget]').click());
  check(await until(async () => (await recent()) === ''), 'places: the list let go');
  await page.close();
});

// 3w. folders (Chrome's directory access, on the page's own store): a test run's opened, verified in the page with no
// server; two in two tabs, each its own; one without a run opens the recordings in it, one with none is said
await section('3w', async () => {
  const page = await open('?gpu=webgl2&lang=en', 'folders', null, false);
  const S = (f, ...a) => page.evaluate(f, ...a);
  await S(async () => {
    const root = await navigator.storage.getDirectory();
    const folder = async (name, files) => {
      const d = await root.getDirectoryHandle(name, { create: true });
      for (const [n, from] of Object.entries(files)) {
        const w = await (await d.getFileHandle(n, { create: true })).createWritable();
        await w.write(from.startsWith('files/') ? await (await fetch(from)).arrayBuffer() : from);
        await w.close();
      }
      return d;
    };
    const run = (n) => ({ 'run.json': `files/i2c_bench/${n}/run.json`, 'c0001.wireskein': `files/i2c_bench/${n}/c0001.wireskein` });
    const rows = 'Time [s],A,B\n0,0,1\n0.001,1,1\n0.002,0,0\n';
    window.__folders = {
      one: await folder('one', run('x035_100k')),
      two: await folder('two', run('h417_a')),
      set: await folder('set', { 'b.csv': rows, 'a.csv': rows, 'notes.txt': 'hello' }),
      none: await folder('none', { 'notes.txt': 'hello' }),
    };
    window.showDirectoryPicker = async () => window.__folders[window.__pick];
  });
  const pick = (n) => S((n) => { window.__pick = n; return window.__wsk.cmd({ Ui: 'OpenRun' }); }, n);
  const run = () => S(() => window.__wsk.state()?.run);
  const verified = (dir) => until(async () => { const r = await run(); return r?.dir === dir && (r.verified || r.error) && r; }, 60000);
  await pick('one');
  const one = await verified('one');
  check(one?.verified && !one.error && /^8 ok, 0 ng/.test(one.summary), `folders: a run's folder verified in the page (${one?.summary ?? one?.error})`);
  check(one?.here === 'c0001.wireskein' && one.sections.some((s) => s.file === 'c0001.wireskein'), 'folders: its recording open, its sections on it');
  const p = await S(() => window.__wsk.runProgressLast());
  check(p?.judged[1] > 0 && p.judged[0] === p.judged[1] && p.progress === 1, `folders: its progress told (${JSON.stringify(p)})`);
  const first = await S(() => window.__wsk.activeTab());
  const ticks = await S(() => window.__wsk.state().doc.n_ticks);
  await pick('two');
  check((await verified('two'))?.verified, 'folders: another in a tab of its own');
  await S((k) => window.__wsk.switchTab(k), first);
  await until(async () => (await run())?.dir === 'one');
  await S(() => window.__wsk.openRunCapture(0));
  check(await until(() => S((n) => window.__wsk.state()?.doc?.n_ticks === n, ticks)), "folders: the first tab opens its own run's recordings");
  const titles = () => S(() => [...document.querySelectorAll('[role=tab]')].map((x) => x.textContent).join(' | '));
  await pick('set');
  check(await until(async () => ((x) => x.includes('a.csv') && x.includes('b.csv'))(await titles())), `folders: the recordings of a folder that is no run (${await titles()})`);
  await pick('none');
  const said = await until(() => S(() => ((t) => /none could not be opened/.test(t) && t)(window.__wsk.state() && (document.querySelector('[data-start-error]')?.textContent ?? document.querySelector('footer .message .err')?.textContent ?? ''))));
  check(!!said, `folders: a folder with nothing to open is said (${said})`);
  await page.close();
});

// 4. a made-up recording's analysis stepped on the core worker: no step holds the frames long
await section('4', async () => {
  const page = await open('?synth=1e8&gpu=webgl2&lang=en', 'synth-1e8');
  const done = await until(
    () => page.evaluate(() => {
      const s = window.__wsk.state();
      return !!s?.claims?.claims?.length && s.doc?.summary >= 1 && !s.busy;
    }),
    180000,
  );
  check(done, 'synth-1e8: summarised and analysed');
  const t = await page.evaluate(() => window.__wsk.perf.timings);
  const longest = t.longestStepMs;
  console.log(
    `[synth-1e8] the core worker's longest job step: ${longest?.toFixed(1)} ms; ${t.stepsOver16Ms} of ${t.steps} steps over 16 ms`,
  );
  // the made-up analysis made at once held it 887 ms (gui study §18.7), the made-up lines' summary steps 90 to
  // 250 ms (§18.9); both are bounded by their work now (§18.10): a few ms a step, under 16 ms on a machine with
  // room. Times are wall times: where the machine takes the worker away (a loaded machine) a step can take tens of
  // ms, so only half a second fails here
  check(longest !== null && longest < 500, `synth-1e8: no step holds the frames half a second (${longest?.toFixed(1)} ms)`);
  await page.close();
});

// 5. served by `wireskein gui` (Python's server, the app as dist/): a temporary copy of a recording given a marker
// and a note and saved back in place (read back with Python), a run opened with its verification, its verdicts
// marked into its capture and listed with the capture alone, two recordings compared from the list's choice
if (!wanted('5')) console.log('(served by wireskein gui: not asked for)');
else if (python) await section('5', async () => {
  const tmp = tempDir('wsk-smoke-gui-');
  const data = path.join(here, '..', '..', 'tests', 'data');
  fs.copyFileSync(path.join(data, 'examples', 'mixed-1.wireskein'), path.join(tmp, 'kept.wireskein'));
  fs.copyFileSync(path.join(data, 'examples', 'mixed-0.wireskein'), path.join(tmp, 'other.wireskein'));
  fs.cpSync(path.join(data, 'i2c_bench', 'x035_100k'), path.join(tmp, 'run1'), { recursive: true });
  const gui = start(python, ['-m', 'wireskein', 'gui', tmp, '--no-browser'], {
    stdio: ['ignore', 'pipe', 'inherit'],
    env: { ...process.env, WIRESKEIN_WEB_DIR: path.join(here, '..', 'dist') },
  });
  const first = await new Promise((res) => {
    let out = '';
    gui.stdout.on('data', (d) => {
      out += d;
      const m = /wireskein gui: (http\S+)/.exec(out);
      if (m) res(m[1]);
    });
    gui.on('exit', () => res(null));
  });
  check(!!first, `served: wireskein gui started (${first})`);
  const u = new URL(first);
  const token = u.searchParams.get('token');
  const at = (p) => `${u.origin}${p}${p.includes('?') ? '&' : '?'}token=${token}&gpu=webgl2&lang=en`;
  /** Saved by the File menu. */
  const save = async (page) => {
    await openMenu(page, 'menu.file');
    await until(() => page.evaluate(() => !!document.querySelector('.pop button[data-save]:not([disabled])')));
    await page.evaluate(() => document.querySelector('.pop button[data-save]')?.click());
  };
  /** Python's own reading of a file (the markers' labels, the notes' contents). */
  const readBack = (file) => {
    const code = 'import json,sys; from wireskein import _fileformat as f; p=sys.argv[1]; '
      + 'print(json.dumps({"markers": [m["label"] for m in f.markers(p)], "notes": [n["content"] for n in f.notes(p)]}))';
    const r = spawnSync(python, ['-c', code, file], { encoding: 'utf8' });
    if (r.status !== 0) problems.push(`served: python read back: ${r.stderr}`);
    return r.status === 0 ? JSON.parse(r.stdout) : null;
  };

  // saved in place: a marker and a note, Save, then the file read back
  {
    const page = await open('', 'served', at('/?file=/files/kept.wireskein'));
    check(await page.evaluate(() => window.__wsk.served()?.save === true), 'served: the app knows it is served here');
    const box = await (await page.$('.canvas-box')).boundingBox();
    await page.mouse.move(box.x + box.width * 0.5, box.y + box.height * 0.5);
    await page.keyboard.press('KeyM');
    check(await until(() => page.evaluate(() => window.__wsk.state()?.unsaved?.markers === true)), 'served: a marker put');
    // the note: the recording panel's form
    await page.evaluate(() => window.__wsk.showPanel('info'));
    const noted = await until(() =>
      page.evaluate(async () => {
        const ta = document.querySelector('.note-form textarea');
        if (!ta) return false;
        ta.value = 'smoke note';
        ta.dispatchEvent(new Event('input', { bubbles: true }));
        // the button enabled once the text has landed (Solid 2 updates the page after its batch, a microtask on)
        await new Promise((r) => setTimeout(r, 0));
        document.querySelector('.note-form button')?.click();
        return true;
      }),
    );
    check(noted, 'served: the note form is there');
    check(await until(() => page.evaluate(() => window.__wsk.state()?.unsaved?.notes === true)), 'served: a note added');
    await save(page);
    check(await until(() => page.evaluate(() => (window.__wsk.notice() ?? '').includes('kept.wireskein'))), 'served: saved in place');
    check(await until(() => page.evaluate(() => !window.__wsk.state()?.unsaved)), 'served: nothing left unsaved');
    const back = readBack(path.join(tmp, 'kept.wireskein'));
    check(back?.markers.length === 1, `served: Python reads the marker back (${JSON.stringify(back?.markers)})`);
    check(back?.notes.includes('smoke note'), `served: and the note (${JSON.stringify(back?.notes)})`);
    check(fs.readdirSync(tmp).sort().join(',') === 'kept.wireskein,other.wireskein,run1', 'served: no temporary file left');
    // the question's save goes back in place too: another marker, another file asked for (the recording's panel,
    // dropped over the left of the waveform, closed first: the key puts a marker where the pointer is on the waveform)
    await page.keyboard.press('Escape');
    await until(() => page.evaluate(() => !document.querySelector('[data-drop-close]')), 3000);
    await page.mouse.move(box.x + box.width * 0.6, box.y + box.height * 0.5);
    await page.keyboard.press('KeyM');
    await until(() => page.evaluate(() => window.__wsk.state()?.unsaved?.markers === true));
    await page.evaluate(() => window.__wsk.openUrl('/files/other.wireskein', 0, true));
    check(await until(() => page.evaluate(() => !!document.querySelector('.modal.unsaved'))), 'served: asked before another opens');
    await page.evaluate(() => document.querySelector('.modal.unsaved [data-answer="save"]')?.click());
    check(await until(() => page.evaluate(() => window.__wsk.state()?.doc?.title === 'other.wireskein')), 'served: then the other opened');
    await until(() => page.evaluate(() => (window.__wsk.notice() ?? '').includes('kept.wireskein')));
    const again = readBack(path.join(tmp, 'kept.wireskein'));
    check(again?.markers.length === 2, `served: the question's save wrote back in place (${JSON.stringify(again?.markers)})`);

    // the file changed on the disk after it was opened (another tool added a note): the save writes nothing and
    // asks; cancel keeps it unsaved, "download" leaves the file as the other tool wrote it, overwrite writes
    const other = path.join(tmp, 'other.wireskein');
    const client = await page.createCDPSession();
    const dl = tempDir('wsk-smoke-');
    await client.send('Browser.setDownloadBehavior', { behavior: 'allow', downloadPath: dl });
    await page.mouse.move(box.x + box.width * 0.4, box.y + box.height * 0.5);
    await page.keyboard.press('KeyM');
    await until(() => page.evaluate(() => window.__wsk.state()?.unsaved?.markers === true));
    const noteCode = 'import sys; from wireskein import _fileformat as f; f.note(sys.argv[1], "another tool")';
    const r = spawnSync(python, ['-c', noteCode, other], { encoding: 'utf8' });
    check(r.status === 0, `served-changed: another tool wrote a note (${r.stderr})`);
    const theirs = fs.readFileSync(other);
    const changedAsked = () => page.evaluate(() => !!document.querySelector('.modal.unsaved.changed'));
    const answerChanged = (a) =>
      page.evaluate((a) => document.querySelector(`.modal.unsaved.changed [data-answer="${a}"]`)?.click(), a);
    await save(page);
    check(await until(changedAsked), 'served-changed: the save asks (the file changed)');
    check(fs.readFileSync(other).equals(theirs), 'served-changed: nothing written while asked');
    await answerChanged('cancel');
    check(await until(async () => !(await changedAsked())), 'served-changed: cancel closes the question');
    check(await page.evaluate(() => window.__wsk.state()?.unsaved?.markers === true), 'served-changed: still unsaved');
    check(fs.readFileSync(other).equals(theirs), 'served-changed: cancel writes nothing');
    // a download: the recording with its marker, the file left as the other tool wrote it
    await save(page);
    check(await until(changedAsked), 'served-changed: asked again');
    await answerChanged('download');
    const files = await until(() => fs.readdirSync(dl).filter((f) => !f.endsWith('.crdownload')).length && fs.readdirSync(dl));
    const kept = files ? files.find((f) => f.endsWith('.wireskein')) : null;
    check(!!kept, `served-changed: "download" downloads it (${files ? files.join(', ') : ''})`);
    if (kept) check(readBack(path.join(dl, kept))?.markers.length === 1, 'served-changed: the download has the marker');
    check(fs.readFileSync(other).equals(theirs), 'served-changed: the file on the disk is as the other tool wrote it');
    check(readBack(other)?.notes.includes('another tool'), "served-changed: the other tool's note kept");
    check(await page.evaluate(() => !window.__wsk.state()?.unsaved && !window.__wsk.state()?.confirm), 'served-changed: nothing left to ask');
    fs.rmSync(dl, { recursive: true, force: true });
    // overwrite anyway: written over (If-Match: *); the next save, with the new ETag, asks nothing
    await page.mouse.move(box.x + box.width * 0.6, box.y + box.height * 0.5);
    await page.keyboard.press('KeyM');
    await until(() => page.evaluate(() => window.__wsk.state()?.unsaved?.markers === true));
    await save(page);
    check(await until(changedAsked), 'served-changed: asked before overwriting');
    await answerChanged('overwrite');
    check(await until(() => page.evaluate(() => (window.__wsk.notice() ?? '').includes('other.wireskein'))), 'served-changed: overwritten');
    // (its state told too: the next marker's "unsaved" is then its own)
    await until(() => page.evaluate(() => !window.__wsk.state()?.unsaved));
    check(readBack(other)?.markers.length === 2, `served-changed: the file has the markers (${JSON.stringify(readBack(other)?.markers)})`);
    await page.mouse.move(box.x + box.width * 0.7, box.y + box.height * 0.5);
    await page.keyboard.press('KeyM');
    await until(() => page.evaluate(() => window.__wsk.state()?.unsaved?.markers === true));
    await save(page);
    check(await until(() => page.evaluate(() => !window.__wsk.state()?.unsaved)), 'served-changed: the next save written');
    // (the core lets go of "unsaved" as it gives the file out: the server's write of it comes after)
    await until(() => readBack(other)?.markers.length === 3, 20000);
    check(!(await changedAsked()) && readBack(other)?.markers.length === 3, `served-changed: without asking, with the new ETag (asked ${await changedAsked()}, the file's ${JSON.stringify(readBack(other)?.markers)}, the app's ${await page.evaluate(() => window.__wsk.state().markers.length)})`);
    check(refused.length === 3, `served-changed: the server refused the three saves asked about (${refused.length})`);
    await page.close();
  }

  // the file changed on the server's disk while open: told in a bar (kept as it is), then read again by itself
  {
    const page = await open('', 'served-reload', at('/?file=/files/kept.wireskein'));
    const file = path.join(tmp, 'kept.wireskein');
    const noteCode = 'import sys; from wireskein import _fileformat as f; f.note(sys.argv[1], sys.argv[2])';
    const notes = () => page.evaluate(() => window.__wsk.state()?.doc?.notes?.length ?? -1);
    const n0 = await until(async () => {
      const n = await notes();
      return n >= 0 ? n + 1 : null;
    });
    spawnSync(python, ['-c', noteCode, file, 'reload one'], { encoding: 'utf8' });
    const bar = () => page.evaluate(() => !!document.querySelector('.disk-changed'));
    check(await until(bar, 10000), 'served-reload: the change told in a bar');
    check((await notes()) === n0 - 1, 'served-reload: not read while off');
    await page.evaluate(() => document.querySelector('.disk-changed button:nth-of-type(2)')?.click());
    check(await until(async () => !(await bar())), 'served-reload: "keep this one" closes the bar');
    // on: the next change read again at once, the bar not shown
    await page.evaluate(() => window.__wsk.cmd({ SetAutoReload: true }));
    spawnSync(python, ['-c', noteCode, file, 'reload two'], { encoding: 'utf8' });
    check(await until(async () => (await notes()) === n0 + 1, 10000), `served-reload: read again by itself (${await notes()} notes)`);
    await pause(2500);
    check(!(await bar()), 'served-reload: no bar once read again');
    await page.close();
  }

  // a run: its capture open, verified by the server, its sections on the recording
  {
    const page = await open('', 'served-run', at('/?run=run1'));
    const run = await until(
      () => page.evaluate(() => {
        const r = window.__wsk.state()?.run;
        return r && (r.verified || r.error) ? r : null;
      }),
      60000,
    );
    check(!!run && run.verified && !run.error, `served-run: verified by the server (${run?.summary ?? run?.error})`);
    check(run?.here === 'c0001.wireskein', `served-run: its capture open (${run?.here})`);
    check(run?.results.length > 0 && run?.sections.some((s) => s.file === 'c0001.wireskein'), 'served-run: results and sections');
    // the results summary comes forward when the capture opens (G6); the run panel is a tab behind it
    await page.evaluate(() => window.__wsk.showPanel('run'));
    check(await until(() => page.evaluate(() => !!document.querySelector('[data-run-summary]'))), 'served-run: the run panel shows it');
    // verified in the background by the server, its progress polled: every expected section judged
    const p = await page.evaluate(() => window.__wsk.runProgressLast());
    check(!!p && p.judged[1] > 0 && p.judged[0] === p.judged[1] && p.progress === 1,
      `served-run: the verification's progress polled (${JSON.stringify(p)})`);
    await page.close();
  }

  // the run's verdicts written into its capture (verify --mark): the capture opened alone lists them in the run panel
  {
    const r = spawnSync(python, ['-m', 'wireskein', 'verify', path.join(tmp, 'run1'), '--mark'], { encoding: 'utf8' });
    check(r.status === 0 || r.status === 1, `served-verdicts: verify --mark (${r.status}: ${r.stderr.slice(0, 200)})`);
    const page = await open('', 'served-verdicts', at('/?file=/files/run1/c0001.wireskein'));
    const v = await until(() => page.evaluate(() => window.__wsk.state()?.verdicts));
    check(!!v && v.rows.length > 0, `served-verdicts: the recording's verdicts as rows (${v?.rows.length})`);
    await page.evaluate(() => window.__wsk.showPanel('run'));
    const shown = await until(() => page.evaluate(() => document.querySelectorAll('table[data-verdicts] tbody tr').length));
    check(shown === v?.rows.length, `served-verdicts: listed in the run panel (${shown})`);
    const t0 = await page.evaluate(() => window.__wsk.state()?.views?.length);
    await page.evaluate(() => document.querySelector('table[data-verdicts] tbody tr')?.click());
    check(!!t0 && !(await page.evaluate(() => window.__wsk.state()?.error)), 'served-verdicts: a row clicked shows its section');
    await page.evaluate(() => document.querySelector('input[data-ng-only]')?.click());
    const ng = v ? v.rows.filter((x) => x.ng).length : -1;
    check(
      await until(() => page.evaluate((n) => window.__wsk.state()?.run_ng_only === true
        && document.querySelectorAll('table[data-verdicts] tbody tr').length === n, ng)),
      `served-verdicts: NG only (${ng})`,
    );
    // sorted by a column's head: once ascending, again descending, again in the file's order
    const sortClick = (want) =>
      page.evaluate(() => document.querySelector('table[data-verdicts] th[data-sort="Time"]')?.click())
        .then(() => until(() => page.evaluate((w) => JSON.stringify(window.__wsk.state()?.run_sort ?? null) === w, want)));
    check(await sortClick('["Time",false]'), 'served-verdicts: sorted by time');
    check(await sortClick('["Time",true]'), 'served-verdicts: by time, descending');
    check(await sortClick('null'), "served-verdicts: in the file's order again");
    await page.close();
  }

  // two recordings compared, as the list's two checked open them
  {
    const page = await open('', 'served-compare', at('/browse'), false);
    await Promise.all([
      page.waitForNavigation({ waitUntil: 'load' }),
      page.evaluate(() => {
        for (const b of document.querySelectorAll('input[type=checkbox]')) if (/kept|other/.test(b.value)) b.click();
        document.getElementById('compare').click();
      }),
    ]);
    await page.waitForFunction('window.__ready === true', { timeout: timeoutS * 1000, polling: 200 });
    const ref = await until(() => page.evaluate(() => window.__wsk.state()?.reference?.title));
    check(ref === 'other.wireskein', `served-compare: the second checked is the reference (${ref})`);
    // their differences found by the core's job, listed and stepped through in the compare panel
    const diffs = await until(() =>
      page.evaluate(() => {
        const d = window.__wsk.state()?.reference?.differences;
        return d && !d.finding ? d : null;
      }),
    );
    check(!!diffs && (diffs.count > 0 || !!diffs.why), `served-compare: differences found (${diffs?.count ?? diffs?.why})`);
    if (diffs?.count > 1) {
      // the panel draws its list once the state has it: its first row shown, then the next one
      const shownIs = (k) => until(() => page.evaluate((k) => window.__wsk.state()?.reference?.differences?.shown === k, k));
      await until(() => page.evaluate(() => !!document.querySelector('table.diffs tr')));
      await page.evaluate(() => document.querySelector('table.diffs tr')?.click());
      check(await shownIs(0), 'served-compare: a difference of the list shown');
      await page.evaluate(() => document.querySelector('button.next-diff')?.click());
      check(await shownIs(1), `served-compare: the next one shown (${await page.evaluate(() => window.__wsk.state()?.error)})`);
    }
    // the reference's analysis, run apart on its own bytes: its claims under its name in the claims panel
    const theirs = await until(() => page.evaluate(() => window.__wsk.state()?.reference?.claims), 60000);
    check(!!theirs && Array.isArray(theirs.claims), `served-compare: the reference analysed (${JSON.stringify(theirs)?.slice(0, 80)})`);
    await page.evaluate(() => window.__wsk.showPanel('claims'));
    check(
      !!(await until(() => page.evaluate(() => document.querySelector('h4.ref-claims')?.textContent))),
      'served-compare: its claims listed under its name',
    );
    // a line paired with another of the reference's as the compare panel's choice sends it: compared again
    await page.evaluate(() => window.__wsk.showPanel('compare'));
    const pair = await until(() =>
      page.evaluate(() => {
        const r = window.__wsk.state()?.reference;
        const s = document.querySelector('select[data-pair]');
        if (!r || !s || r.lines.length < 2) return null;
        const other = r.lines.map((l) => l.key).find((l) => l !== s.dataset.pair);
        s.value = other;
        s.dispatchEvent(new Event('change', { bubbles: true }));
        return { main: s.dataset.pair, other };
      }),
    );
    if (pair) {
      const set = await until(() =>
        page.evaluate((p) => {
          const r = window.__wsk.state()?.reference;
          const x = r?.pairs?.find((q) => q.main === p.main);
          return x && !x.by_name && x.reference === p.other && r.differences && !r.differences.finding ? r : null;
        }, pair),
      );
      check(!!set, `served-compare: ${pair.main} paired with ${pair.other}, the differences found again`);
    } else console.log('(served-compare: the reference has one line: no other to pair)');
    // its math lines: its own file's (the switch in the compare panel), then the main one's again
    await page.evaluate(() => document.querySelector('input[data-ref-math-own]')?.click());
    check(await until(() => page.evaluate(() => window.__wsk.state()?.reference?.math_own === true)), 'served-compare: its own math lines');
    await page.evaluate(() => document.querySelector('input[data-ref-math-own]')?.click());
    check(await until(() => page.evaluate(() => window.__wsk.state()?.reference?.math_own === false)), "served-compare: the main one's math lines again");
    // its threshold lines the same way
    await page.evaluate(() => document.querySelector('input[data-ref-derived-own]')?.click());
    check(await until(() => page.evaluate(() => window.__wsk.state()?.reference?.derived_own === true)), 'served-compare: its own threshold lines');
    await page.evaluate(() => document.querySelector('input[data-ref-derived-own]')?.click());
    check(await until(() => page.evaluate(() => window.__wsk.state()?.reference?.derived_own === false)), "served-compare: the main one's threshold lines again");
    await page.close();
  }

  // files opened together of which one holds its alignment to the other, whatever its name: one tab, all of them under
  // that one, each analysed on its own bytes and put away on its own
  {
    const [main, ...others] = ['main.wireskein', 'current.wireskein', 'third.wireskein'].map((n, i) => {
      const f = path.join(tmp, n);
      fs.copyFileSync(path.join(data, 'examples', `mixed-${i ? 0 : 1}.wireskein`), f);
      return f;
    });
    for (const f of others) {
      const r = spawnSync(python, ['-m', 'wireskein', 'align', f, '--to', main, '--offset', '5us', '--save'], { encoding: 'utf8' });
      check(r.status === 0, `served-beside: aligned (${r.stderr})`);
    }
    // (nothing is open yet)
    const page = await open('', 'served-beside', at('/'), false);
    await page.evaluate(async () => {
      const files = [];
      for (const n of ['current.wireskein', 'main.wireskein', 'third.wireskein']) files.push(new File([await (await fetch(`/files/${n}`)).arrayBuffer()], n));
      await window.__wsk.openFiles(files);
    });
    const under = () => page.evaluate(() => (window.__wsk.state()?.beside ?? []).map((b) => b.title).join(','));
    const got = await until(async () => (await under()) === 'current.wireskein,third.wireskein');
    const title = await page.evaluate(() => window.__wsk.state()?.doc?.title);
    check(got && title === 'main.wireskein', `served-beside: all under the one they are aligned to (${title}: ${await under()})`);
    check(await page.evaluate(() => window.__wsk.tabs().length === 1 && !window.__wsk.state()?.reference), 'served-beside: in one tab, none of them compared');
    check(!!(await until(() => page.evaluate(() => window.__wsk.state()?.beside?.every((b) => Array.isArray(b.claims?.claims))), 60000)), 'served-beside: each analysed');
    await page.evaluate(() => window.__wsk.showPanel('claims'));
    check(await until(() => page.evaluate(() => document.querySelectorAll('h4.beside-claims').length === 2)), 'served-beside: their buses listed under their names');
    if (shots) await page.screenshot({ path: path.join(shots, 'smoke-beside.png') });
    // one moved by hand: saved with the main one, each file a download of its own here (no place to write to)
    const client = await page.createCDPSession();
    const dl = tempDir('wsk-smoke-');
    await client.send('Browser.setDownloadBehavior', { behavior: 'allow', downloadPath: dl });
    await page.evaluate(() => window.__wsk.cmd({ ShiftBeside: { of: 2, seconds: 0.001 } }));
    check(await until(() => page.evaluate(() => window.__wsk.state()?.unsaved?.moved === true)), 'served-beside: one moved is unsaved');
    await page.evaluate(() => void window.__wsk.cmd('SaveMarkers'));
    const kept = () => fs.readdirSync(dl).filter((f) => f.endsWith('.wireskein')).sort().join(',');
    check(await until(() => kept() === 'main.wireskein,third.wireskein'), `served-beside: the one moved kept in a file of its own (${kept()})`);
    check(await until(() => page.evaluate(() => !window.__wsk.state()?.unsaved)), 'served-beside: nothing unsaved then');
    await page.evaluate(() => document.querySelector('h4.beside-claims + button')?.click());
    check(await until(async () => (await under()) === 'third.wireskein'), `served-beside: one put away (${await under()})`);
    await page.close();
  }
  gui.kill();
  fs.rmSync(tmp, { recursive: true, force: true });
});
else console.log('(no Python with wireskein: --python PATH or WIRESKEIN_PYTHON; served by wireskein gui not tried)');

await Promise.allSettled(snaps);
await kill();
if (problems.length) {
  problems.forEach(annotate);
  console.log(`\n${problems.length} problem(s):\n${problems.join('\n')}`);
  process.exit(1);
}
console.log('\nsmoke: no errors');
