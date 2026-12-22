// A results list apart from the waveform: one list of the session (`ListModel`): a claim's layer as rows, only the
// rows in view asked of the core each frame (`Session::list_rows`), the columns, filter, sort, radix and following
// the waveform as the core's commands. Past ~8 million px the scroll is scaled (a browser's element height limit).

import { For, Show, createEffect, createSignal, onSettled } from 'solid-js';
import { addList, cmd, requestDraw, st, stateNow, t, texts } from './core';
import { showMenu } from './menu';
import { claimMenuItems } from './panels';

/** A row's height: a finger's while the screen is used by touch (touch.ts; style.css's `.lrow` the same). */
const ROW_H = 20;
const ROW_H_TOUCH = 36;
const MAX_PX = 8_000_000;
const STATUS = ['ok', 'note', 'warn', 'error', 'unread'];

/** The lists shown in a panel. */
const shown = new Set<number>();
export const listShown = (id: number) => shown.has(id);

/** A list of the session for a new panel: one not shown yet, else a new one (`AddList`). */
let picking: Promise<unknown> = Promise.resolve();
export function listForPanel(want: number | null): Promise<number> {
  // one at a time, each marked shown at once (two panels made together take two)
  const p = picking.then(async () => {
    const have: { id: number }[] = st()?.lists ?? [{ id: 1 }];
    let id: number;
    if (want !== null && have.some((v) => v.id === want) && !shown.has(want)) id = want;
    else {
      const free = have.find((v) => !shown.has(v.id));
      if (free) id = free.id;
      else {
        await cmd('AddList');
        const s = await stateNow();
        id = Math.max(...s.lists.map((l: { id: number }) => l.id));
      }
    }
    shown.add(id);
    return id;
  });
  picking = p;
  return p;
}

// a result's field by its title where its key is terse (`field.*`, as the desktop's list: `text::field_title`)
/** The widest a column gets by itself. */
const MOST_W = 420;
const colName = (c: string) =>
  c === '#' ? t('col.index') : c === 'time' ? t('col.time') : c === 'duration' ? t('col.duration') : (texts()['field.' + c] ?? c);

