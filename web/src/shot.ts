// A picture of a wave view as PNG, as the desktop app's `GET /api/screenshot` makes one: the tab's core worker draws
// a view of its own (crates/wireskein-view-wasm core.rs `shot`: the range and size asked for, the user's views left
// as they are) and gives its display list; it is painted here on a 2D canvas (the shapes as the GPU draws them, the
// texts as the panel writes them), so it needs no GPU, works for a tab behind and while the page is hidden.

import { charWidth, dark, requestTab, st, tabKeyAt, waveSize, activeKey } from './core';
import { DARK, LIGHT, cssColor } from './gpu';
import { drawTexts } from './wave';
import type { FrameJson } from './protocol';

export interface ShotAsk {
  /** a tab (an index of the tabs; the one in front by default) */
  tab?: number;
  /** a wave view's id (the focused one by default) */
  view?: number;
  /** a range: ticks, or times typed on the time base ("1ms") */
  t0?: number;
  t1?: number;
  from?: string;
  to?: string;
  /** the size in CSS px (as the view is shown, else 1200 x 600) */
  width?: number;
  height?: number;
  /** pixels a CSS px (0.5 to 4; the screen's) */
  scale?: number;
}

const MAX_SIDE = 8192;

/** The display list painted: instances of 8 floats [x0, y0, x1, y1, color, alpha, kind, width] (gpu.ts). */
export function paint(c: CanvasRenderingContext2D, inst: Float32Array, fj: FrameJson, w: number, h: number) {
  const pal = dark() ? DARK : LIGHT;
  c.fillStyle = pal.bg;
  c.fillRect(0, 0, w, h);
  c.lineCap = 'butt';
  for (let i = 0; i + 8 <= inst.length; i += 8) {
    const [x0, y0, x1, y1, color, alpha, kind, width] = inst.subarray(i, i + 8);
    c.globalAlpha = alpha;
    if (kind < 0.5) {
      c.fillStyle = cssColor(color, pal);
      c.fillRect(Math.min(x0, x1), Math.min(y0, y1), Math.abs(x1 - x0), Math.abs(y1 - y0));
    } else {
      c.strokeStyle = cssColor(color, pal);
      c.lineWidth = width;
      c.beginPath();
      c.moveTo(x0, y0);
      c.lineTo(x1, y1);
      c.stroke();
    }
  }
  c.globalAlpha = 1;
  drawTexts(c, fj, w, h, false);
}

/** A wave view as a PNG (`image/png` Blob). Rejected with the core's reason (no recording open, no such view). */
export async function screenshot(ask: ShotAsk = {}): Promise<Blob> {
  const key = tabKeyAt(ask.tab);
  if (key === null) throw new Error(`no tab ${ask.tab}`);
  const front = key === activeKey();
  const focused = front ? (st()?.views ?? []).find((v: { focus: boolean }) => v.focus)?.id : undefined;
  const shown = front ? waveSize(ask.view ?? focused ?? 1) : null;
  const scale = Math.min(Math.max(ask.scale ?? (window.devicePixelRatio || 1), 0.5), 4);
  const w = Math.min(Math.max(ask.width ?? shown?.w ?? 1200, 200), MAX_SIDE / scale);
  const h = Math.min(Math.max(ask.height ?? shown?.h ?? 600, 80), MAX_SIDE / scale);
  const q = new URLSearchParams();
  for (const k of ['t0', 't1', 'from', 'to'] as const) if (ask[k] !== undefined && ask[k] !== null) q.set(k, String(ask[k]));
  const r = await requestTab<{ ok: boolean; error?: string; inst?: Float32Array; json?: string }>(key, {
    t: 'shot',
    view: ask.view,
    query: q.toString(),
    w,
    h,
    charPx: charWidth(),
  });
  if (!r.ok || !r.inst || !r.json) throw new Error(r.error ?? 'not drawn');
  const fj = JSON.parse(r.json) as FrameJson;
  const canvas = document.createElement('canvas');
  canvas.width = Math.round(w * scale);
  canvas.height = Math.round(h * scale);
  const c = canvas.getContext('2d')!;
  c.setTransform(scale, 0, 0, scale, 0, 0);
  paint(c, r.inst, fj, w, h);
  return new Promise((res, rej) => canvas.toBlob((b) => (b ? res(b) : rej(new Error('no PNG'))), 'image/png'));
}
