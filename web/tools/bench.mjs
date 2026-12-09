#!/usr/bin/env node
// The web app driven in a headless Chrome (puppeteer-core, the Chrome installed on the machine): a screenshot and /
// or the bench (?bench=1) of a URL, the console, the time to "ready" (summaries and analysis done) and the memory of
// Chrome's processes (RSS of the whole tree: the page, its workers, the GPU process).
//
//   node tools/bench.mjs URL [--shot OUT.png] [--bench OUT.txt] [--size 1600x960] [--chrome PATH] [--headful]
//                            [--wait-ms N] [--click SELECTOR] [--type 'SELECTOR=>TEXT'] [--press KEY] [--popout OUT2.png]
//
// The machine this was written on has no GPU for Chrome: WebGPU runs on SwiftShader (the CPU), so its fps are not a
// GPU's. On a screen with a GPU open the same URL with &bench=1 in a normal Chrome and read the speed panel.

import puppeteer from 'puppeteer-core';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execSync } from 'node:child_process';

const args = process.argv.slice(2);
const url = args[0];
let shot = null;
let bench = null;
let size = [1600, 960];
let chrome = process.env.CHROME ?? '/usr/bin/google-chrome';
let headful = false;
let waitMs = 0;
let popoutShot = null;
let timeoutS = 900;
let noReady = false;
const clicks = [];
const types = [];
const presses = [];
for (let i = 1; i < args.length; i++) {
  const a = args[i];
  const v = () => args[++i];
  if (a === '--shot') shot = v();
  else if (a === '--bench') bench = v();
  else if (a === '--size') size = v().split('x').map(Number);
  else if (a === '--chrome') chrome = v();
  else if (a === '--headful') headful = true;
  else if (a === '--wait-ms') waitMs = Number(v());
  else if (a === '--click') clicks.push(v());
  else if (a === '--type') types.push(v());
  else if (a === '--press') presses.push(v());
  else if (a === '--popout') popoutShot = v();
  else if (a === '--timeout') timeoutS = Number(v());
  else if (a === '--no-ready') noReady = true;
}

function treeRss(pid) {
  // every process under Chrome's: RSS in MB, by kind
  const out = execSync('ps -eo pid=,ppid=,rss=,args=').toString().trim().split('\n');
  const rows = out.map((l) => {
    const m = l.trim().match(/^(\d+)\s+(\d+)\s+(\d+)\s+(.*)$/);
    return { pid: +m[1], ppid: +m[2], rss: +m[3], args: m[4] };
  });
  const kids = new Map();
  for (const r of rows) (kids.get(r.ppid) ?? kids.set(r.ppid, []).get(r.ppid)).push(r);
  const by = {};
  let total = 0;
  const walk = (p) => {
    for (const r of kids.get(p) ?? []) {
      const t = (r.args.match(/--type=([a-z-]+)/) ?? [null, 'browser'])[1];
      const k = t === 'utility' ? 'utility' : t;
      by[k] = (by[k] ?? 0) + r.rss / 1024;
      total += r.rss / 1024;
      walk(r.pid);
    }
  };
  const self = rows.find((r) => r.pid === pid);
  if (self) {
    by.browser = (by.browser ?? 0) + self.rss / 1024;
    total += self.rss / 1024;
  }
  walk(pid);
  return { total, by };
}

// what the bench leaves running or on the disk, ended and removed however it ends (an exception on the way, a time
// out, Ctrl+C), as the smoke test does: the browser and its profile's directory
let browserProc = null;
const temps = new Set();
function cleanUp() {
  if (browserProc && browserProc.exitCode === null && browserProc.signalCode === null) {
    // the browser's whole process group (puppeteer starts it as a group of its own: its renderers and GPU process
    // with it), else the browser alone
    try {
      process.kill(-browserProc.pid, 'SIGKILL');
    } catch {
      browserProc.kill('SIGKILL');
    }
  }
  browserProc = null;
  // (a browser just killed may still be writing its profile for a moment: tried again for up to 3 s)
  for (const d of temps) {
    try {
      fs.rmSync(d, { recursive: true, force: true, maxRetries: 30, retryDelay: 100 });
    } catch (e) {
      console.error(`not removed: ${d} (${e.code ?? e})`);
    }
  }
  temps.clear();
}
process.on('exit', cleanUp);
for (const sig of ['SIGINT', 'SIGTERM', 'SIGHUP']) process.on(sig, () => process.exit(130));
const profile = fs.mkdtempSync(path.join(os.tmpdir(), 'wireskein-bench-'));
temps.add(profile);

