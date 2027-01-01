// A waveform panel: a bar (time base, linked, back, zoom, the view's close) over a canvas drawn by the GPU with a 2D
// canvas laid over it for the texts. What it draws is the core's frame (crates/wireskein-view-wasm paint.rs): the
// overview, ruler, lanes, markers, cursors and the pointer's pulse; the pointer's events go to the core as they come
// (input.rs turns them into commands). The panel keeps nothing of the model.

import { For, Show, createSignal, onSettled } from 'solid-js';
import { addWave, cmd, dark, perf, pointer, requestDraw, runId, setLastError, st, stateNow, t } from './core';
import { DARK, LIGHT, cssColor, makeRenderer, paletteFloats, type Renderer } from './gpu';
import type { FrameJson, LanesMore, Text } from './protocol';
import { setCardAt } from './chancard';
import { LaneHeight } from './laneheight';
import { showMenu, type MenuItem } from './menu';
import { download } from './files';
import { screenshot } from './shot';
import { SpanField } from './tools';
import { claimMenuItems } from './panels';
import { StartScreen } from './start';

/** The wave views shown in a panel (a view of the session is in one panel at most). */
const shown = new Set<number>();
export const viewShown = (id: number) => shown.has(id);

/** A view of the session for a new panel: one not shown yet, else a new one (`AddView`). */
let picking: Promise<unknown> = Promise.resolve();
export function viewForPanel(want: number | null): Promise<number> {
  // one at a time, each marked shown at once (two panels made together take two)
  const p = picking.then(async () => {
    const have: { id: number }[] = st()?.views ?? [{ id: 1 }];
    let id: number;
    if (want !== null && have.some((v) => v.id === want) && !shown.has(want)) id = want;
    else {
      const free = have.find((v) => !shown.has(v.id));
      if (free) id = free.id;
      else {
        await cmd('AddView');
        const s = await stateNow();
        id = s.views.find((v: { focus: boolean }) => v.focus)?.id ?? 1;
      }
    }
    shown.add(id);
    return id;
  });
  picking = p;
  return p;
}

const FONT = 'system-ui, -apple-system, "Segoe UI", "Noto Sans JP", "Yu Gothic UI", Meiryo, sans-serif';
const MONO = 'ui-monospace, SFMono-Regular, Menlo, Consolas, "Noto Sans Mono CJK JP", monospace';

// The texts' widths by font and text: most of a frame's texts are the last frame's (lanes' names, the annotations'
// values); measuring each again every frame was most of the texts' time. Dropped whole when it grows large.
const widthCache = new Map<string, number>();
document.fonts?.addEventListener('loadingdone', () => widthCache.clear());
function textWidth(c: CanvasRenderingContext2D, font: string, text: string) {
  const k = font + '\u0000' + text;
  let w = widthCache.get(k);
  if (w === undefined) {
    if (widthCache.size > 20000) widthCache.clear();
    w = c.measureText(text).width;
    widthCache.set(k, w);
  }
  return w;
}

/** The clips of the labels' column (the core's `Text`: 2 its width, 5 up to a channel's marks, 6 up to a row's eye). */
const LABEL_CLIPS = new Set([2, 5, 6]);

/** `text` in `font` as it fits in `room` px, cut with "…" ("" where not even two characters do). */
function cutText(c: CanvasRenderingContext2D, font: string, text: string, room: number): string {
  const all = [...text];
  let [lo, hi] = [0, all.length];
  while (lo < hi) {
    const n = (lo + hi + 1) >> 1;
    if (textWidth(c, font, `${all.slice(0, n).join('')}…`) <= room) lo = n;
    else hi = n - 1;
  }
  return lo < 2 ? '' : `${all.slice(0, lo).join('').trimEnd()}…`;
}

