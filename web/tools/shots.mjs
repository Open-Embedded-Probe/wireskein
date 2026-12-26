#!/usr/bin/env node
// Pictures of the built app's screen (dist/) in a headless Chrome (puppeteer-core, the Chrome on the machine), for a
// look at what docs/design.md §6 says of it: the start, each tab of the ribbon, the band folded and unfolded by a tab, a panel
// dropped below the band, the line of results, the lists below (the results as a table and as text, the channels'
// table with rows ticked, the buses' table, a tool, one with nothing to show), the settings, the free arrangement under the ribbon, a view narrowed to a range with
// the markers' table (`ranges`); at a desktop's width, a narrower
// one (groups folded; the rest of a tab under "More" at the band's end) and a phone's (every group a button, a sheet from below). With --stretch N
// every text is N percent longer (the core's text::stretch: a language of longer words). What is wider than its
// room, or cut without an ellipsis, is printed beside each picture's name.
//
//   node tools/shots.mjs OUT [--sizes 1366,900,390] [--langs en,ja] [--stretch 50] [--only start,tabs,...]
//                            [--light] [--chrome PATH]
//
// WebGL2 (?gpu=webgl2): headless Chrome leaves WebGPU canvases out of its screenshots.

import puppeteer from 'puppeteer-core';
import { spawn } from 'node:child_process';
import path from 'node:path';
import fs from 'node:fs';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const args = process.argv.slice(2);
let out = null;
let sizes = [1366, 900, 390];
let langs = ['en', 'ja'];
let stretch = 0;
let only = null;
let light = false;
let chrome = process.env.CHROME ?? '/usr/bin/google-chrome';
for (let i = 0; i < args.length; i++) {
  const a = args[i];
  if (a === '--sizes') sizes = args[++i].split(',').map(Number);
  else if (a === '--langs') langs = args[++i].split(',');
  else if (a === '--stretch') stretch = Number(args[++i]);
  else if (a === '--only') only = args[++i].split(',');
  else if (a === '--light') light = true;
  else if (a === '--chrome') chrome = args[++i];
  else if (!out) out = a;
  else {
    console.error(`unknown argument ${a}`);
    process.exit(2);
  }
}
if (!out) {
  console.error('usage: node tools/shots.mjs OUT [--sizes 1366,900,390] [--langs en,ja] [--stretch 50] [--only ...] [--light]');
  process.exit(2);
}
if (!fs.existsSync(path.join(here, '..', 'dist', 'index.html'))) {
  console.error('no dist/: build the app first (./build.sh)');
  process.exit(2);
}
fs.mkdirSync(out, { recursive: true });
const want = (n) => !only || only.includes(n);

const port = 19000 + Math.floor(Math.random() * 900);
const server = spawn(process.execPath, [path.join(here, 'serve.mjs'), '--port', String(port), '--files', path.join(here, '..', '..', 'tests', 'data')], { stdio: ['ignore', 'pipe', 'inherit'] });
let browser = null;
const end = (code) => {
  server.kill();
  void browser?.close().finally(() => process.exit(code));
  if (!browser) process.exit(code);
};
process.on('SIGINT', () => end(130));
process.on('SIGTERM', () => end(143));
await new Promise((r) => server.stdout.once('data', r));
browser = await puppeteer.launch({ executablePath: chrome, headless: true, args: ['--use-angle=swiftshader', '--enable-unsafe-swiftshader', '--no-first-run'] });
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
let found = 0;

