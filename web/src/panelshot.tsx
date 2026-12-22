// A picture of a panel as PNG, as the desktop app's `GET /api/screenshot?panel=NAME` makes one (the same names, the
// same refusal of another): the panel's content mounted on its own away from the screen at the size asked (800 x 600
// CSS px unless given; the one shown on the screen, if any, stays as it is and keeps its tool on), left to take the
// core's state for a few passes (a tool turned on, the persistence's grid asked for its size), then copied (the
// canvases as images, the fields' values) into an SVG's foreignObject with the page's style sheets and painted on a
// 2D canvas. A tab behind is brought to the front for it and the one in front before brought back (its panels read the
// state, the lists and the frames the screen takes from the tab in front: shown on the screen while the picture is
// made); one picture at a time.

import { render } from '@solidjs/web';
import { frontStateNow, st, switchTab, t, tabKeyAt, tabsInfo } from './core';
import { PANELS, type Single } from './kinds';
import { TerminalPanel } from './terminal';

/** The panels' names, in the desktop app's order (`Tab::SINGLE`'s `api_name`), and `terminal-ID`. */
export const PANEL_NAMES: Single[] = [
  'summary', 'measure', 'markers', 'channels', 'claims', 'search', 'jobs', 'info', 'run', 'decode', 'keys', 'capture', 'perf',
  'compare', 'stats', 'periods', 'pattern', 'analysis', 'delays', 'spectrum', 'xy', 'persist', 'auto', 'detail', 'tools', 'drafts',
];

/** A refusal with the status the API answers. */
export class ShotError extends Error {
  constructor(
    public status: number,
    message: string,
  ) {
    super(message);
  }
}

export interface PanelAsk {
  tab?: number;
  /** a name of `PANEL_NAMES` or `terminal-ID` */
  panel: string;
  /** CSS px (800 x 600 unless given) */
  width?: number;
  height?: number;
  /** pixels a CSS px (0.5 to 4; the screen's) */
  scale?: number;
}

const MAX_SIDE = 8192;
const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));

/** What a name asks for: a panel's content, or a terminal; a ShotError (400, the names) for another. */
function parse(name: string): { single: Single } | { term: number } {
  const n = name.trim();
  if ((PANEL_NAMES as string[]).includes(n)) return { single: n as Single };
  const m = /^terminal-(\d+)$/.exec(n);
  if (m) return { term: Number(m[1]) };
  throw new ShotError(400, `panel: one of ${PANEL_NAMES.join(', ')}, terminal-ID (not ${name})`);
}

/** A copy of `el` to draw outside the page: each canvas as an image of what it shows, each field with its value. */
function snapshot(el: HTMLElement): HTMLElement {
  const copy = el.cloneNode(true) as HTMLElement;
  const from = [el, ...el.querySelectorAll('*')];
  const to = [copy, ...copy.querySelectorAll('*')];
  for (let i = 0; i < from.length; i++) {
    const a = from[i];
    const b = to[i];
    if (a instanceof HTMLCanvasElement) {
      const img = document.createElement('img');
      for (const at of a.attributes) if (at.name !== 'width' && at.name !== 'height') img.setAttribute(at.name, at.value);
      const r = a.getBoundingClientRect();
      img.style.width = `${r.width}px`;
      img.style.height = `${r.height}px`;
      try {
        img.src = a.toDataURL('image/png');
      } catch {
        /* a canvas that cannot be read: left empty */
      }
      b.replaceWith(img);
    } else if (a instanceof HTMLInputElement) {
      if (a.type === 'checkbox' || a.type === 'radio') {
        if (a.checked) b.setAttribute('checked', '');
        else b.removeAttribute('checked');
      } else b.setAttribute('value', a.value);
    } else if (a instanceof HTMLTextAreaElement) b.textContent = a.value;
    else if (a instanceof HTMLSelectElement) {
      const opts = (b as HTMLSelectElement).options;
      for (let j = 0; j < opts.length; j++) {
        if (j === a.selectedIndex) opts[j].setAttribute('selected', '');
        else opts[j].removeAttribute('selected');
      }
    }
  }
  return copy;
}