export function drawTexts(c: CanvasRenderingContext2D, fj: FrameJson, w: number, h: number, clear = true) {
  const pal = dark() ? DARK : LIGHT;
  const a = fj.areas;
  if (clear) c.clearRect(0, 0, w, h);
  const clips: [number, number, number, number][] = [
    [0, 0, w, h],
    [a.plot_l, a.lanes_top, w, h],
    [0, a.lanes_top, a.plot_l - 2, h],
    [0, 0, w, h],
    [a.plot_l, a.ruler_t, w, h],
    // a lane's label up to its marks (the trigger's, the eye)
    [0, a.lanes_top, a.label_r ?? a.plot_l - 2, h],
    // a bus's row's name up to its eye
    [0, a.lanes_top, a.row_r ?? a.plot_l - 2, h],
  ];
  let font = '';
  let clip = -1;
  // the right end of the text drawn before (a text whose align has AFTER, 9, starts its x from there)
  let right = 0;
  for (const tx of fj.texts as Text[]) {
    const [x0in, y, whole, color, align0, size, cl, maxw, bg] = tx;
    let text = whole;
    const after = align0 >= 9;
    const align = after ? align0 - 9 : align0;
    const x = after ? right + x0in : x0in;
    const f = `${Math.abs(size)}px ${size < 0 ? MONO : FONT}`;
    if (cl !== clip) {
      if (clip !== -1) c.restore();
      c.save();
      const r = clips[cl] ?? clips[0];
      c.beginPath();
      c.rect(r[0], r[1], r[2] - r[0], r[3] - r[1]);
      c.clip();
      clip = cl;
      // (the state put back has the font it was saved with)
      font = '';
    }
    if (f !== font) {
      c.font = f;
      font = f;
    }
    const many = text.includes('\n');
    const lines = many ? text.split('\n') : null;
    const lh = Math.abs(size) * 1.3;
    let tw = 0;
    if (lines) for (const l of lines) tw = Math.max(tw, textWidth(c, f, l));
    else tw = textWidth(c, f, text);
    if (maxw > 0 && tw > maxw) continue;
    const hz = align % 3;
    // a name in the labels' column with no room for all of it: cut with "…", not in the middle of a letter
    if (hz === 0 && !lines && LABEL_CLIPS.has(cl) && x + tw > clips[cl][2]) {
      text = cutText(c, f, text, clips[cl][2] - x);
      tw = text ? textWidth(c, f, text) : 0;
      if (!text) {
        right = x;
        continue;
      }
    }
    const vt = Math.floor(align / 3);
    const th = lh * (lines ? lines.length : 1);
    let x0 = hz === 0 ? x : hz === 1 ? x - tw / 2 : x - tw;
    let y0 = vt === 0 ? y : vt === 1 ? y - th / 2 : y - th;
    if (cl === 3) {
      // a tip: kept inside the panel
      x0 = Math.max(2, Math.min(x0, w - tw - 6));
      y0 = Math.max(2, Math.min(y0, h - th - 4));
    }
    if (bg !== null) {
      c.fillStyle = cssColor(bg, pal);
      const pad = cl === 3 ? 3 : 2;
      c.globalAlpha = cl === 3 ? 0.94 : 1;
      c.fillRect(x0 - pad, y0 - (cl === 3 ? pad : 0), tw + pad * 2, th + (cl === 3 ? pad * 2 : 0));
      c.globalAlpha = 1;
      if (cl === 3) {
        c.strokeStyle = pal.grid;
        c.strokeRect(x0 - pad + 0.5, y0 - pad + 0.5, tw + pad * 2 - 1, th + pad * 2 - 1);
      }
    }
    c.fillStyle = cssColor(color, pal);
    c.textBaseline = 'middle';
    if (lines) lines.forEach((l, i) => c.fillText(l, x0, y0 + lh * i + lh / 2));
    else c.fillText(text, x0, y0 + lh / 2);
    right = x0 + tw;
  }
  if (clip !== -1) c.restore();
}