for (const size of sizes)
  for (const lang of langs) {
    const phone = size < 760;
    const tag = `${size}-${lang}${stretch ? `-x${stretch}` : ''}${light ? '-light' : ''}`;
    /** A page of the app in a context of its own (nothing kept from the one before). */
    const open = async (q, ready) => {
      const c = await browser.createBrowserContext();
      const p = await c.newPage();
      await p.setViewport(phone ? { width: size, height: 844, hasTouch: true, isMobile: true, deviceScaleFactor: 2 } : { width: size, height: size >= 1600 ? 1080 : 768 });
      p.on('console', (m) => ['error', 'warn', 'warning'].includes(m.type()) && console.log(`[${tag}] ${m.type()} ${m.text().slice(0, 300)}`));
      p.on('pageerror', (e) => console.log(`[${tag}] PAGE ERROR ${(e.stack ?? e.message).slice(0, 600)}`));
      await p.goto(`http://127.0.0.1:${port}/?gpu=webgl2&lang=${lang}${stretch ? `&stretch=${stretch}` : ''}${light ? '&light=1' : ''}${q}`, { waitUntil: 'load' });
      if (ready) await p.waitForFunction('window.__ready === true && !window.__wsk.state()?.busy', { timeout: 120000, polling: 200 }).catch(() => console.log(`[${tag}] not ready: ${q}`));
      else await p.waitForFunction('!!window.__wsk?.state?.()', { timeout: 60000, polling: 200 });
      await pause(700);
      return p;
    };
    const press = (p, sel) =>
      p.evaluate((s) => {
        const e = document.querySelector(s);
        if (!e) return console.warn(`none: ${s}`);
        e.click();
      }, sel);
    const core = (p, c) => p.evaluate((c) => window.__wsk.cmd(c), c);
    // a tab of the ribbon shown with its band open: its name pressed only when it is not the one open already (the
    // tab shown pressed again folds the band), then waited for
    const tab = async (p, name) => {
      const at = () => p.evaluate((n) => { const c = window.__wsk.state().screen; return c.tab === n && !c.folded; }, name);
      if (!(await at())) await press(p, `[data-rtab="${name}"]`);
      for (let i = 0; i < 50 && !(await at()); i++) await pause(100);
    };
    const shot = async (p, n) => {
      await pause(600);
      // what sticks out of its room, or is cut without an ellipsis
      const over = await p.evaluate(() => {
        const r = [];
        if (document.documentElement.scrollWidth > innerWidth) r.push(`page wider than the window: ${document.documentElement.scrollWidth}`);
        for (const e of document.querySelectorAll('.top, .ribbon, .band-row, .rline-bar, .under-head, .status, .rdrop, .sheet, .pop, .prefs, aside.details, .start')) {
          const b = e.getBoundingClientRect();
          if (b.right > innerWidth + 1 || b.left < -1) r.push(`${e.className}: out of the window (${Math.round(b.left)}..${Math.round(b.right)})`);
        }
        for (const e of document.querySelectorAll('.band-row, .rdrop-body, .sheet-body, .pop, .prefs, aside.details')) if (e.scrollWidth > e.clientWidth + 1) r.push(`${e.className}: ${e.scrollWidth} > ${e.clientWidth}`);
        for (const e of document.querySelectorAll('.top button, .ribbon button, .rline-bar button, .under-head button, .rcap, .rlabel, .sheet button, .start button, h3, h4, label')) {
          const s = getComputedStyle(e);
          if (e.offsetParent && !e.closest('[inert]') && e.clientWidth && e.scrollWidth > e.clientWidth + 2 && s.display !== 'inline' && s.textOverflow !== 'ellipsis' && ![...e.children].some((c) => getComputedStyle(c).textOverflow === 'ellipsis' || getComputedStyle(c).overflow === 'hidden'))
            r.push(`cut: ${e.className} "${e.textContent.trim().slice(0, 40)}"`);
        }
        // what is pressed lying under something else of the same flow (a menu, a sheet, a foot that stays in sight
        // cover what is under them, and may), a box too narrow for its value, words a letter wide, a list open with
        // no row of it in sight
        const lifted = (e, of) => {
          for (let a = e; a && !a.contains(of); a = a.parentElement) if (getComputedStyle(a).position !== 'static') return true;
          return false;
        };
        for (const e of document.querySelectorAll('button, select, input')) {
          if (!e.offsetParent || e.closest('[inert]')) continue;
          const b = e.getBoundingClientRect();
          const name = `${e.className || e.tagName.toLowerCase()} "${(e.textContent.trim() || e.value || '').slice(0, 20)}"`;
          if (e.tagName === 'SELECT' && b.width < 28) r.push(`narrow: ${name} ${Math.round(b.width)} px`);
          for (const k of [0.15, 0.5, 0.85]) {
            const o = document.elementFromPoint(b.left + b.width * k, b.top + b.height / 2);
            if (o && !e.contains(o) && !o.contains(e) && !lifted(o, e)) {
              r.push(`covered: ${name} by "${o.textContent.trim().slice(0, 20)}"`);
              break;
            }
          }
        }
        for (const e of document.querySelectorAll('span, p, td, b, label, h4')) {
          const words = [...e.childNodes].some((c) => c.nodeType === 3 && c.textContent.trim().length > 8);
          if (words && e.offsetParent && !e.closest('[inert]') && e.offsetWidth < 48 && e.offsetHeight > 80) r.push(`a letter wide: "${e.textContent.trim().slice(0, 20)}" ${e.offsetWidth} x ${e.offsetHeight}`);
        }
        for (const e of document.querySelectorAll('.upanel.front .lbody')) if (e.offsetParent && e.scrollHeight > 0 && e.clientHeight < 40) r.push(`list: no row in sight (${e.clientHeight} px)`);
        // the band: one group over another, or a group cut at the band's end
        const g = [...document.querySelectorAll('[data-band-row] > *')].map((e) => e.getBoundingClientRect());
        const row = document.querySelector('[data-band-row]')?.getBoundingClientRect();
        if (row && !document.querySelector('.ribbon.narrow')) {
          for (let i = 1; i < g.length; i++) if (g[i].left < g[i - 1].right - 1) r.push(`band: group ${i} over the one before`);
          if (g.length && g[g.length - 1].right > row.right + 1) r.push('band: the last group past its end');
        }
        return [...new Set(r)].slice(0, 10);
      });
      if (over.length) {
        found += over.length;
        console.log(`[${n} ${tag}] ${over.join(' | ')}`);
        // (on GitHub: said on the run's page too, where it is seen without fetching the pictures)
        if (process.env.GITHUB_ACTIONS) console.log(`::warning title=The screen's pictures, ${n} ${tag}::${over.join(' | ').replace(/%/g, '%25').replace(/\n/g, ' ')}`);
      }
      await p.screenshot({ path: path.join(out, `${n}-${tag}.png`) });
    };

    // the start: one Capture; the demo open: what it captures with said, the band of Capture, the device's lines in
    // the table below; a group opened (a list on a desktop, a sheet on a phone); a capture made
    if (want('start')) {
      const p = await open('', false);
      await shot(p, 'start');
      // (nothing open: what cannot be used is greyed and says why; the list below says what it is for)
      if (!phone) {
        await tab(p, 'tools');
        await shot(p, 'start-nothing-open-tools');
        await tab(p, 'capture');
      }
      // (the first device of the start screen's list chosen: its steps there, "Capture" no longer greyed; "Try the
      // demo" would capture at once)
      await press(p, '[data-start-device]');
      await p.waitForFunction('!!window.__wsk.state()?.quick_ready', { timeout: 30000, polling: 200 }).catch(() => console.log(`[${tag}] the demo did not open`));
      await shot(p, 'start-demo');
      await p.evaluate(() => {
        const d = document.querySelector('[data-folded="start-trigger"]');
        if (d) d.open = true;
        d?.scrollIntoView({ block: 'center' });
      });
      await shot(p, 'start-trigger-lines');
      if (phone) {
        // (the band folded at first: its groups' buttons are there once it is open)
        await tab(p, 'capture');
        await press(p, '[data-group-fold="how"]');
        await shot(p, 'start-sheet-how');
        await press(p, '[data-sheet-close]');
        await press(p, '[data-group-fold="lines"]');
        await shot(p, 'start-sheet-lines');
        await press(p, '[data-sheet-close]');
      } else {
        await press(p, '[data-field-open="device"]');
        await shot(p, 'start-device-list');
        await p.keyboard.press('Escape');
        // (the capture's settings: under "More" on the band; asked here as the palette asks)
        await p.evaluate(() => window.__wsk.showPanel('capture'));
        await shot(p, 'start-settings-dropped');
        await press(p, '[data-drop-close]');
      }
      await press(p, '[data-under="channels"]');
      await shot(p, 'start-lines-table');
      await press(p, '.top [data-capture]');
      await p.waitForFunction('!!window.__wsk.state()?.doc && !window.__wsk.state()?.busy', { timeout: 90000, polling: 200 }).catch(() => console.log(`[${tag}] not captured`));
      await shot(p, 'captured');
      await p.browserContext().close();
    }

    // a recording of voltages alone: the digital lines found under the analog ones, the thresholds as dashes, the card
    if (want('analog')) {
      const p = await open('&file=files/analog/i2c_voltages.wireskein', true);
      await shot(p, 'analog');
      const at = await p.evaluate(() => { const a = window.__wsk.areas(1); const r = document.querySelector('.canvas-box').getBoundingClientRect(); return [r.left + 40, r.top + a.lanes_top + 9]; });
      await p.mouse.click(at[0], at[1]);
      await p.waitForFunction('!!document.querySelector("[data-chan-card]")', { timeout: 5000 }).catch(() => console.log(`[${tag}] no card`));
      await shot(p, 'analog-card');
      await p.browserContext().close();
    }

    // a recording: each tab of the ribbon, the band folded and unfolded by a tab, the menus, what drops below the band
    if (want('tabs') || want('lists') || want('lanes') || want('settings') || want('free')) {
      const p = await open('&file=files/examples/mixed-1.wireskein', true);
      if (want('tabs')) {
        for (const name of ['capture', 'analysis', 'tools', 'view']) {
          await tab(p, name);
          await shot(p, `tab-${name}`);
          // (a folded group opened, and "More": the rest of the tab)
          if (!phone && (await p.$('[data-band-row] [data-group-fold]'))) {
            await press(p, '[data-band-row] [data-group-fold]');
            await shot(p, `tab-${name}-group-open`);
            await p.keyboard.press('Escape');
          }
          if (!phone && (await p.$('[data-band-more]'))) {
            await press(p, '[data-band-more]');
            await shot(p, `tab-${name}-more`);
            await p.keyboard.press('Escape');
          }
        }
        // a channel's name pressed on its label: its card at the label (a phone: a sheet from below); then several
        await tab(p, 'view');
        const label = async (ctrl) => {
          const at = await p.evaluate(() => { const a = window.__wsk.areas(1); const r = document.querySelector('.canvas-box').getBoundingClientRect(); return [r.left + 40, r.top + a.lanes_top + 9]; });
          if (ctrl) await p.keyboard.down('Control');
          await p.mouse.click(at[0], at[1]);
          if (ctrl) await p.keyboard.up('Control');
          await p.waitForFunction('!!document.querySelector("[data-chan-card]")', { timeout: 5000 }).catch(() => console.log(`[${tag}] no card`));
        };
        await label(false);
        await shot(p, 'channel-card-one');
        await p.evaluate(() => { const s = window.__wsk.state(); const keys = s.lane_marks.slice(0, 3).map((m) => m.key); return window.__wsk.cmd({ PickChannels: { keys } }).then(() => window.__wsk.cmd({ Screen: { Card: true } })); });
        await p.waitForFunction('(document.querySelector("[data-chan-card]")?.dataset.chanCard ?? "").includes(" ")', { timeout: 5000 }).catch(() => {});
        await shot(p, 'channel-card-several');
        await p.evaluate(() => window.__wsk.cmd({ Screen: { Card: false } }).then(() => window.__wsk.cmd({ PickChannels: { keys: [] } })));
        await tab(p, 'analysis');
        // (all of the results: asked as a key or the palette asks, wherever its button is folded to)
        await p.evaluate(() => window.__wsk.showPanel('summary'));
        await shot(p, 'dropped-results');
        await press(p, '[data-drop-close]');
        await press(p, '[data-ribbon-fold]');
        await shot(p, 'ribbon-folded');
        // (a tab pressed unfolds the band: the waveform moves down, nothing is laid over it)
        await tab(p, 'tools');
        await shot(p, 'ribbon-unfolded-by-tab');
        await press(p, '.top [data-menu="all"]');
        await press(p, '.menu-pop [data-menu="menu.view"]');
        await shot(p, 'menu');
        await p.keyboard.press('Escape');
      }
      if (want('lists')) {
        await tab(p, 'analysis');
        await core(p, { Screen: { Bottom: 'results' } });
        await press(p, '[data-pick-bus]');
        await shot(p, 'list-results-bus-chosen');
        // an I2C transaction chosen with its words drawn: the band over its time, and the frame on the bus's row
        {
          const i2c = await p.evaluate(() => { const cs = window.__wsk.state().claims?.claims ?? []; return cs.findIndex((c) => c.protocol === 'i2c'); });
          if (i2c >= 0) {
            const id = await p.evaluate(() => window.__wsk.state().lists[0].id);
            await core(p, { ListShow: { list: id, claim: i2c, layer: 0 } });
            const n = await p.evaluate(() => window.__wsk.state().doc.n_ticks);
            await core(p, { ShowRange: { t0: 0, t1: n / 40 } });
            await core(p, { SelectItem: { item: { claim: i2c, layer: 0, row: 1 }, from: null } });
            await shot(p, 'list-item-chosen');
            await press(p, '.upanel.front [data-list-columns]');
            await shot(p, 'list-columns');
            await press(p, '.upanel.front [data-list-columns]');
          }
        }
        // what the list shows, chosen in steps: another bus's chip, a layer's button, the candidates' side, and
        // (where the chips find no room) every bus under "N more"
        {
          const pick = () => p.evaluate(() => window.__wsk.state().lists?.[0]?.pick ?? null);
          const pk = await pick();
          const other = pk?.buses.find((b) => b.sure && !b.on);
          if (other) await core(p, other.cmd);
          const layer = (await pick())?.layers.find((l) => !l.on);
          if (layer) await core(p, layer.cmd);
          await shot(p, 'list-pick-bus-layer');
          const side = (await pick())?.sides.find((s) => !s.on);
          if (side) {
            await core(p, side.cmd);
            await shot(p, 'list-pick-candidates');
            const back = (await pick())?.sides.find((s) => !s.on);
            if (back) await core(p, back.cmd);
          }
          if (await p.evaluate(() => !!document.querySelector('.upanel.front [data-pick-more]'))) {
            await press(p, '.upanel.front [data-pick-more]');
            await shot(p, 'list-pick-more');
            await p.keyboard.press('Escape');
          }
        }
        await press(p, '[data-under="channels"]');
        await shot(p, 'list-channels');
        for (const k of await p.evaluate(() => [...document.querySelectorAll('[data-chan-row]')].slice(0, 3).map((e) => e.dataset.chanRow))) await press(p, `[data-pick="${k}"]`);
        await shot(p, 'list-channels-ticked');
        await press(p, '[data-pick-all]');
        await press(p, '[data-pick-all]');
        await press(p, '[data-under="claims"]');
        await shot(p, 'list-buses');
        // a results list read as text: a bus with bytes chosen by its chip, then "text" (its own text view, no tab)
        {
          await core(p, { Screen: { Bottom: 'results' } });
          const pick = () => p.evaluate(() => window.__wsk.state().lists?.[0]?.pick ?? null);
          const was = (await pick())?.buses.find((b) => b.on);
          for (const b of (await pick())?.buses ?? []) {
            await core(p, b.cmd);
            if ((await pick())?.modes?.[1]?.enabled) break;
          }
          await shot(p, 'list-results-table');
          if ((await pick())?.modes?.[1]?.enabled) {
            await press(p, '.upanel.front [data-pick-mode="text"]');
            await p.waitForFunction('!!document.querySelector(".upanel.front [data-term-owned]")', { timeout: 5000 }).catch(() => console.log(`[${tag}] no text view`));
            await shot(p, 'list-results-text');
            await press(p, '.upanel.front [data-pick-mode="table"]');
          }
          if (was) await core(p, was.cmd);
        }
        await p.evaluate(() => window.__wsk.showPanel('stats'));
        await shot(p, 'list-tool-stats');
        if (phone) {
          await press(p, '[data-under="detail"]');
          await shot(p, 'list-chosen');
        }
        await press(p, '[data-under-toggle]');
        await shot(p, 'lists-folded');
        await press(p, '[data-under-toggle]');
      }
      // lanes hidden (thin lanes of their names, the eye drawn closed), the thin lanes left out (said on the line of
      // results), and more lanes than the view holds (said at the top and the foot of the labels, a bar at the right)
      if (want('lanes')) {
        await tab(p, 'view');
        const keys = await p.evaluate(() => window.__wsk.state().lane_marks.slice(1, 3).map((m) => m.key));
        await core(p, { EditChannels: { keys, edit: { Shown: false } } });
        await shot(p, 'lanes-thin');
        await core(p, { OmitHidden: true });
        await shot(p, 'lanes-hidden-out');
        await core(p, { OmitHidden: false });
        await core(p, { EditChannels: { keys, edit: { Shown: true } } });
        await core(p, { SetLaneScale: { scale: 4 } });
        await shot(p, 'lanes-more-below');
        await press(p, '[data-lanes-more="below"]');
        await shot(p, 'lanes-more-above');
        await core(p, { SetLaneScale: { scale: null } });
        // where a clocked bus took its bits: arrows on its clock's lane, zoomed on its first clocks; then turned off
        {
          const bus = await p.evaluate(() => (window.__wsk.state().claims?.claims ?? []).map((c) => c.reads).find((r) => r && r.head.length >= 9) ?? null);
          const a = await p.evaluate(() => window.__wsk.areas(1));
          const box = await (await p.$('.canvas-box'))?.boundingBox();
          if (bus && a && box) {
            const width = box.width - a.plot_l;
            const n = await p.evaluate(() => window.__wsk.state().doc.n_ticks);
            const pitch = (bus.head[8] - bus.head[0]) / 8;
            await core(p, { SetViewport: { t0: bus.head[0] - 3 * pitch, tpp: (14 * pitch) / width, width } });
            await shot(p, 'read-marks');
            await core(p, { ReadMarks: false });
            await shot(p, 'read-marks-off');
            await core(p, { ReadMarks: true });
            await core(p, { SetViewport: { t0: 0, tpp: n / width, width } });
          }
        }
      }
      if (want('settings')) {
        await press(p, '.top [data-open-settings]');
        await shot(p, 'settings');
        for (const k of ['analysis', 'keys', 'about']) {
          await press(p, `[data-page="${k}"]`);
          await shot(p, `settings-${k}`);
        }
        await press(p, '.top [data-open-settings]');
      }
      if (want('free') && !phone) {
        await tab(p, 'view');
        // (the arrangement: under "More" of the View tab)
        if (!(await p.$('[data-fixed]'))) await press(p, '[data-band="view"] [data-band-more]');
        await press(p, '[data-fixed]');
        await p.waitForFunction('!!document.querySelector(".dock .canvas-box")', { timeout: 20000, polling: 200 }).catch(() => console.log(`[${tag}] no dock`));
        await p.keyboard.press('Escape');
        await shot(p, 'free');
      }
      await p.browserContext().close();
    }

    // ranges and markers (docs/design.md §6.1): two markers put, the view narrowed to the first one's stretch (the
    // line of results and the overview say so in words), the markers' table below, a marker hidden
    if (want('ranges')) {
      const p = await open('&synth=1e6', true);
      const n = await p.evaluate(() => window.__wsk.state().doc.n_ticks);
      await core(p, { AddMarker: { t: Math.round(n * 0.3), name: 'start of the frame' } });
      await core(p, { AddMarker: { t: Math.round(n * 0.6), name: 'end' } });
      await p.evaluate(() => window.__wsk.showPanel('markers'));
      await shot(p, 'markers-table');
      await core(p, { Narrow: { Marker: 1 } });
      await shot(p, 'range-narrowed');
      await tab(p, 'view');
      await shot(p, 'range-narrowed-view-tab');
      await core(p, 'ShowWhole');
      await core(p, { HideMarker: { id: 2, hidden: true } });
      await shot(p, 'marker-hidden');
      await p.browserContext().close();
    }

    // a capture running: the line of results says how it goes (the demo is made at once: a picture only where it
    // is still running when taken), and a recording with losses: the problems on the line
    if (want('problems')) {
      const p = await open('&file=files/uart_truth/uart_C_baud_offset.wireskein', true);
      await shot(p, 'line-uart');
      await p.browserContext().close();
    }
  }
await browser.close();
server.kill();
console.log(found ? `${found} things to look at (printed above)` : 'nothing out of its room');
process.exit(0);
