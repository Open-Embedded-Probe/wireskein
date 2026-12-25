// The web app's automation for scripts in the page (a browser's console, a test driver such as Puppeteer or
// Playwright, an extension): `window.wireskein`, the desktop app's automation API (docs/interface.md §7.1) without a
// network. The requests about a session are answered by the core itself (crates/wireskein-view remote.rs, in the
// tab's worker: the same answers as the desktop's); the screen answers those about the tabs, the events and the
// picture. A page cannot serve, so other programs reach it only through such a driver.
//
//   await wireskein.request('GET', '/api/state')                     -> {status, body}
//   await wireskein.command({ShowRange: {t0: 0, t1: 1000}})          -> the outcome (as POST /api/command)
//   await wireskein.command({Analyze: {hints: {}}}, {wait: true})    -> once the jobs are done, what they made
//   const png = await wireskein.screenshot({from: '1ms', to: '2ms', width: 800})   -> a Blob (image/png)
//   const p = await wireskein.panelShot({panel: 'persist', width: 600})            -> a panel's (as ?panel=)
//   wireskein.on('analysis', (e) => ...)                             -> as they come (also a `wireskein-event`)
//   await wireskein.events({since: 0, kinds: ['marker'], timeout: 10})

import { closeTab, cmd, detachTab, moveTab, newTab, renameTab, requestDraw, requestTab, st, switchTab, tabKeyAt, tabsInfo, uiAction } from './core';
import { KINDS, eventsSince, on } from './events';
import { screenshot, type ShotAsk } from './shot';
import { ShotError, panelShot, type PanelAsk } from './panelshot';
import { download, openFile, openUrl } from './files';

export interface Answer {
  status: number;
  body: unknown;
}

const API = 1;

function query(q: Record<string, unknown> | undefined): string {
  const p = new URLSearchParams();
  for (const [k, v] of Object.entries(q ?? {})) {
    if (v === undefined || v === null) continue;
    p.set(k, Array.isArray(v) ? v.join(',') : String(v));
  }
  return p.toString();
}

const err = (status: number, error: string): Answer => ({ status, body: { ok: false, error } });

/** A request as the desktop app's API takes it: `path` with its query (`/api/rows?claim=0&layer=1`), or `opts.query`;
 * `opts.body` the JSON (an object, sent as JSON); `opts.tab` a tab's index. A picture (`/api/screenshot`) answers a
 * Blob as its body. */
async function request(method: string, path: string, opts: { query?: Record<string, unknown>; body?: unknown; tab?: number } = {}): Promise<Answer> {
  method = method.toUpperCase();
  const [p, q0] = path.split('?', 2);
  const params = new URLSearchParams(q0 ?? '');
  for (const [k, v] of new URLSearchParams(query(opts.query))) params.set(k, v);
  const tabIndex = opts.tab ?? (params.has('tab') ? Number(params.get('tab')) : undefined);
  params.delete('tab');
  const key = tabKeyAt(tabIndex);
  if (key === null) return err(404, `no tab ${tabIndex}`);
  const body = opts.body as Record<string, unknown> | undefined;
  switch (`${method} ${p}`) {
    case 'GET /api/info': {
      const tabs = tabsInfo();
      return { status: 200, body: { app: 'wireskein-web', api: API, tabs: tabs.length, front: tabs.findIndex((x) => x.front), lang: st()?.lang ?? 'en', events: KINDS } };
    }
    case 'GET /api/tabs':
      return { status: 200, body: tabsInfo() };
    case 'POST /api/tab':
      return tabRequest(body ?? {});
    case 'POST /api/open': {
      const url = body?.url ?? body?.path;
      if (typeof url !== 'string') return err(400, 'url: the recording to fetch (a page has no paths)');
      await openUrl(url, Number(body?.part ?? 0));
      return { status: 200, body: { ok: true, tabs: tabsInfo() } };
    }
    case 'GET /api/screenshot': {
      // a panel (`panel=persist`, ...): mounted on its own at the size asked (800 x 600 unless given)
      if (params.has('panel')) {
        const pa: PanelAsk = { tab: tabIndex, panel: params.get('panel')! };
        for (const k of ['width', 'height', 'scale'] as const) {
          if (!params.has(k)) continue;
          const x = Number(params.get(k));
          if (!(Number.isFinite(x) && x > 0)) return err(400, `${k}: a positive number`);
          pa[k] = x;
        }
        try {
          return { status: 200, body: await panelShot(pa) };
        } catch (e) {
          return err(e instanceof ShotError ? e.status : 409, String((e as Error).message ?? e));
        }
      }
      const ask: ShotAsk = { tab: tabIndex };
      for (const k of ['view', 't0', 't1', 'width', 'height', 'scale'] as const) if (params.has(k)) ask[k] = Number(params.get(k));
      for (const k of ['from', 'to'] as const) if (params.has(k)) ask[k] = params.get(k)!;
      try {
        return { status: 200, body: await screenshot(ask) };
      } catch (e) {
        return err(409, String((e as Error).message ?? e));
      }
    }
    case 'GET /api/events': {
      const since = params.has('since') ? Number(params.get('since')) : null;
      const kinds = params.get('kinds')?.split(',').filter(Boolean) ?? null;
      const bad = kinds?.find((k) => !KINDS.includes(k));
      if (bad) return err(400, `no kind ${bad} (${KINDS.join(', ')})`);
      const timeout = Math.min(Math.max(Number(params.get('timeout') ?? 30), 0), 300);
      return { status: 200, body: { ok: true, ...(await eventsSince(since, kinds, timeout)) } };
    }
  }
  // the session's: the core answers
  const r = await requestTab<{ status: number; body: unknown; ui?: unknown[] }>(key, {
    t: 'api',
    method,
    path: p,
    query: params.toString(),
    body: body === undefined ? '' : JSON.stringify(body),
    timeout: typeof body?.timeout === 'number' ? body.timeout : undefined,
  }).catch((e: Error) => ({ ...err(409, e.message), ui: undefined }));
  // what only the screen does (a panel brought forward): for the tab in front, drawn again with the state it left (a
  // frame brings the panels' state too)
  if (key === tabKeyAt()) {
    for (const a of r.ui ?? []) uiAction(a);
    requestDraw();
  }
  return { status: r.status, body: r.body };
}

