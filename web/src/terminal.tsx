// A terminal: the text read on a bus as the lines a terminal would have shown, each with its time (the core's
// `terminal`: a claim's characters, or a pair read together - SCPI's commands and answers - both sides in time).
// Only the rows in view are asked of the core, again when the state or the frames change (it follows the waveform:
// the row the core says to bring into view comes with them). A click on a line shows it on the waveform.

import { For, Show, createSignal, onSettled, untrack } from 'solid-js';
import { cmd, onFrame, setNotice, st, stateNow, t, terminalRows, terminalText } from './core';
import { ExportButtons } from './tools';

const ROW_H = 18;

/** The terminals shown in a panel. */
const shown = new Set<number>();

/** A terminal of the session for a new panel: the one asked for when it is not shown yet, else one not shown, else a
 * new one (`AddTerminal`, showing `source`). */
let picking: Promise<unknown> = Promise.resolve();
export function termForPanel(want: number | null, source: unknown = null): Promise<number> {
  const p = picking.then(async () => {
    // (a results list's text view is its list's: never a panel's)
    const have: { id: number }[] = ((st()?.terminals ?? []) as { id: number; of_list: number | null }[]).filter((v) => v.of_list == null);
    let id: number;
    if (want !== null && have.some((v) => v.id === want) && !shown.has(want)) id = want;
    else {
      const free = source === null ? have.find((v) => !shown.has(v.id)) : undefined;
      if (free) id = free.id;
      else {
        await cmd({ AddTerminal: { source } });
        const s = await stateNow();
        id = Math.max(...s.terminals.map((x: { id: number }) => x.id));
      }
    }
    shown.add(id);
    return id;
  });
  picking = p;
  return p;
}

type Row = [number, string, string, number, boolean, boolean, boolean];

/** `shot`: drawn for a picture (`panelshot.tsx`), the terminal not taken as shown by it. `owned`: a results list's
 * text view, drawn in the list (the bus is the list's: no choice of a source here). */
export function TerminalPanel(props: { term: number; shot?: boolean; owned?: boolean }) {
  const id = props.term;
  if (!props.shot && !props.owned) shown.add(id);
  const model = () => (st()?.terminals ?? []).find((x: { id: number }) => x.id === id);
  const sources = () => (st()?.term_sources ?? []) as { source: unknown; title: string }[];
  const [rows, setRows] = createSignal<Row[]>([]);
  const [len, setLen] = createSignal(0);
  const [first, setFirst] = createSignal(0);
  // (the filter typed starts from the terminal's, once)
  const [filter, setFilter] = createSignal(untrack(() => model()?.filter ?? ''));
  let body!: HTMLDivElement;
  let spacer: HTMLDivElement | undefined;
  let asking = false;
  let again = false;

  async function fetchRows() {
    if (!body) return;
    if (asking) {
      again = true;
      return;
    }
    asking = true;
    const f = Math.floor(body.scrollTop / ROW_H);
    const n = Math.ceil(body.clientHeight / ROW_H) + 2;
    const r = await terminalRows(id, f, n);
    asking = false;
    setLen(r.len);
    setFirst(r.first);
    setRows(r.rows);
    if (r.scroll !== null && r.scroll !== undefined) {
      // the spacer's height for the rows just come first (the signal shows them only at the next flush): the
      // scroll is not cut to the height before
      if (spacer) spacer.style.height = `${r.len * ROW_H}px`;
      body.scrollTop = Math.max(0, r.scroll * ROW_H - body.clientHeight / 2 + ROW_H / 2);
      again = true;
    }
    if (again) {
      again = false;
      fetchRows();
    }
  }

  onSettled(() => {
    fetchRows();
    // the rows asked again as the frames come (the view moving: a terminal that follows it scrolls) and when the
    // state changes (the analysis, the filter, the source)
    let last = 0;
    const off = onFrame(() => {
      const now = performance.now();
      if (now - last > 100) {
        last = now;
        fetchRows();
      }
    });
    return () => {
      off();
      if (!props.shot && !props.owned) shown.delete(id);
    };
  });

  const key = () => JSON.stringify([st()?.claims?.claims?.length, model(), sources().length]);
  let lastKey = '';
  const watch = () => {
    const k = key();
    if (k !== lastKey) {
      lastKey = k;
      queueMicrotask(fetchRows);
    }
    return '';
  };

  const pair = () => !!model()?.shown && 'Relation' in (model()!.shown as object);
  const sourceKey = (s: unknown) => JSON.stringify(s ?? null);
  const copy = async () => {
    const text = await terminalText(id);
    try {
      await navigator.clipboard.writeText(text);
      setNotice(t('term.copied'));
    } catch {
      setNotice(t('term.copied'));
    }
  };

  return (
    <div class="list term" data-term={id} data-term-owned={props.owned ? '' : undefined}>
      {watch()}
      <div class="bar row">
        <Show when={!props.owned}>
          <select data-term-source value={sourceKey(model()?.shown)} onChange={(e) => cmd({ TerminalShow: { term: id, source: JSON.parse(e.currentTarget.value) } })}>
            <For each={sources()}>{(s) => <option value={sourceKey(s.source)} selected={sourceKey(s.source) === sourceKey(model()?.shown)}>{s.title}</option>}</For>
          </select>
        </Show>
        <input
          class="filter"
          placeholder={t('ui.filter')}
          value={filter()}
          onInput={(e) => setFilter(e.currentTarget.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter' && !e.isComposing) cmd({ TerminalFilter: { term: id, query: e.currentTarget.value } });
          }}
        />
        <label title={t('msg.follow')}>
          <input type="checkbox" checked={model()?.follow ?? true} onChange={(e) => cmd({ TerminalFollow: { term: id, on: e.currentTarget.checked } })} />
          {t('ui.linked')}
        </label>
        <select value={JSON.stringify(model()?.hex ?? null)} onChange={(e) => cmd({ TerminalHex: { term: id, hex: JSON.parse(e.currentTarget.value) } })}>
          <option value="null">{t('term.auto')}</option>
          <option value="false">{t('term.text')}</option>
          <option value="true">{t('term.hex')}</option>
        </select>
        <button onClick={copy}>{t('term.copy')}</button>
        <ExportButtons table={{ Terminal: id }} name="terminal" />
        <span class="grow" />
        <span class="dim small">
          {len()} {t('term.lines')}
        </span>
      </div>
      <Show when={sources().length} fallback={<div class="note">{st()?.claims ? t('term.none') : st()?.busy ? t('msg.analysing') : t('msg.no_analysis')}</div>}>
        <div class="lbody" ref={body} onScroll={() => fetchRows()}>
          <div ref={spacer} class="spacer" style={{ height: `${len() * ROW_H}px` }} />
          <div class="rows" style={{ top: `${first() * ROW_H}px` }}>
            <For each={rows()}>
              {(r) => (
                <div
                  class={['trow', { sel: r[6], err: r[4], cut: !r[5] }]}
                  onClick={() => cmd({ ShowTerminalLine: { term: id, row: r[0] } }).then(() => fetchRows())}
                >
                  <span class="ttime">{r[1]}</span>
                  <Show when={pair()}>
                    <span class={r[3] === 0 ? 'tside a' : 'tside b'}>{r[3] === 0 ? '›' : '‹'}</span>
                  </Show>
                  <span class="ttext">{r[2]}</span>
                </div>
              )}
            </For>
          </div>
        </div>
      </Show>
    </div>
  );
}