/** The page's style rules as one text (a sheet that cannot be read is left out). */
function styleText() {
  const out: string[] = [];
  for (const s of document.styleSheets) {
    try {
      for (const r of s.cssRules) out.push(r.cssText);
    } catch {
      /* another origin's */
    }
  }
  return out.join('\n').replaceAll(']]>', ']]\\>');
}

/** The pictures one after another (a tab brought to the front for one is not switched by another). */
let queue: Promise<unknown> = Promise.resolve();

/** A panel of a tab (the one in front unless given) as a PNG (`image/png` Blob); a ShotError for another name (400)
 * or no such tab (404). A tab behind is brought to the front while it is made, then the one in front before. */
export async function panelShot(ask: PanelAsk): Promise<Blob> {
  const what = parse(ask.panel);
  const key = tabKeyAt(ask.tab);
  if (key === null) throw new ShotError(404, `no tab ${ask.tab}`);
  const run = queue.then(() => shotOf(key, what, ask));
  queue = run.catch(() => {});
  return run;
}

async function shotOf(key: number, what: { single: Single } | { term: number }, ask: PanelAsk): Promise<Blob> {
  const back = tabKeyAt() as number;
  if (key !== back) {
    switchTab(key);
    await frontStateNow();
  }
  try {
    return await shotInFront(what, ask);
  } finally {
    // the one in front before brought back, unless the user switched meanwhile or it is gone
    if (key !== back && tabKeyAt() === key && tabsInfo().some((x) => x.key === back)) switchTab(back);
  }
}

async function shotInFront(what: { single: Single } | { term: number }, ask: PanelAsk): Promise<Blob> {
  const scale = Math.min(Math.max(ask.scale ?? (window.devicePixelRatio || 1), 0.5), 4);
  const w = Math.round(Math.min(Math.max(ask.width ?? 800, 40), MAX_SIDE / scale));
  const h = Math.round(Math.min(Math.max(ask.height ?? 600, 40), MAX_SIDE / scale));
  const host = document.createElement('div');
  host.className = 'panel';
  host.dataset.panelShot = ask.panel;
  Object.assign(host.style, { position: 'fixed', left: '-30000px', top: '0', width: `${w}px`, height: `${h}px`, overflow: 'hidden', pointerEvents: 'none' });
  document.body.appendChild(host);
  let dispose: (() => void) | null = null;
  try {
    if ('single' in what) {
      const C = PANELS[what.single];
      dispose = render(
        () => (
          <div class="pad">
            <C />
          </div>
        ),
        host,
      );
    } else {
      const id = what.term;
      dispose = render(
        () =>
          (st()?.terminals ?? []).some((x: { id: number }) => x.id === id) ? (
            <TerminalPanel term={id} shot />
          ) : (
            <div class="pad">
              <p class="dim">{t('term.none')}</p>
            </div>
          ),
        host,
      );
    }
    // the state taken a few times (the commands the panel sent on the way run in between), and the jobs they
    // started waited for (10 s at most)
    for (let i = 0; i < 4; i++) {
      await wait(30);
      await frontStateNow();
    }
    for (let i = 0; i < 100 && st()?.busy; i++) {
      await wait(100);
      await frontStateNow();
    }
    await wait(30);
    const copy = snapshot(host);
    const body = getComputedStyle(document.body);
    Object.assign(copy.style, { position: 'static', left: '0', width: `${w}px`, height: `${h}px`, overflow: 'hidden', font: body.font, color: body.color, background: body.backgroundColor });
    const theme = document.documentElement.dataset.theme ?? 'dark';
    const svg =
      `<svg xmlns="http://www.w3.org/2000/svg" width="${w}" height="${h}" data-theme="${theme}">` +
      `<style><![CDATA[${styleText()}]]></style>` +
      `<foreignObject x="0" y="0" width="${w}" height="${h}">${new XMLSerializer().serializeToString(copy)}</foreignObject></svg>`;
    const img = new Image();
    img.src = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;
    await img.decode();
    const canvas = document.createElement('canvas');
    canvas.width = Math.round(w * scale);
    canvas.height = Math.round(h * scale);
    const c = canvas.getContext('2d')!;
    c.drawImage(img, 0, 0, canvas.width, canvas.height);
    return await new Promise((res, rej) => canvas.toBlob((b) => (b ? res(b) : rej(new Error('no PNG'))), 'image/png'));
  } finally {
    dispose?.();
    host.remove();
  }
}