async function tabRequest(b: Record<string, unknown>): Promise<Answer> {
  const keyOf = (i: unknown) => (typeof i === 'number' ? tabKeyAt(i) : null);
  if (b.new) await newTab();
  else if ('switch' in b) {
    const k = keyOf(b.switch);
    if (k === null) return err(404, `no tab ${b.switch}`);
    switchTab(k);
  } else if ('close' in b) {
    const k = keyOf(b.close);
    if (k === null) return err(404, `no tab ${b.close}`);
    await closeTab(k);
  } else if ('rename' in b) {
    const k = keyOf(b.rename);
    if (k === null) return err(404, `no tab ${b.rename}`);
    renameTab(k, typeof b.name === 'string' ? b.name : null);
  } else if ('move' in b) {
    const k = keyOf(b.move);
    if (k === null || typeof b.to !== 'number') return err(400, 'move: a tab and `to`');
    moveTab(k, b.to);
  } else if ('detach' in b) {
    const k = keyOf(b.detach);
    if (k === null) return err(404, `no tab ${b.detach}`);
    const r = detachTab(k);
    if (r === 'no-url') return err(409, 'only a recording opened from a URL opens in a new window');
  } else return err(400, 'new, switch, close, rename, move or detach');
  return { status: 200, body: { ok: true, tabs: tabsInfo() } };
}

/** What a request answered, or thrown with its error when it failed. */
async function body(a: Promise<Answer>) {
  const r = await a;
  if (r.status >= 400) {
    const e = new Error((r.body as { error?: string })?.error ?? `status ${r.status}`) as Error & { answer?: Answer };
    e.answer = r;
    throw e;
  }
  return r.body;
}

export const api = {
  version: API,
  request,
  info: () => body(request('GET', '/api/info')),
  tabs: () => body(request('GET', '/api/tabs')),
  state: (tab?: number) => body(request('GET', '/api/state', { tab })),
  claims: (tab?: number) => body(request('GET', '/api/claims', { tab })),
  rows: (q: Record<string, unknown>, tab?: number) => body(request('GET', '/api/rows', { query: q, tab })),
  measure: (q: Record<string, unknown> = {}, tab?: number) => body(request('GET', '/api/measure', { query: q, tab })),
  commands: () => body(request('GET', '/api/commands')),
  /** A core command or a list of them (as POST /api/command); `wait`: answered once the jobs it started are done. */
  command: (c: unknown, o: { wait?: boolean; timeout?: number; tab?: number } = {}) =>
    body(request('POST', '/api/command', { body: o.wait ? { command: c, wait: true, timeout: o.timeout } : c, tab: o.tab })),
  /** A recording fetched from a URL, or a File, opened (a tab of its own unless the one in front is empty). */
  open: async (what: string | File, part = 0) => {
    if (typeof what === 'string') await openUrl(what, part);
    else await openFile(what);
    return tabsInfo();
  },
  screenshot: (ask: ShotAsk = {}) => screenshot(ask),
  /** A panel of a tab as PNG (as `GET /api/screenshot?panel=`: the desktop app's names; a tab behind is brought to
   * the front while it is made). */
  panelShot: (ask: PanelAsk) => panelShot(ask),
  /** The picture saved as a download. */
  saveScreenshot: async (ask: ShotAsk = {}, name = 'wireskein-view.png') => download(name, await screenshot(ask), 'image/png'),
  events: (o: { since?: number; kinds?: string[]; timeout?: number } = {}) => eventsSince(o.since, o.kinds, o.timeout ?? 30),
  on,
  /** The core's command sent to the tab in front as the screen sends it (its outcome; no waiting). */
  apply: (c: unknown) => cmd(c as never),
};

declare global {
  interface Window {
    wireskein?: typeof api;
  }
}

/** `window.wireskein` set (main.tsx, once the app runs). */
export function installScriptApi() {
  window.wireskein = api;
}