export function ListPanel(props: { list: number; onDetach?: () => void }) {
  const id = props.list;
  shown.add(id);
  const model = () => (st()?.lists ?? []).find((l: { id: number }) => l.id === id);
  const claims = () => st()?.claims?.claims ?? [];
  const [len, setLen] = createSignal(0);
  const [widths, setWidths] = createSignal<Record<string, number>>({});
  const [showCols, setShowCols] = createSignal(false);
  const [filter, setFilter] = createSignal('');
  let body!: HTMLDivElement;
  let head: HTMLDivElement | undefined;
  let spacer!: HTMLDivElement;
  let rowsEl!: HTMLDivElement;
  let scrollTo: number | null = null;

  // the columns as wide as the rows seen need, headings included: wider as wider ones come into view, never narrower
  // under them (another claim or layer: from the start); one dragged keeps its width
  const [needs, setNeeds] = createSignal<Record<string, number>>({});
  let needsOf = '';
  const pen = document.createElement('canvas').getContext('2d')!;
  const fit = (columns: string[], cells: string[][]) => {
    const m = model();
    const of = `${m?.claim}/${m?.layer}/${m?.radix}`;
    const old = of === needsOf ? needs() : {};
    needsOf = of;
    const next: Record<string, number> = { ...old };
    const text = (font: string, s: string) => ((pen.font = font), pen.measureText(s).width);
    const cs = body && getComputedStyle(body);
    columns.forEach((c, i) => {
      const long = cells.reduce((a, r) => ((r[i]?.length ?? 0) > a.length ? r[i] : a), '');
      // (12 px of padding; a heading's mark of the sort and its grip)
      const want = Math.min(MOST_W, Math.ceil(Math.max(text('600 13px system-ui, sans-serif', colName(c)) + 34, text(`12px ${cs?.fontFamily ?? 'monospace'}`, long) + 18, c === '#' ? 48 : 60)));
      if (want > (next[c] ?? 0)) next[c] = want;
    });
    if (JSON.stringify(next) !== JSON.stringify(needs())) setNeeds(next);
  };
  const colW = (c: string) => widths()[c] ?? needs()[c] ?? 90;
  const template = () => (model()?.columns ?? []).map((c: string) => `${colW(c)}px`).join(' ') + ' 1fr';

  // the rows' height now (it follows the screen's use by touch)
  const rowH = () => (body?.ownerDocument.documentElement.dataset.touch !== undefined ? ROW_H_TOUCH : ROW_H);
  // (`n`: the rows' count just come, before the signal shows it)
  const geometry = (n = len()) => {
    const rh = rowH();
    const ch = body?.clientHeight ?? 400;
    const vis = Math.ceil(ch / rh) + 1;
    const v = n * rh;
    const h = Math.min(v, MAX_PX);
    return { n, ch, vis, h, scaled: v > MAX_PX };
  };
  const firstRow = () => {
    const rh = rowH();
    const g = geometry();
    const top = body?.scrollTop ?? 0;
    if (!g.scaled) return Math.floor(top / rh);
    return Math.floor((top / Math.max(1, g.h - g.ch)) * Math.max(0, g.n - g.vis + 1));
  };

  function show(json: string) {
    const r = JSON.parse(json) as { len: number; columns: string[]; first: number; rows: (number | boolean | string)[][]; scroll: number | null };
    const rh = rowH();
    setLen(r.len);
    const g = geometry(r.len);
    spacer.style.height = `${g.h}px`;
    if (r.scroll !== null && r.scroll !== undefined) scrollTo = r.scroll;
    if (scrollTo !== null) {
      const row = scrollTo;
      scrollTo = null;
      if (!g.scaled) body.scrollTop = Math.max(0, row * rh - g.ch / 2 + rh / 2);
      else body.scrollTop = (Math.max(0, row - g.vis / 2) / Math.max(1, g.n - g.vis)) * (g.h - g.ch);
      requestDraw();
    }
    fit(r.columns, r.rows.map((x) => x.slice(4) as string[]));
    const top = body.scrollTop;
    rowsEl.style.top = `${g.scaled ? top : top - (top % rh)}px`;
    const doc = body.ownerDocument;
    while (rowsEl.childElementCount < r.rows.length) rowsEl.appendChild(doc.createElement('div'));
    while (rowsEl.childElementCount > r.rows.length) rowsEl.lastElementChild!.remove();
    r.rows.forEach((row, k) => {
      const d = rowsEl.children[k] as HTMLDivElement;
      const [ri, status, hit, selected, ...cells] = row as [number, number, boolean, boolean, ...string[]];
      d.className = `lrow s-${STATUS[status] ?? 'ok'}${hit ? ' hit' : ''}${selected ? ' sel' : ''}`;
      d.dataset.row = String(ri);
      d.style.gridTemplateColumns = template();
      if (d.childElementCount !== cells.length) d.replaceChildren(...cells.map(() => doc.createElement('span')));
      cells.forEach((c, i) => {
        const s = d.children[i] as HTMLSpanElement;
        if (s.textContent !== c) s.textContent = c;
      });
    });
  }

  // the rows follow the columns' widths (dragged) between the rows the core sends (only when they change)
  createEffect(template, (tpl) => {
    for (const d of Array.from(rowsEl?.children ?? [])) (d as HTMLElement).style.gridTemplateColumns = tpl;
  });

  onSettled(() => {
    const unreg = addList({
      id,
      want: () => (body ? { first: firstRow(), count: geometry().vis + 1 } : null),
      rows: show,
    });
    // the screen's use by touch changed: the rows asked for again at their new height
    const root = body?.ownerDocument.documentElement;
    const watch = new MutationObserver(() => requestDraw());
    if (root) watch.observe(root, { attributes: true, attributeFilter: ['data-touch'] });
    return () => {
      watch.disconnect();
      unreg();
      shown.delete(id);
    };
  });

  const select = (e: MouseEvent) => {
    const r = (e.target as HTMLElement).closest('.lrow') as HTMLElement | null;
    const m = model();
    if (!r || !m) return;
    cmd({ SelectItem: { item: { claim: m.claim, layer: m.layer, row: Number(r.dataset.row) }, from: id } });
  };
  // a row's menu: what is said of the list's claim ("not this", "it is…", "one bus", its terminal)
  const menu = (e: MouseEvent) => {
    const m = model();
    const c = claims()[m?.claim ?? 0];
    if (!m || !c) return;
    e.preventDefault();
    showMenu(e.clientX, e.clientY, claimMenuItems(m.claim, c.title));
  };
  const sortBy = (c: string) => {
    const s = model()?.sort as [string, boolean] | null;
    const desc = s && s[0] === c ? !s[1] : false;
    cmd({ ListSort: { list: id, column: s && s[0] === c && s[1] ? null : c, desc } });
  };
  const startResize = (c: string, e: PointerEvent) => {
    e.stopPropagation();
    const x0 = e.clientX;
    const w0 = colW(c);
    const move = (ev: PointerEvent) => setWidths((w) => ({ ...w, [c]: Math.max(30, w0 + ev.clientX - x0) }));
    const up = () => {
      window.removeEventListener('pointermove', move);
      window.removeEventListener('pointerup', up);
      requestDraw();
    };
    window.addEventListener('pointermove', move);
    window.addEventListener('pointerup', up);
  };
  const layers = () => claims()[model()?.claim ?? 0]?.layers ?? [];

  return (
    <div class="list">
      <div class="bar">
        <select
          value={`${model()?.claim ?? 0}/${model()?.layer ?? 0}`}
          onChange={(e) => {
            const [c, l] = e.currentTarget.value.split('/').map(Number);
            cmd({ ListShow: { list: id, claim: c, layer: l } });
          }}
        >
          <For each={claims()}>
            {(c: { title: string; layers: { name: string; len: number }[] }, ci) => (
              <For each={c.layers}>{(l, li) => <option value={`${ci()}/${li()}`}>{`${c.title} · ${l.name} (${l.len})`}</option>}</For>
            )}
          </For>
        </select>
        <input
          class="filter"
          placeholder={t('ui.filter')}
          value={filter()}
          onInput={(e) => setFilter(e.currentTarget.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter' && !e.isComposing) cmd({ ListFilter: { list: id, query: e.currentTarget.value } });
          }}
        />
        <label title={t('msg.follow')}>
          <input type="checkbox" checked={model()?.follow ?? true} onChange={(e) => cmd({ ListFollow: { list: id, on: e.currentTarget.checked } })} />
          {t('ui.linked')}
        </label>
        <select
          title={t('ui.radix')}
          value={JSON.stringify(model()?.radix ?? null)}
          onChange={(e) => cmd({ ListRadix: { list: id, radix: JSON.parse(e.currentTarget.value) } })}
        >
          <option value="null">{t('ui.radix_default')}</option>
          <For each={['Hex', 'Dec', 'Bin', 'Ascii']}>{(r) => <option value={JSON.stringify(r)}>{t(`radix.${r.toLowerCase()}`)}</option>}</For>
        </select>
        <button onClick={() => setShowCols(!showCols())}>{t('ui.columns')}</button>
        <button onClick={() => cmd({ ExportTable: { list: id, format: 'Csv' } })}>CSV</button>
        <button onClick={() => cmd({ ExportTable: { list: id, format: 'Json' } })}>JSON</button>
        <Show when={props.onDetach}>
          <button title={t('ui.detach')} onClick={() => props.onDetach?.()}>⧉</button>
        </Show>
        <span class="grow" />
        <span class="dim small">
          {len()} {t('ui.rows')}
        </span>
      </div>
      <Show when={showCols()}>
        <div class="cols">
          <For each={model()?.all_columns ?? []}>
            {(c: string) => (
              <label>
                <input
                  type="checkbox"
                  checked={!(model()?.hidden ?? []).includes(c)}
                  onChange={(e) => cmd({ ListColumn: { list: id, column: c, shown: e.currentTarget.checked } })}
                />
                {c}
              </label>
            )}
          </For>
        </div>
      </Show>
      <Show
        when={st()?.claims}
        fallback={<div class="note">{st()?.busy ? t('msg.analysing') : st()?.doc ? t('msg.no_analysis') : t('doc.none')}</div>}
      >
        <Show when={layers().length} fallback={<div class="note">{t('msg.no_claims')}</div>}>
          <div class="lhead" ref={head} style={{ 'grid-template-columns': template() }}>
            <For each={model()?.columns ?? []}>
              {(c: string) => (
                <span onClick={() => sortBy(c)}>
                  {colName(c)}
                  {(model()?.sort as [string, boolean] | null)?.[0] === c ? ((model()?.sort as [string, boolean])[1] ? ' ▼' : ' ▲') : ''}
                  <i class="grip" onPointerDown={(e) => startResize(c, e)} />
                </span>
              )}
            </For>
          </div>
        </Show>
      </Show>
      <div class="lbody" ref={body} onScroll={() => ((head && (head.scrollLeft = body.scrollLeft)), requestDraw())} onClick={select} onContextMenu={menu}>
        <div ref={spacer} class="spacer" />
        <div ref={rowsEl} class="rows" />
      </div>
    </div>
  );
}