export function WavePanel(props: { view: number; onClose?: () => void }) {
  const id = props.view;
  shown.add(id);
  let box!: HTMLDivElement;
  let gpuCanvas!: HTMLCanvasElement;
  let textCanvas!: HTMLCanvasElement;
  let renderer: Renderer | null = null;
  let textCtx: CanvasRenderingContext2D | null = null;
  let size = { w: 0, h: 0 };
  const view = () => (st()?.views ?? []).find((v: { id: number }) => v.id === id);
  const doc = () => st()?.doc;
  // what of the lanes is out of sight (the frame's `more`, kept when it changed): "▲ N more" and "▼ N more" over
  // the labels' column, and a thin bar at the right for where the view is among all its lanes
  const [more, setMore] = createSignal<{ m: LanesMore; top: number; left: number; room: number } | null>(null, { equals: (a, b) => JSON.stringify(a) === JSON.stringify(b) });
  const page = (dir: 1 | -1) => {
    const x = more();
    if (x) void cmd({ ScrollLanes: { view: id, dy: dir * x.m.page, room: x.room } });
  };

  const resize = () => {
    const r = box.getBoundingClientRect();
    const dpr = window.devicePixelRatio || 1;
    size = { w: Math.floor(r.width), h: Math.floor(r.height) };
    for (const c of [gpuCanvas, textCanvas]) {
      c.width = Math.max(1, Math.round(size.w * dpr));
      c.height = Math.max(1, Math.round(size.h * dpr));
      c.style.width = `${size.w}px`;
      c.style.height = `${size.h}px`;
    }
    // a canvas resized is cleared: drawn again
    requestDraw();
  };

  onSettled(() => {
    resize();
    const ro = new (box.ownerDocument.defaultView ?? window).ResizeObserver(() => resize());
    ro.observe(box);
    let gone = false;
    let unreg = () => {};
    (async () => {
      const r = await makeRenderer(gpuCanvas);
      if (gone) return r.dispose();
      renderer = r;
      // (what it draws with was lost: another in its place, on the same canvas)
      const again = async (was: Renderer) => {
        await was.lost;
        if (gone || renderer !== was) return;
        renderer = null;
        const next = await makeRenderer(gpuCanvas).catch(() => null);
        if (!next) return;
        if (gone) return next.dispose();
        renderer = next;
        requestDraw();
        void again(next);
      };
      void again(r);
      unreg = addWave({
        id,
        size: () => (renderer ? size : null),
        draw: (inst, fj) => {
          if (!renderer) return;
          const t0 = performance.now();
          const n = inst.length / 8;
          renderer.draw(inst, n, size.w, size.h, paletteFloats(dark() ? DARK : LIGHT));
          const c = (textCtx ??= textCanvas.getContext('2d')!);
          const dpr = window.devicePixelRatio || 1;
          c.setTransform(dpr, 0, 0, dpr, 0, 0);
          drawTexts(c, fj, size.w, size.h);
          // where the card of the channels chosen stands (the first one's lane, where the plot begins), in the window
          if (fj.open && fj.card) {
            const r = box.getBoundingClientRect();
            setCardAt({ x: Math.round(r.left + fj.card[0] + 6), y: Math.round(r.top + Math.max(fj.areas.lanes_top, fj.card[1])) });
          }
          setMore(fj.open && fj.more ? { m: fj.more, top: fj.areas.lanes_top, left: fj.areas.plot_l, room: fj.room ?? 0 } : null);
          perf.last.shapes = n;
          perf.last.draw = performance.now() - t0;
          if (fj.open && perf.firstPaint === null) perf.firstPaint = performance.now();
        },
      });
    })();
    return () => {
      gone = true;
      ro.disconnect();
      unreg();
      renderer?.dispose();
      shown.delete(id);
      exportPng.delete(id);
    };
  });

  // the panel as a PNG: drawn apart as the automation draws one (shot.ts), at the panel's size
  exportPng.set(id, () => {
    screenshot({ view: id })
      .then((b) => download(`${doc()?.title ?? 'wireskein'}-view${id}.png`, b, 'image/png'))
      .catch((e) => setLastError(String(e?.message ?? e)));
  });

  const pos = (e: PointerEvent | MouseEvent | WheelEvent) => {
    const r = box.getBoundingClientRect();
    return { x: e.clientX - r.left, y: e.clientY - r.top };
  };
  // the fingers on a touch screen: one acts as a mouse's button; a second makes a pinch (the core lets the first one's
  // press go), zooming about their middle as they move apart or together and moving with it (up or down: the lanes
  // scrolled); once two were down, none is the mouse's again until all are lifted
  const fingers = new Map<number, { x: number; y: number }>();
  let pinch: { d: number; x: number; y: number } | null = null;
  let pinched = false;
  // one finger held still for LONG_MS (within LONG_PX): the core takes it as the right button (a drag from there
  // selects a range; lifted still, the waveform's menu)
  let long: { timer: number; x: number; y: number } | null = null;
  const LONG_MS = 500;
  const LONG_PX = 8;
  const longOff = () => {
    if (long) clearTimeout(long.timer);
    long = null;
  };
  const spread = () => {
    const [a, b] = [...fingers.values()];
    return { d: Math.hypot(a.x - b.x, a.y - b.y), x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 };
  };
  /** Whether a touch event was taken by the fingers' handling (not the mouse's). */
  const touch = (e: PointerEvent, k: 'down' | 'move' | 'up'): boolean => {
    if (e.pointerType !== 'touch') return false;
    if (k === 'down') fingers.set(e.pointerId, pos(e));
    else if (k === 'move' && fingers.has(e.pointerId)) fingers.set(e.pointerId, pos(e));
    else if (k === 'up') fingers.delete(e.pointerId);
    if (k === 'down' && fingers.size === 1 && !pinched) {
      const p = pos(e);
      longOff();
      long = { timer: window.setTimeout(() => {
        if (long) pointer(id, { k: 'long', x: long.x, y: long.y });
        long = null;
      }, LONG_MS), x: p.x, y: p.y };
    } else if (long && (k === 'up' || fingers.size !== 1 || (k === 'move' && Math.hypot(pos(e).x - long.x, pos(e).y - long.y) > LONG_PX))) longOff();
    if (k === 'down' && fingers.size === 2) {
      const s = spread();
      pinch = { d: s.d, x: s.x, y: s.y };
      pinched = true;
      pointer(id, { k: 'pinch', x: s.x, y: s.y, zoom: 1 });
      return true;
    }
    if (k === 'move' && pinch && fingers.size >= 2) {
      const s = spread();
      const zoom = pinch.d > 0 && s.d > 0 ? s.d / pinch.d : 1;
      // their middle's move: along the time (dx) and over the lanes (dy, scrolled with it)
      pointer(id, { k: 'pinch', x: s.x, y: s.y, zoom, dx: s.x - pinch.x, dy: s.y - pinch.y });
      pinch = { d: s.d, x: s.x, y: s.y };
      return true;
    }
    if (fingers.size < 2) pinch = null;
    if (pinched) {
      if (fingers.size === 0) pinched = false;
      return true;
    }
    return false;
  };
  // what lies over the waveform's box with controls of its own (the start screen) has its events for itself: with the
  // pointer captured here at its press, the click went to this box, and no button of it did anything under a mouse;
  // the wheel, taken here, scrolled nothing of it
  const foreign = (e: Event) => !!(e.target as HTMLElement).closest?.('[data-start]');
  const onDown = (e: PointerEvent) => {
    if (foreign(e)) return;
    if (touch(e, 'down')) return;
    if (e.pointerType !== 'touch') (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
    box.focus();
    pointer(id, { k: 'down', ...pos(e), b: e.button, shift: e.shiftKey, alt: e.altKey, t: e.timeStamp });
  };
  const onMove = (e: PointerEvent) => {
    if (foreign(e)) return;
    if (touch(e, 'move')) return;
    // what a sign on a label stands for (a line's trigger, its eye), said as the pointer rests on it
    void pointer(id, { k: 'move', ...pos(e), shift: e.shiftKey, alt: e.altKey, t: e.timeStamp }).then((o) => {
      const tip = o?.tip ?? '';
      if (box.title !== tip) box.title = tip;
      // a channel's name under the pointer: a press opens its settings (the card at the label)
      // (over the compared recording's header: it is dragged along the time)
      const cur = o?.press ? 'pointer' : o?.across ? 'ew-resize' : '';
      if (box.style.cursor !== cur) box.style.cursor = cur;
    });
  };
  const onUp = async (e: PointerEvent) => {
    if (foreign(e)) return;
    if (touch(e, 'up')) return;
    const p = pos(e);
    const o = await pointer(id, { k: 'up', ...p, b: e.button, shift: e.shiftKey, ctrl: e.ctrlKey || e.metaKey, t: e.timeStamp });
    if (o.menu) waveMenu(e.clientX, e.clientY, o.claim ?? null, o.items ?? []);
    // the trigger's mark on a label pressed: the marks the device has, to choose from
    if (o.trigger)
      showMenu(
        e.clientX,
        e.clientY,
        o.trigger.marks.map((m) => ({ label: `${m.on ? '✓ ' : ''}${m.label}`, run: () => void cmd(m.cmd as never) })),
      );
  };
  const onWheel = (e: WheelEvent) => {
    if (foreign(e)) return;
    e.preventDefault();
    const k = e.deltaMode === 1 ? 33 : e.deltaMode === 2 ? 400 : 1;
    pointer(id, { k: 'wheel', ...pos(e), dx: e.deltaX * k, dy: e.deltaY * k, shift: e.shiftKey, alt: e.altKey });
  };

  // the menu's entries are the core's, made for the place the menu was opened at (`Session::wave_menu`): one that
  // means "here" (a cursor, a marker, a callout) has that place in its command. The pointer is on the menu by the
  // time one is chosen, and the session has been told it left the waveform.
  function waveMenu(x: number, y: number, claim: { index: number; title: string } | null, core: { id: string; label: string; cmd: unknown }[]) {
    const items: MenuItem[] = core.map((it) => ({ label: it.label, id: it.id, off: it.cmd == null, run: () => void runHere(it.id, it.cmd) }));
    // the tools' findings as bands on the waveform, each kind on or off
    const bands = st()?.tools?.bands;
    if (bands)
      for (const [k, key] of [['Limits', 'limits'], ['Pattern', 'pattern'], ['Delays', 'delays']] as const)
        items.push({ label: `${bands[key] ? '✓ ' : ''}${t('bands.title')}: ${t(`bands.${key}`)}`, run: () => void cmd({ SetBands: { kind: k, on: !bands[key] } }) });
    // an annotation band right-clicked: what is said of its claim first
    showMenu(x, y, claim ? [...claimMenuItems(claim.index, claim.title), ...items] : items);
  }
  const runHere = async (i: string, c: unknown) => {
    if (!view()?.focus) await cmd({ FocusView: id });
    if (i === 'export.png') return exportPng.get(id)?.();
    // (a command that is the frontend's to do, a file to save or a dialog, goes the way its id does)
    if (c && typeof c === 'object' && 'Ui' in c) return void runId(i);
    void cmd(c as never);
  };

  // a callout's text edited in place: a box over its box (a double click on it); Ctrl+Enter or a click elsewhere
  // keeps it, Escape lets it go
  const [editing, setEditing] = createSignal<{ id: number; box: [number, number, number, number]; text: string } | null>(null);
  const onDbl = async (e: MouseEvent) => {
    if (foreign(e)) return;
    const o = await pointer(id, { k: 'dbl', ...pos(e) });
    if (o.edit_callout) setEditing(o.edit_callout);
  };
  const editDone = (v: string) => {
    const ed = editing();
    setEditing(null);
    if (ed && v !== ed.text) cmd({ SetCalloutText: { id: ed.id, text: v } });
  };

  const timeBases = () => {
    const d = doc();
    const out: [string, unknown][] = [['tb.start', 'Start']];
    // a view narrowed: the start of the range as 0 (only how times are shown; the recording's times are as they were)
    if (st()?.shown) out.push(['tb.shown', 'Shown']);
    if (d?.trigger) out.push(['tb.trigger', 'Trigger']);
    if (d?.clock) out.push(['tb.clock', 'Clock']);
    if (d?.wall) out.push(['tb.wall', 'Wall']);
    for (const m of st()?.markers ?? []) out.push([`${t('tb.marker')}: ${m.name}`, { Marker: m.id }]);
    return out;
  };
  const tbValue = () => JSON.stringify(st()?.time_base ?? 'Start');

  return (
    <div class={['wave', { idle: !doc() }]} data-view={id}>
      <div class="bar">
        <select
          title={t('ui.layout')}
          value={tbValue()}
          onChange={(e) => cmd({ SetTimeBase: JSON.parse(e.currentTarget.value) })}
        >
          {/* (the options are made anew at each state: each says itself whether it is the one chosen, or the select
              would show its first) */}
          <For each={timeBases()}>{([k, v]) => <option value={JSON.stringify(v)} selected={JSON.stringify(v) === tbValue()}>{t(k)}</option>}</For>
        </select>
        <label title={t('ui.linked_tip')}>
          <input type="checkbox" checked={view()?.linked ?? true} onChange={(e) => cmd({ LinkView: { view: id, linked: e.currentTarget.checked } })} />
          {t('ui.linked')}
        </label>
        <button title={t('view.back')} disabled={!view()?.back} onClick={() => cmd({ FocusView: id }).then(() => cmd('ViewBack'))}>↶</button>
        <button data-zoom="out" title={t('view.zoom_out')} onClick={() => cmd({ FocusView: id }).then(() => cmd('ZoomOut'))}>−</button>
        <button data-zoom="in" title={t('view.zoom_in')} onClick={() => cmd({ FocusView: id }).then(() => cmd('ZoomIn'))}>+</button>
        <button title={t('view.fit')} onClick={() => cmd({ FocusView: id }).then(() => cmd('Fit'))}>⤢</button>
        <span class="dim small">{t('ui.lanes')}</span>
        <LaneHeight />
        <Show when={(st()?.doc?.analog ?? []).length > 0 || (st()?.doc?.lines ?? []).length > 0}>
          <button data-autoset title={t('view.autoset')} onClick={() => cmd({ FocusView: id }).then(() => cmd('Autoset'))}>
            ≈
          </button>
        </Show>
        <SpanField view={id} />
        <span class="grow" />
        <Show when={view()?.focus && (st()?.views?.length ?? 1) > 1}>
          <span class="dim small" title={t('ui.focus_tip')}>●</span>
        </Show>
        <Show when={(st()?.views?.length ?? 1) > 1 && props.onClose}>
          <button title={t('ui.close_view')} onClick={() => props.onClose?.()}>×</button>
        </Show>
      </div>
      <div
        class="canvas-box"
        ref={box}
        tabindex={0}
        onPointerDown={onDown}
        onPointerMove={onMove}
        onPointerUp={onUp}
        onPointerCancel={onUp}
        onPointerLeave={(e) => pointer(id, { k: 'leave', ...pos(e) })}
        onDblClick={onDbl}
        onWheel={onWheel}
        onContextMenu={(e) => e.preventDefault()}
      >
        <canvas ref={gpuCanvas} class="layer" />
        <canvas ref={textCanvas} class="layer" />
        <Show when={editing()}>
          {(ed) => (
            <textarea
              class="callout-edit"
              aria-label={t('ui.callout_text')}
              style={{
                left: `${ed().box[0]}px`,
                top: `${ed().box[1]}px`,
                width: `${Math.max(140, ed().box[2] - ed().box[0] + 20)}px`,
                height: `${Math.max(44, ed().box[3] - ed().box[1] + 8)}px`,
              }}
              value={ed().text}
              ref={(el: HTMLTextAreaElement) => queueMicrotask(() => (el.focus(), el.select()))}
              onPointerDown={(e) => e.stopPropagation()}
              onDblClick={(e) => e.stopPropagation()}
              onKeyDown={(e) => {
                e.stopPropagation();
                if (e.key === 'Escape') setEditing(null);
                else if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) editDone(e.currentTarget.value);
              }}
              onBlur={(e) => editDone(e.currentTarget.value)}
            />
          )}
        </Show>
        <Show when={doc() && more()}>
          {(x) => (
            <>
              <Show when={x().m.thumb}>
                {(th) => (
                  <div class="lanes-bar" data-lanes-bar style={{ top: `${x().top}px` }} aria-hidden="true">
                    <i style={{ top: `${th()[0] * 100}%`, height: `${Math.max(2, (th()[1] - th()[0]) * 100)}%` }} />
                  </div>
                )}
              </Show>
              {/* side by side beside the ruler, where the labels' column has no lane */}
              <div class="lanes-more" style={{ top: `${Math.max(0, x().top - 21)}px`, width: `${x().left - 2}px` }}>
                <For each={(['above', 'below'] as const).filter((k) => x().m[k] > 0)}>
                  {(k) => (
                    <button type="button" data-lanes-more={k} aria-label={x().m[`${k}_said`]} title={x().m[`${k}_said`]} onPointerDown={(e) => e.stopPropagation()} onPointerUp={(e) => e.stopPropagation()} onDblClick={(e) => e.stopPropagation()} onClick={() => page(k === 'above' ? -1 : 1)}>
                      {x().left < 170 ? x().m[`${k}_short`] : x().m[`${k}_text`]}
                    </button>
                  )}
                </For>
              </div>
            </>
          )}
        </Show>
        <Show when={st() && !doc()}>
          <StartScreen />
        </Show>
        {/* a capture running with no sample yet (the core's `wave_note`): said in the waveform's middle, with the
            mark that moves */}
        <Show when={st()?.wave_note}>
          {(n) => (
            <div class="wave-note" data-wave-note role="status">
              <i class="spin" aria-hidden="true" />
              <span>{n()}</span>
            </div>
          )}
        </Show>
      </div>
    </div>
  );
}

/** Each view's way to save itself as a PNG. */
export const exportPng = new Map<number, () => void>();
