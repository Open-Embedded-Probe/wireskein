#!/usr/bin/env node
// The pictures of the tutorial (docs/tutorial.md), taken from the built app (dist/) in a headless Chrome: the start
// screen, the demo's capture with a number on each part of the screen, one transaction near enough to see its bits.
// Made again whenever the screen has changed enough to mislead:
//
//   node tools/guide.mjs [OUT] [--langs ja,en] [--chrome PATH]        (OUT: ../docs/images/guide)

import puppeteer from 'puppeteer-core';
import { spawn } from 'node:child_process';
import path from 'node:path';
import fs from 'node:fs';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const args = process.argv.slice(2);
const option = (name, otherwise) => {
  const i = args.indexOf(name);
  return i < 0 ? otherwise : args.splice(i, 2)[1];
};
const langs = option('--langs', 'ja,en').split(',');
const chrome = option('--chrome', process.env.CHROME ?? '/usr/bin/google-chrome');
const out = args[0] ?? path.join(here, '..', '..', 'docs', 'images', 'guide');
fs.mkdirSync(out, { recursive: true });

const port = 19000 + Math.floor(Math.random() * 900);
const server = spawn(process.execPath, [path.join(here, 'serve.mjs'), '--port', String(port)], { stdio: ['ignore', 'pipe', 'inherit'] });
await new Promise((r) => server.stdout.once('data', r));
const browser = await puppeteer.launch({ executablePath: chrome, headless: true, args: ['--use-angle=swiftshader', '--enable-unsafe-swiftshader', '--no-first-run'] });
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
let failed = 0;

/** Numbers in circles on parts of the page: [selector, x, y], x and y as shares of the part's box. */
const number = (p, parts) =>
  p.evaluate((parts) => {
    document.querySelectorAll('.guide-n').forEach((e) => e.remove());
    const none = [];
    parts.forEach(([sel, x, y], i) => {
      const of = document.querySelector(sel);
      if (!of) return none.push(sel);
      const b = of.getBoundingClientRect();
      const e = document.createElement('div');
      e.className = 'guide-n';
      e.textContent = String(i + 1);
      e.style.cssText = `position:fixed;z-index:99999;left:${b.left + b.width * x - 14}px;top:${b.top + b.height * y - 14}px;width:28px;height:28px;border-radius:50%;background:#d6336c;color:#fff;font:700 17px/28px sans-serif;text-align:center;box-shadow:0 0 0 2px #fff`;
      document.body.append(e);
    });
    return none;
  }, parts);

for (const lang of langs) {
  const p = await browser.newPage();
  await p.setViewport({ width: 1280, height: 760 });
  p.on('pageerror', (e) => { failed++; console.log('PAGE ERROR', e.message.slice(0, 300)); });
  const shot = async (name, clip) => {
    await pause(700);
    await p.screenshot({ path: path.join(out, `${name}.${lang}.webp`), type: 'webp', quality: 82, ...(clip ? { clip } : {}) });
  };
  const marked = async (parts) => { for (const s of await number(p, parts)) { failed++; console.log(`[${lang}] none: ${s}`); } };
  const cmd = (c) => p.evaluate((c) => window.__wsk.cmd(c), c);
  await p.goto(`http://127.0.0.1:${port}/?gpu=webgl2&light=1&lang=${lang}`, { waitUntil: 'load' });
  await p.waitForFunction('!!window.__wsk?.state?.()', { timeout: 60000, polling: 200 });
  await pause(500);
  await marked([['[data-start-device]', 0.9, 0.5], ['[data-start-demo]', 1, 0]]);
  await shot('start');
  await marked([]);

  await p.evaluate(() => document.querySelector('[data-start-demo]').click());
  await p.waitForFunction('!!window.__wsk.state()?.doc?.n_ticks && !window.__wsk.state()?.busy && !!window.__wsk.state()?.claims?.claims?.length', { timeout: 90000, polling: 200 });
  await pause(800);
  await marked([['.top [data-capture]', 0, 0.9], ['.rline-bar', 0.45, 0.5], ['.canvas-box', 0.5, 0.35], ['.upanel.front', 0.85, 0.7]]);
  await shot('result');
  await marked([]);

  // the I2C's first transaction, across the waveform
  const i2c = await p.evaluate(() => window.__wsk.state().claims.claims.findIndex((c) => c.protocol === 'i2c'));
  const list = await p.evaluate(() => window.__wsk.state().lists[0].id);
  await cmd({ ListShow: { list, claim: i2c, layer: 0 } });
  // (from just before its START to just after the byte that follows the address: 180 us at 100 MHz)
  await cmd({ ShowRange: { t0: 199_800, t1: 220_200 } });
  const box = await p.evaluate(() => { const b = document.querySelector('.canvas-box').getBoundingClientRect(); const a = window.__wsk.areas(1); return { top: b.top + a.lanes_top - 26, width: innerWidth }; });
  await shot('bits', { x: 0, y: box.top, width: box.width, height: 184 });
  await p.close();
}
await browser.close();
server.kill();
process.exit(failed ? 1 : 0);