const browser = await puppeteer.launch({
  executablePath: chrome,
  headless: !headful,
  userDataDir: profile,
  // the signals are this script's (above): it ends the browser and removes the profile
  handleSIGINT: false,
  handleSIGTERM: false,
  handleSIGHUP: false,
  protocolTimeout: 1_800_000,
  defaultViewport: { width: size[0], height: size[1] },
  args: [
    `--window-size=${size[0]},${size[1]}`,
    '--enable-unsafe-webgpu',
    '--enable-features=Vulkan',
    '--use-angle=swiftshader',
    '--enable-unsafe-swiftshader',
    '--disable-popup-blocking',
    '--enable-precise-memory-info',
    '--no-first-run',
  ],
});
browserProc = browser.process();
setTimeout(() => {
  console.log(`timed out after ${timeoutS} s`);
  process.exit(1);
}, timeoutS * 1000).unref();
const page = await browser.newPage();
const t0 = Date.now();
page.on('console', (m) => console.log(`[page ${((Date.now() - t0) / 1e3).toFixed(1)} s] ${m.text()}`));
page.on('pageerror', (e) => console.log(`[page error] ${e.message}`));
await page.goto(url, { waitUntil: 'load' });
// ready: the first picture, the summaries and the analysis
if (!noReady) await page.waitForFunction('window.__ready === true', { timeout: timeoutS * 1000, polling: 250 });
const readyS = (Date.now() - t0) / 1e3;
console.log(`ready after ${readyS.toFixed(1)} s`);
for (const t of types) {
  const [sel, text] = t.split(/=>(.*)/s);
  await page.click(sel);
  await page.keyboard.type(text);
}
for (const k of presses) {
  await new Promise((r) => setTimeout(r, 600));
  await page.keyboard.press(k);
}
for (const c of clicks) await page.click(c);
if (waitMs) await new Promise((r) => setTimeout(r, waitMs));
console.log(`status: ${await page.evaluate("document.querySelector('.status')?.textContent")}`);
console.log(`memory: ${await page.evaluate("(() => { const h = performance.memory; return `JS heap ${h ? (h.usedJSHeapSize / 1e6).toFixed(0) : '-'} MB`; })()")}`);
if (bench) {
  // the page's main thread over the bench (Chrome's own count of its tasks: CDP Performance.getMetrics), a frame's
  // share by the page's frame count where it keeps one (window.__rafFrames: proto/gui-iced's web page)
  const metric = (m, k) => m[k] ?? NaN;
  const m0 = await page.metrics();
  const f0 = await page.evaluate('window.__rafFrames ?? null');
  await page.waitForFunction('typeof window.__bench === "string"', { timeout: timeoutS * 1000, polling: 500 });
  const text = await page.evaluate('window.__bench');
  const m1 = await page.metrics();
  const f1 = await page.evaluate('window.__rafFrames ?? null');
  const task = (metric(m1, 'TaskDuration') - metric(m0, 'TaskDuration')) * 1e3;
  const script = (metric(m1, 'ScriptDuration') - metric(m0, 'ScriptDuration')) * 1e3;
  const wall = (metric(m1, 'Timestamp') - metric(m0, 'Timestamp')) * 1e3;
  const n = f0 != null && f1 != null ? f1 - f0 : null;
  const main =
    `page main thread over the bench (CDP TaskDuration): ${task.toFixed(0)} ms busy (script ${script.toFixed(0)} ms) ` +
    `in ${(wall / 1e3).toFixed(1)} s` +
    (n ? `; ${n} frames (window.__rafFrames): ${(task / n).toFixed(2)} ms busy a frame (script ${(script / n).toFixed(2)})` : '') +
    '\n';
  const mem = treeRss(browser.process().pid);
  const by = Object.entries(mem.by).map(([k, v]) => `${k} ${v.toFixed(0)}`).join(', ');
  const all = `${text}${main}Chrome processes RSS ${mem.total.toFixed(0)} MB (${by})\n`;
  fs.writeFileSync(bench, all);
  console.log(all);
}
if (shot) {
  await new Promise((r) => setTimeout(r, 800));
  await page.screenshot({ path: shot });
  console.log(`screenshot: ${shot}`);
}
if (popoutShot) {
  const pages = await browser.pages();
  const pop = pages.find((p) => p !== page && p.url() !== 'about:blank');
  if (pop) {
    await pop.setViewport({ width: 620, height: 760 });
    await new Promise((r) => setTimeout(r, 1500));
    await pop.screenshot({ path: popoutShot });
    console.log(`popout window (${pop.url()}): ${popoutShot}`);
  } else console.log('no other window');
}
const mem = treeRss(browser.process().pid);
console.log(`Chrome processes RSS ${mem.total.toFixed(0)} MB: ${Object.entries(mem.by).map(([k, v]) => `${k} ${v.toFixed(0)}`).join(', ')}`);
await browser.close();
