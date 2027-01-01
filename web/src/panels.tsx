// The panels beside the waveform, each a view of the core's state (state.rs) whose changes are the core's commands:
// "Results", "Channels", "Find" and "Measure" (the sides of the bar on the left, as the desktop app's), measurements,
// markers, background work, the recording, a decode by hand, keys, capture, the test run, frame times.

import { For, Show, createEffect, createSignal } from 'solid-js';
import { cmd, draftInfo, draftTemplates, keysChanged, type DraftInfo, keysList, perf, protocols, runId, served, setNotice, st, t, type Protocol } from './core';
import { showMenu, type MenuItem } from './menu';
import { pickReference } from './files';
import { openRunCapture, pickRun, runProgress } from './runs';
import { SetupPanel, fmtRate } from './start';
import { Acts, Hint, Item, Said, Title, holds, levelDot, type Level } from './look';
import { openTerminal, openTools, setUnfoldOptional, showPanel, type Kind } from './screen';
import { gpuInfo } from './gpu';
import { pickDefinitions, removeDefinitions } from './defs';
import { draftText, putDraft, removeDraft } from './drafts';
import { benchText } from './bench';

export const hexOf = (c: number[]) => '#' + c.slice(0, 3).map((x) => x.toString(16).padStart(2, '0')).join('');
export const rgbOf = (h: string) => [1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16)).concat([255]);
/** Seconds in the unit that fits (as the core's `time::fmt_time`, fewer digits): the glitch filter's width. */
export const fmtSecs = (s: number) => {
  const [k, u] = s >= 1 ? [1, 's'] : s >= 1e-3 ? [1e3, 'ms'] : s >= 1e-6 ? [1e6, 'us'] : [1e9, 'ns'];
  return `${Number((s * k).toPrecision(4))} ${u}`;
};
/** A digital line made from an analog one by a threshold (the core's `derived::Derived`, in the layout). */
export type Derived = { name: string; from: string; low: number; high: number; auto?: boolean };
/** Its thresholds as typed back (`Derived::threshold_text`). */
export const thresholdText = (d: Derived) => (d.low === d.high ? `${d.high}` : `${d.low}..${d.high}`);
const Dim = (p: { children: unknown }) => <p class="dim small">{p.children as string}</p>;
const None = () => <p class="dim">{t('doc.none')}</p>;

export function MeasurePanel() {
  const m = () => st()?.measure;
  return (
    <Show when={st()?.doc} fallback={<None />}>
      <h4>{t('ui.pointer')}</h4>
      <Show when={m()?.pointer} fallback={<Dim>{t('msg.hover_measure')}</Dim>}>
        {(p) => (
          <table class="kv">
            <tbody>
              <tr><td>{t('ui.line')}</td><td>{p().line} · {p().at}</td></tr>
              <tr><td>{t('ui.level')}</td><td>{p().level}</td></tr>
              <Show when={p().width}><tr><td>{t('m.width')}</td><td>{p().width}</td></tr></Show>
              <Show when={p().period}><tr><td>{t('m.period')}</td><td>{p().period}</td></tr><tr><td>{t('m.freq')}</td><td>{p().freq}</td></tr></Show>
              <Show when={p().duty}><tr><td>{t('m.duty')}</td><td>{p().duty}</td></tr></Show>
            </tbody>
          </table>
        )}
      </Show>
      <h4>{t('ui.cursors')}</h4>
      <div class="row">
        <span class="cur-a">A</span> {m()?.cursors?.[0] ?? '–'} <span class="cur-b">B</span> {m()?.cursors?.[1] ?? '–'}{' '}
        <button onClick={() => cmd('ClearCursors')}>{t('ui.clear')}</button>
      </div>
      <Dim>{t('ui.cursor_hint')}</Dim>
      <Show when={m()?.pair}>
        {(p) => (
          <>
            <table class="kv">
              <tbody>
                <tr><td>{t('m.delta')}</td><td>{p().dt}</td></tr>
                <tr><td>{t('m.freq')}</td><td>{p().freq}</td></tr>
              </tbody>
            </table>
            <table class="grid">
              <thead>
                <tr><For each={['ui.line', 'm.edges', 'm.rising', 'm.falling', 'm.duty']}>{(k) => <th>{t(k)}</th>}</For></tr>
              </thead>
              <tbody>
                <For each={p().lines}>
                  {(l: Record<string, string>) => (
                    <tr><td>{l.name}</td><td>{l.edges}</td><td>{l.rising}</td><td>{l.falling}</td><td>{l.duty}</td></tr>
                  )}
                </For>
              </tbody>
            </table>
          </>
        )}
      </Show>
      <Show when={m()?.ref_pair}>
        {(rp) => (
          <>
            <h4>{t('ref.between')}</h4>
            <table class="grid">
              <tbody>
                <For each={rp()}>
                  {(l: Record<string, string>) => (
                    <tr><td>{l.name}</td><td>{l.edges}</td><td>{l.rising}</td><td>{l.falling}</td><td>{l.duty}</td></tr>
                  )}
                </For>
              </tbody>
            </table>
          </>
        )}
      </Show>
      <For each={m()?.beside_pairs ?? []}>
        {(b: { title: string; lines: Record<string, string>[] }) => (
          <>
            <h4>{b.title}</h4>
            <table class="grid">
              <tbody>
                <For each={b.lines}>
                  {(l) => (
                    <tr><td>{l.name}</td><td>{l.edges}</td><td>{l.rising}</td><td>{l.falling}</td><td>{l.duty}</td></tr>
                  )}
                </For>
              </tbody>
            </table>
          </>
        )}
      </For>
      <Show when={m()?.selection}>
        {(s) => (
          <>
            <h4>{t('ui.selection')}</h4>
            <p>{s().from} – {s().to} ({s().length})</p>
          </>
        )}
      </Show>
    </Show>
  );
}

/** A marker as the table lists it (the core's `range::MarkerRow`). */
interface MarkerRow {
  id: number;
  name: string;
  note: string;
  color: string | null;
  at: string;
  length: string;
  t: number;
  end: number;
  span: boolean;
  hidden: boolean;
  line: string | null;
  line_name: string | null;
  outside: boolean;
  chosen: boolean;
  zero: boolean;
}

export function MarkersPanel() {
  const sel = () => st()?.measure?.selection;
  const [help, setHelp] = createSignal(false);
  return (
    <Show when={st()?.doc} fallback={<None />}>
      <div class="row wrap">
        <button onClick={() => cmd({ AddMarker: { t: null, name: null } })}>{t('ui.add_marker')}</button>
        <Show when={sel()}>
          <button onClick={() => cmd({ AddSpanMarker: { t0: sel().t0, t1: sel().t1, name: null } })}>{t('ui.span_marker')}</button>
        </Show>
        <label>
          <input type="checkbox" checked={st()?.snap} onChange={(e) => cmd({ SetSnap: e.currentTarget.checked })} />
          {t('ui.snap')}
        </label>
        {/* out of the way without removing any; said on the line of results with their count */}
        <label>
          <input type="checkbox" data-markers-hide-all checked={!!st()?.markers_hidden?.all} onChange={(e) => cmd({ HideMarkers: e.currentTarget.checked })} />
          {t('mk.hide_all')}
        </label>
        <button disabled={!(st()?.markers ?? []).length} data-markers-split onClick={() => runId('export.by_markers')}>{t('export.by_markers')}</button>
        <Show when={st()?.unsaved?.markers || st()?.unsaved?.notes}>
          <button title={t('web.markers_kept')} onClick={() => runId('marker.save')}>{t('marker.save')}</button>
        </Show>
        {/* how they are used and how they are kept: said under the pointer, opened by a press (not lines over
            the table always: its rows have the room) */}
        <button
          class="help"
          data-markers-help
          title={`${t('ui.marker_hint')}\n${t('web.markers_kept')}`}
          aria-label={t('mk.help')}
          aria-expanded={help() ? 'true' : 'false'}
          onClick={() => setHelp(!help())}
        >
          ?
        </button>
      </div>
      <Show when={help()}>
        <Dim>{t('ui.marker_hint')}</Dim>
        <Dim>{t('web.markers_kept')}</Dim>
      </Show>
      {/* the table: name, time, length (a point's reaches to the next marker), note, and what a row does in the
          order of use (docs/design.md §6.1): go there (its time), select, narrow, analyze, save as, a new tab, hide */}
      <div class="mk-scroll">
        <table class="mk-table" data-markers-table>
          <thead>
            <tr>
              <th />
              <th>{t('mk.name')}</th>
              <th>{t('mk.at')}</th>
              <th>{t('mk.length')}</th>
              <th>{t('mk.note')}</th>
              <th />
            </tr>
          </thead>
          <tbody>
            <For each={(st()?.markers ?? []) as MarkerRow[]} keyed={false}>
              {(m) => {
                const some = () => m().end > m().t;
                const inside = () => some() && !m().outside;
                const Act = (q: { k: string; on: boolean; act: string; tip?: string; run: (e: MouseEvent) => void }) => (
                  <button type="button" class="small" disabled={!q.on} data-marker-act={q.act} title={q.tip} aria-label={`${t(q.k)} ${m().name}`} onClick={q.run}>
                    {t(q.k)}
                  </button>
                );
                return (
                  <tr class={{ off: m().hidden || m().outside, on: m().chosen }} data-marker-row={m().id}>
                    <td>
                      <input type="color" value={m().color ?? '#f2a63b'} onChange={(e) => cmd({ SetMarkerColor: { id: m().id, color: rgbOf(e.currentTarget.value) } })} />
                    </td>
                    <td>
                      <input class="name" aria-label={`${t('mk.name')} ${m().name}`} value={m().name} onChange={(e) => cmd({ RenameMarker: { id: m().id, name: e.currentTarget.value } })} />
                    </td>
                    <td class="mk-at mono">
                      <Show when={!m().outside} fallback={<span>{m().at}</span>}>
                        <a href="#" title={t('ui.jump')} onClick={(e) => (e.preventDefault(), cmd({ JumpMarker: m().id }))}>
                          {m().at}
                        </a>
                      </Show>
                      <Show when={m().line_name}>
                        <span class="dim small"> {m().line_name}</span>
                      </Show>
                      {/* said in words, not by a look alone */}
                      <Show when={m().hidden}>
                        <span class="dim small" data-marker-hidden> {t('mk.hidden')}</span>
                      </Show>
                      <Show when={m().outside}>
                        <span class="dim small" data-marker-outside> {t('mk.outside')}</span>
                      </Show>
                    </td>
                    <td class={['mk-len mono', { dim: !m().span }]} title={m().span ? undefined : t('mk.to_next')}>
                      {m().length}
                    </td>
                    <td>
                      <input class="note" aria-label={`${t('mk.note')} ${m().name}`} placeholder={t('ui.note')} value={m().note} onChange={(e) => cmd({ SetMarkerNote: { id: m().id, note: e.currentTarget.value } })} />
                    </td>
                    <td class="mk-act">
                      <Act k="mk.select" act="select" on={inside()} tip={t('mk.select_tip')} run={(e) => void cmd({ SelectFrom: e.shiftKey ? { To: m().id } : { Marker: m().id } })} />
                      <Act k="mk.narrow" act="narrow" on={some()} run={() => void cmd({ Narrow: { Marker: m().id } })} />
                      <Act k="mk.analyze" act="analyze" on={inside()} run={() => void cmd({ AnalyzeRange: { range: [m().t, m().end] } })} />
                      <Act
                        k="mk.save"
                        act="save"
                        on={inside()}
                        run={async () => {
                          const o = await cmd({ SelectFrom: { Marker: m().id } });
                          if (o.ok) void runId('export.range');
                        }}
                      />
                      <Act k="mk.tab" act="tab" on={some()} run={() => void cmd({ OpenRangeTab: { Marker: m().id } })} />
                      <Act k={m().hidden ? 'mk.show' : 'mk.hide'} act="hide" on run={() => void cmd({ HideMarker: { id: m().id, hidden: !m().hidden } })} />
                      <button class={{ on: m().zero }} title={t('tb.marker')} onClick={() => cmd({ SetTimeBase: m().zero ? 'Start' : { Marker: m().id } })}>t=0</button>
                      <button title={t('ui.snap_now')} onClick={() => cmd({ SnapMarker: { id: m().id, line: null } })}>→</button>
                      <button title={t('ui.remove')} aria-label={`${t('ui.remove')} ${m().name}`} onClick={() => cmd({ RemoveMarker: m().id })}>×</button>
                    </td>
                  </tr>
                );
              }}
            </For>
          </tbody>
        </table>
      </div>
      {/* the callouts over the waves: where each points (a tick or a range), its colour, its text to change, gone */}
      <div class="row wrap callouts">
        <strong>{t('ui.callouts')}</strong>
        <button class="callout-add" onClick={() => cmd({ AddCallout: { t: null, line: null, text: '' } })}>{t('ui.add_callout')}</button>
        <Show when={sel()}>
          <button class="callout-add-range" onClick={() => cmd({ AddCallout: { t: null, line: null, text: '', range: [sel().t0, sel().t1] } })}>{t('ui.callout_range')}</button>
        </Show>
      </div>
      <Dim>{t('ui.callouts_hint')}</Dim>
      <For each={st()?.callouts ?? []}>
        {(c: {
          id: number;
          at: string;
          t: number;
          end: number | null;
          until: string | null;
          line: string | null;
          text: string;
          color: string | null;
          size: [number, number] | null;
          more: { at: string; until: string | null; t: number; end: number | null; line: string | null; color: string | null }[];
        }) => (
          <div class="callout">
            <div class="row">
              <input type="color" class="callout-color" title={t('ui.callout_color')} value={c.color ?? '#3b8ef2'} onChange={(e) => cmd({ SetCalloutColor: { id: c.id, color: rgbOf(e.currentTarget.value) } })} />
              <a href="#" title={t('ui.jump')} onClick={(e) => (e.preventDefault(), cmd({ CenterOn: { t: c.end !== null ? (c.t + c.end) / 2 : c.t } }))}>
                {c.at}
                {c.until ? ` – ${c.until}` : ''}
              </a>
              <span class="dim">{c.line ?? t('ui.callout_axis')}</span>
              <Show when={sel() && c.end === null}>
                <button class="callout-to-range" title={t('ui.callout_to_range')} onClick={() => cmd({ SetCalloutRange: { id: c.id, range: [sel().t0, sel().t1] } })}>⟷</button>
              </Show>
              <Show when={c.end !== null}>
                <button class="callout-to-tick" title={t('ui.callout_to_tick')} onClick={() => cmd({ SetCalloutRange: { id: c.id, range: null } })}>↓</button>
              </Show>
              <Show when={(st()?.picked ?? []).length > 0}>
                <button class="callout-arrows" title={t('ui.callout_arrows')} onClick={() => cmd({ AddCalloutArrows: c.id })}>↗</button>
              </Show>
              <Show when={c.size}>
                <button class="callout-fit" title={t('ui.callout_fit')} onClick={() => cmd({ ResizeCallout: { id: c.id, size: null } })}>▭</button>
              </Show>
              <button class="callout-remove" title={t('ui.remove')} onClick={() => cmd({ RemoveCallout: c.id })}>×</button>
            </div>
            {/* its other arrows: where each points, taken away */}
            <For each={c.more}>
              {(m, k) => (
                <div class="row callout-more">
                  <input
                    type="color"
                    class="callout-more-color"
                    title={t('ui.callout_arrow_color')}
                    value={m.color ?? c.color ?? '#3b8ef2'}
                    onChange={(e) => cmd({ SetCalloutArrowColor: { id: c.id, k: k(), color: rgbOf(e.currentTarget.value) } })}
                  />
                  <a href="#" title={t('ui.jump')} onClick={(e) => (e.preventDefault(), cmd({ CenterOn: { t: m.end !== null ? (m.t + m.end) / 2 : m.t } }))}>
                    ↗ {m.at}
                    {m.until ? ` – ${m.until}` : ''}
                  </a>
                  <span class="dim">{m.line ?? t('ui.callout_axis')}</span>
                  <Show when={m.color}>
                    <button class="callout-more-color-off" title={t('ui.callout_arrow_color_off')} onClick={() => cmd({ SetCalloutArrowColor: { id: c.id, k: k(), color: null } })}>
                      ◌
                    </button>
                  </Show>
                  <button class="callout-more-remove" title={t('ui.remove')} onClick={() => cmd({ RemoveCalloutArrow: { id: c.id, k: k() } })}>×</button>
                </div>
              )}
            </For>
            <textarea class="callout-text" rows={1} value={c.text} onChange={(e) => cmd({ SetCalloutText: { id: c.id, text: e.currentTarget.value } })} />
          </div>
        )}
      </For>
    </Show>
  );
}

/** "Channels": a line each (shown or not, its colour, its name, the bus role found), a click chooses it (its details:
 * detail.tsx), Ctrl+click picks several to move, group or read as a bus; a row dragged by its handle. Then the groups,
 * a math line added, and how the values read are written. */
/** Under the channels' table: the lanes in their order (a row dragged by its handle; the buses of values among
 * them), what is done with the lines picked, a math line added, the groups, how values are written. */
export function ChannelsMore() {
  // the channels picked are the core's (Ctrl+click on a name beside the waves picks too)
  const picked = (): string[] => st()?.picked ?? [];
  const setPicked = (keys: string[]) => cmd({ PickChannels: { keys } });
  const lay = () => st()?.layout;
  const style = (k: string) => (lay()?.channels ?? []).find((c: { key: string }) => c.key === k);
  const toggle = (k: string) => setPicked(picked().includes(k) ? picked().filter((x) => x !== k) : [...picked(), k]);
  const chosen = () => st()?.detail?.subject?.Channel ?? null;
  // a row dragged by its handle and dropped on another: before it (the upper half) or after it (the lower); a picked
  // line takes the other picked lines with it. The row held is a plain value (read in the same tick as the drop).
  type Row = { Channel?: string; Bus?: number };
  let dragged: Row | null = null;
  const [dropAt, setDropAt] = createSignal<{ i: number; upper: boolean } | null>(null);
  const upperHalf = (e: DragEvent) => {
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    return e.clientY < r.top + r.height / 2;
  };
  const Handle = (p: { row: Row }) => (
    <span
      class="handle"
      title={t('ui.drag_row')}
      draggable="true"
      onDragStart={(e) => {
        dragged = p.row;
        e.dataTransfer?.setData('text/plain', p.row.Channel ?? `bus ${p.row.Bus}`);
        if (e.dataTransfer) e.dataTransfer.effectAllowed = 'move';
      }}
      onDragEnd={() => ((dragged = null), setDropAt(null))}
    >
      ↕
    </span>
  );
  const drop = (e: DragEvent, i: number) => {
    if (!dragged) return;
    e.preventDefault();
    const order: Row[] = lay()?.order ?? [];
    const before = upperHalf(e) ? order[i] : (order[i + 1] ?? null);
    const p = picked();
    const rows = dragged.Channel !== undefined && p.includes(dragged.Channel) ? p.map((k) => ({ Channel: k })) : [dragged];
    cmd({ MoveRowsBefore: { rows, before } });
    dragged = null;
    setDropAt(null);
  };
  // a math line added: its name (empty: M1, M2, ...) and expression as typed (read from the fields: a click may come
  // in the same tick as the last key), the fields emptied once it is made
  let mathName!: HTMLInputElement;
  let mathExpr!: HTMLInputElement;
  const addMath = () =>
    mathExpr.value.trim() &&
    cmd({ SetMath: { name: mathName.value.trim() || null, expr: mathExpr.value } }).then((o) => {
      if (o.ok) mathName.value = mathExpr.value = '';
    });
  const move = (row: Row, to: number) => cmd({ MoveRow: { row, to: Math.max(0, to) } });
  return (
    <>
      <Show when={st()?.doc}>
        <div class="channels">
          <For each={(lay()?.order ?? []) as Row[]} keyed={(r) => JSON.stringify(r)}>
            {(row, i) => {
              const k = row().Channel;
              const c = () => style(k ?? '');
              const b = () => (lay()?.buses ?? []).find((x: { id: number }) => x.id === row().Bus);
              return (
                <div
                  class={['crow', { 'drop-before': dropAt()?.i === i() && dropAt()!.upper, 'drop-after': dropAt()?.i === i() && !dropAt()!.upper }]}
                  data-channel={k}
                  data-bus={row().Bus}
                  onDragOver={(e) => dragged && (e.preventDefault(), setDropAt({ i: i(), upper: upperHalf(e) }))}
                  onDrop={(e) => drop(e, i())}
                >
                  <Handle row={row()} />
                  <Show
                    when={k !== undefined}
                    fallback={
                      <>
                        <span class="grow cut" title={(b()?.lines ?? []).join(' ')}>▣ {b()?.name} [{(b()?.lines ?? []).join(' ')}]</span>
                        <select aria-label={t('ui.radix')} value={b()?.radix} onChange={(e) => cmd({ SetBusRadix: { id: row().Bus, radix: e.currentTarget.value } })}>
                          <For each={RADIX}>{(r) => <option value={r}>{t(`radix.${r.toLowerCase()}`)}</option>}</For>
                        </select>
                        <button class="quiet" title={t('ui.picked_up')} onClick={() => move(row(), i() - 1)}>▲</button>
                        <button class="quiet" title={t('ui.picked_down')} onClick={() => move(row(), i() + 1)}>▼</button>
                        <button class="quiet" title={t('ui.remove')} onClick={() => cmd({ RemoveBus: row().Bus })}>×</button>
                      </>
                    }
                  >
                    {/* (a finger has no Ctrl: a box to pick several while the screen is used by touch) */}
                    <input type="checkbox" class="pick" title={t('ui.picked')} aria-label={`${t('ui.picked')} ${k}`} checked={picked().includes(k!)} onChange={() => toggle(k!)} />
                    <input type="checkbox" class="shown" title={t('ui.shown')} aria-label={`${t('ui.shown')} ${k}`} checked={!c()?.hidden} onChange={(e) => cmd({ HideChannel: { key: k, hidden: !e.currentTarget.checked } })} />
                    <Item
                      bar={c() ? hexOf(c().color) : '#888888'}
                      name={c()?.label || k!}
                      value={st()?.tags?.[k!]}
                      on={chosen() === k || (picked().length > 1 && picked().includes(k!))}
                      onClick={(e) => (e.ctrlKey || e.metaKey ? toggle(k!) : setPicked([k!]))}
                    />
                  </Show>
                </div>
              );
            }}
          </For>
        </div>
        <Show when={picked().length}>
          <h4>{t('ui.picked')}</h4>
          <p class="picked">{picked().join(', ')}</p>
          <div class="row wrap">
            <button class="picked-up" title={t('ui.picked_up')} onClick={() => cmd({ MoveChannels: { keys: picked(), up: true } })}>▲</button>
            <button class="picked-down" title={t('ui.picked_down')} onClick={() => cmd({ MoveChannels: { keys: picked(), up: false } })}>▼</button>
            <button onClick={() => cmd({ AddGroup: { name: `${t('ui.group')} ${(lay()?.groups.length ?? 0) + 1}`, members: picked() } })}>{t('ui.make_group')}</button>
            <button title={t('channels.make_bus_tip')} onClick={() => cmd({ AddBus: { name: `${t('ui.bus')} ${(lay()?.buses.length ?? 0) + 1}`, lines: picked(), radix: lay()?.radix ?? 'Hex' } })}>
              {t('ui.make_bus')}
            </button>
            <Show when={picked().length > 1}>
              <button title={t('ui.one_bus_tip')} onClick={() => cmd({ AddHint: { Group: { lines: [...picked()].sort() } } })}>{t('ui.one_bus')}</button>
            </Show>
          </div>
        </Show>
        <Show when={(lay()?.channels ?? []).some((c: { analog?: boolean }) => c.analog)}>
          <div class="row wrap math">
            <span title={t('ui.math_hint')}>{t('ui.math')}</span>
            <input ref={mathName} class="math-name" style={{ width: '5em' }} placeholder={t('ui.math_name')} />
            <span>=</span>
            <input ref={mathExpr} class="math-new" style={{ width: '11em' }} placeholder="A0 - A1" title={t('ui.math_hint')} onKeyDown={(e) => e.key === 'Enter' && !e.isComposing && addMath()} />
            <button class="math-add" onClick={addMath}>{t('ui.math_add')}</button>
          </div>
        </Show>
        <For each={(lay()?.groups ?? []) as { id: number; name: string; members: string[]; collapsed: boolean }[]} keyed={false}>
          {(g) => (
            <div class="row">
              <span class="grow cut">▤ {g().name} ({g().members.join(' ')})</span>
              <label>
                <input type="checkbox" checked={g().collapsed} onChange={(e) => cmd({ CollapseGroup: { id: g().id, collapsed: e.currentTarget.checked } })} />
                {t('ui.folded')}
              </label>
              <button class="quiet" title={t('ui.remove')} onClick={() => cmd({ RemoveGroup: g().id })}>×</button>
            </div>
          )}
        </For>
        <h4>{t('channels.values')}</h4>
        <label class="field">
          <span>{t('ui.ann_layers')}</span>
          <input type="number" min={0} max={8} value={lay()?.ann_layers ?? 0} onChange={(e) => cmd({ SetAnnLayers: Number(e.currentTarget.value) })} />
        </label>
        <label class="field">
          <span>{t('ui.radix')}</span>
          <select data-radix value={lay()?.radix} onChange={(e) => cmd({ SetRadix: e.currentTarget.value })}>
            <For each={RADIX}>{(r) => <option value={r}>{t(`radix.${r.toLowerCase()}`)}</option>}</For>
          </select>
        </label>
        <label class="field" title={t('ui.csv_every_hint')}>
          <span>{t('ui.csv_every')}</span>
          <input class="csv-every" placeholder="1 ms" value={st()?.csv_every != null ? fmtSecs(st().csv_every) : ''} onChange={(e) => cmd({ SetCsvEvery: { every: e.currentTarget.value } })} />
        </label>
      </Show>
    </>
  );
}
const RADIX = ['Hex', 'Dec', 'Bin', 'Ascii'];

const VERDICT = ['pass', 'likely', 'doubt', 'doubt', 'doubt'];

/** A claim as the claims panel lists it (`state.rs` claims_of). */
interface ClaimRow {
  title: string;
  status: number;
  verdict: string;
  score: number;
  flags: string[];
  layers: { name: string; len: number }[];
  hidden: boolean;
}

/** The claims of the recordings under the one open (each one's analysis, run apart on its bytes): those captured with
 * it, then the compared one; read only, shown on the waveform or not. */
export function RefClaims() {
  const r = () => st()?.reference;
  return (
    <>
      <For each={st()?.beside ?? []}>
        {(b: { of: number; title: string; claims: OtherClaims | null }) => (
          <>
            <h4 class="beside-claims">{b.title}</h4>
            <button onClick={() => cmd({ CloseBeside: { of: b.of } })}>{t('beside.close')}</button>
            <OtherClaimList claims={b.claims} analysing hide={(claim, hidden) => cmd({ HideBesideClaim: { of: b.of, claim, hidden } })} />
          </>
        )}
      </For>
      <Show when={r()}>
        <h4 class="ref-claims">{t('ref.claims')} · {r().title}</h4>
        <OtherClaimList claims={r().claims} analysing={r().analysing} hide={(claim, hidden) => cmd({ HideReferenceClaim: { claim, hidden } })} />
      </Show>
    </>
  );
}

interface OtherClaims {
  error?: string | null;
  claims: ClaimRow[];
}

function OtherClaimList(p: { claims: OtherClaims | null; analysing: boolean; hide: (claim: number, hidden: boolean) => void }) {
  return (
    <Show when={p.claims} fallback={<p class="dim">{p.analysing ? t('ref.analysing') : t('msg.no_analysis')}</p>}>
      {(a) => (
        <>
          <Show when={a().error}><p class="err">{a().error}</p></Show>
          <Show when={!a().claims.length}><p>{t('msg.no_claims')}</p></Show>
          <For each={a().claims}>
            {(c, i) => (
              <div class="claim ref-claim">
                <div class="row">
                  <span class={`dot v-${VERDICT[c.status] ?? 'doubt'}`} />
                  <b>{c.title}</b>
                  <span class="dim">{c.verdict} · {c.score.toFixed(2)}</span>
                </div>
                <Show when={c.flags.length}><div class="warn small">{c.flags.join(' · ')}</div></Show>
                <div class="small">{c.layers.map((l) => `${l.name} ${l.len}`).join(' · ')}</div>
                <label>
                  <input type="checkbox" checked={!c.hidden} onChange={(e) => p.hide(i(), !e.currentTarget.checked)} />
                  {t('ui.on_wave')}
                </label>
              </div>
            )}
          </For>
        </>
      )}
    </Show>
  );
}

export type ClaimAct = 'not' | 'is' | 'bus' | 'term';
const ACTS: [ClaimAct, string][] = [
  ['not', 'ui.not_this'],
  ['is', 'ui.hint_is'],
  ['bus', 'ui.one_bus'],
  ['term', 'ui.terminal'],
];

/** What is said of claim `i`: not this, it is… (the form of a decode by hand filled with it), its lines one bus,
 * its terminal. */
export async function claimAct(i: number, act: ClaimAct) {
  const c = st()?.claims?.claims?.[i];
  if (!c) return;
  if (act === 'not') return cmd({ AddHint: c.not });
  if (act === 'bus') return cmd({ AddHint: c.one_bus });
  if (act === 'is') {
    const ps = await protocols();
    const p = ps.find((x) => x.name === c.protocol);
    const pins = Object.fromEntries(c.roles as [string, string][]);
    const set = p ? Math.max(0, p.role_sets.findIndex((rs) => Object.keys(pins).every((r) => rs.some((x) => x.name === r)))) : 0;
    setDecodeForm({ protocol: c.protocol, set, pins, settings: typeof c.baud === 'number' ? { baud: String(Math.round(c.baud)) } : {} });
    return showPanel('decode');
  }
  const source = { Claim: i };
  if (!(st()?.term_sources ?? []).some((s: { source: unknown }) => JSON.stringify(s.source) === JSON.stringify(source))) return setNotice(t('term.none'));
  void openTerminal(source);
}

/** A claim's acts as a menu's items, under its title. */
export function claimMenuItems(i: number, title: string): MenuItem[] {
  return [{ label: `— ${title}`, run: () => {} }, ...ACTS.map(([a, k]) => ({ label: t(k), run: () => void claimAct(i, a) }))];
}

/** The hints in use as chips (× lets one go, the part read again). */
export function HintChips() {
  return (
    <Show when={st()?.doc}>
      <div class="chips">
        <b>{t('ui.hints')}</b>
        <Show when={!(st()?.hints ?? []).length}><span class="dim small">{t('ui.hints_none')}</span></Show>
        <For each={st()?.hints ?? []}>
          {(h: { label: string }, i) => (
            <button class="chip" title={t('ui.cancel')} onClick={() => cmd({ RemoveHint: i() })}>
              {h.label} ×
            </button>
          )}
        </For>
        <Show when={(st()?.hints ?? []).length > 1}>
          <button onClick={() => cmd('ClearHints')}>{t('ui.clear_hints')}</button>
        </Show>
        <button onClick={() => cmd('UseForCapture')}>{t('ui.use_for_capture')}</button>
      </div>
      <Show when={(st()?.hints ?? []).length && st()?.manual?.length}><p class="warn small">{t('ui.hints_waiting')}</p></Show>
    </Show>
  );
}

/** A row of the results (the core's `summary::Row`). */
interface SummaryRow {
  section: 'recording' | 'buses' | 'quality' | 'verdict';
  level: Level;
  text: string;
  go: unknown | null;
  rate_hz: number | null;
}
/** A bus found, as the results list it (the core's `results::BusRow`). */
interface BusRow {
  claim: number;
  level: Level;
  name: string;
  lines: string;
  value: string;
  warn: string | null;
}
/** What a recording gave, in order (the core's `results::Results`). */
interface Results {
  level: Level;
  headline: string;
  verdict: SummaryRow[];
  buses: BusRow[];
  no_buses: SummaryRow | null;
  /** under the buses, what the lines in none of them do */
  lines: SummaryRow[];
  quality: SummaryRow[];
  recording: SummaryRow[];
  advice: string | null;
  offer_conditions: boolean;
}
const results = (): Results | null => st()?.results ?? null;

/** Where a row leads: its place (a bus: chosen, the waveform and the results list on its first item). */
async function goTo(go: unknown) {
  const o = await cmd({ ShowSummaryTarget: go });
  if (o.ok && go && typeof go === 'object' && ('Bus' in go || 'Findings' in go)) showPanel('list');
}

/** Rows with a dot each, a click leading where they do; a rate too low offers to capture again at the one needed. */
function Rows(p: { of: SummaryRow[] }) {
  const again = async (hz: number) => {
    const o = await cmd({ CaptureAtRate: { rate_hz: hz } });
    if (o.ok) setNotice(t('summary.rate_set').replace('{rate}', fmtRate(hz)));
  };
  return (
    <For each={p.of} keyed={false}>
      {(r) => (
        <div class="summary-row" data-section={r().section} data-level={r().level}>
          <Said level={r().level} text={r().text} onClick={r().go ? () => void goTo(r().go) : undefined} />
          <Show when={r().rate_hz}>
            <button data-capture-at onClick={() => void again(r().rate_hz!)}>{t('summary.capture_at')}</button>
          </Show>
        </div>
      )}
    </For>
  );
}

/** "Results": a line that says how it went, the verdict where something judges the recording, the buses found, how
 * well they read, the recording's state, the way to set conditions (the desktop app's summary.rs). */
export function SummaryPanel() {
  const r = results;
  return (
    <div class="summary">
      <Title>{t('results.title')}</Title>
      <Show when={r()}>
        <div class="headline" data-headline={r()!.level}>
          <Said level={r()!.level} text={r()!.headline} />
        </div>
        <Show when={r()!.verdict.length || st()?.run}>
          <h4>{t('summary.verdict')}</h4>
          <Rows of={r()!.verdict} />
          <Show when={st()?.run || st()?.verdicts}>
            <Show when={st()?.run && runProgress()?.dir === st()?.run?.dir ? runProgress() : null}>
              {(p) => (
                <>
                  <Hint>{t('ui.run_verifying')}</Hint>
                  <progress class="fill" max={1} value={p().progress} />
                </>
              )}
            </Show>
            <Acts
              of={[
                { name: '◀ NG', tip: t('run.prev_ng'), run: () => void runId('run.prev_ng') },
                { name: 'NG ▶', tip: t('run.next_ng'), run: () => void runId('run.next_ng') },
                { name: t('results.run_table'), run: () => showPanel('run') },
              ]}
            />
          </Show>
        </Show>
        <Show when={st()?.doc}>
          <h4>{t('panel.claims')}</h4>
          <Buses />
          <Show when={r()!.quality.length}>
            <h4>{t('summary.quality')}</h4>
            <Rows of={r()!.quality} />
          </Show>
          <h4>{t('summary.recording')}</h4>
          <Rows of={r()!.recording} />
          <Show when={r()!.advice}>
            <p data-advice>{r()!.advice}</p>
          </Show>
          <Show when={r()!.offer_conditions}>
            <h4>{t('summary.verdict')}</h4>
            <Hint>{t('results.conditions_none')}</Hint>
            <button data-set-conditions onClick={() => (setUnfoldOptional(true), showPanel('capture'))}>{t('results.set_conditions')}</button>
          </Show>
        </Show>
      </Show>
    </div>
  );
}

/** The buses found: a line each (a click chooses it, a right click says something of it), what the user said of the
 * reading, a bus added by hand; the compared recording's under its name. */
function Buses() {
  const chosen = () => {
    const s = st()?.detail?.subject;
    return s?.Bus ?? s?.Item?.claim ?? null;
  };
  const menu = (e: MouseEvent, b: BusRow) => {
    e.preventDefault();
    showMenu(e.clientX, e.clientY, [...claimMenuItems(b.claim, `${b.name} (${b.lines})`), { label: t('results.name_lines'), run: () => void cmd({ NameByRoles: b.claim }) }]);
  };
  return (
    <>
      <Show when={results()?.no_buses}>{(n) => <Said level={n().level} text={n().text} />}</Show>
      <For each={results()?.buses ?? []} keyed={false}>
        {(b) => (
          <Item
            data={{ 'data-bus-row': String(b().claim) }}
            dot={levelDot(b().level)}
            name={b().name}
            detail={b().lines}
            value={b().value}
            plain={b().level !== 'ok'}
            warn={b().warn}
            on={chosen() === b().claim}
            onClick={() => void goTo({ Bus: { claim: b().claim } })}
            onContextMenu={(e) => menu(e, b())}
          />
        )}
      </For>
      <For each={results()?.lines ?? []} keyed={false}>{(n) => <Said level={n().level} text={n().text} />}</For>
      <Acts
        of={[
          { name: t('results.add_bus'), run: () => showPanel('decode') },
          { name: t('ui.analyze_again'), run: () => void runId('analysis.run') },
        ]}
      />
      <Show when={(st()?.hints ?? []).length || (st()?.manual ?? []).length}>
        <HintChips />
        <Show when={(st()?.manual ?? []).length}>
          <Hint>{t('ui.manual_note')}</Hint>
        </Show>
      </Show>
      <RefClaims />
    </>
  );
}

/** What is analyzed: all of the part, a range of it (the selection's) or a segment of a marker stream; and the
 * analysis carried out (the document as analyze writes it, the annotation rows into the file). */
export function AnalysisPanel() {
  return (
    <Show when={st()?.doc} fallback={<None />}>
      {/* what is analyzed: all of the part, or a range of it (the selection's) */}
      <div class="row wrap" data-analysis-range>
        <span>{t('ui.analysis_range')}:</span>
        <Show when={st()?.analysis_range} fallback={<span class="dim">{t('ui.analysis_whole')}</span>}>
          {(r) => <b>{`${r().from} – ${r().to} (${r().length})`}</b>}
        </Show>
        <button data-analyze-selection disabled={!st()?.measure?.selection} onClick={() => cmd({ AnalyzeRange: { range: [st().measure.selection.t0, st().measure.selection.t1] } })}>{t('analysis.range')}</button>
        <button data-analyze-whole disabled={!st()?.analysis_range} onClick={() => cmd({ AnalyzeRange: { range: null } })}>{t('analysis.whole')}</button>
      </div>
      <MarkerSegments />
      <div class="row wrap">
        <button onClick={() => cmd('ExportAnalysis')}>{t('ui.export_analysis')}</button>
        <button onClick={() => cmd('SaveAnnotations')}>{t('ui.save_annotations')}</button>
      </div>
    </Show>
  );
}

/** The definitions the analysis reads (directories or device packs chosen in the browser), of the settings. */
export function DefinitionsPanel() {
  type Line = { tone: 'pass' | 'dim' | 'warn' | 'fail'; text: string };
  type Def = {
    dir: string;
    devices: string | null;
    error: string | null;
    packs: string[];
    tables: { path: string; lines: Line[] }[];
  };
  const defs = (): Def[] => st()?.definitions ?? [];
  return (
    <>
      <h4>{t('ui.definitions')}</h4>
      <Dim>{t('web.definitions')}</Dim>
      <For each={defs()}>
        {(d: Def) => (
          <div class="def" data-definition={d.dir}>
            <div class="row">
              <b class="grow">{d.dir}</b>
              <button title={t('ui.remove')} onClick={() => removeDefinitions(d.dir)}>×</button>
            </div>
            <Show
              when={!d.error}
              fallback={<p class="small error">{d.error}</p>}
            >
              <p class="dim small">
                {d.packs.length ? `${t('ui.devices_read')}: ${d.packs.join(', ')}` : t('ui.no_devices')}
              </p>
              {/* its protocol tables and marker dialects, each with what it did on the recording (as the drafts' rows) */}
              <For each={d.tables}>
                {(r) => (
                  <div data-definition-table={r.path}>
                    <p class="small mono">{r.path}</p>
                    <For each={r.lines}>{(l) => <p class={`small draft-${l.tone}`}>{l.text}</p>}</For>
                  </div>
                )}
              </For>
            </Show>
          </div>
        )}
      </For>
      <div class="row wrap">
        <button data-def-dir onClick={() => pickDefinitions(true)}>{t('ui.definitions_add')}</button>
        <button data-def-files onClick={() => pickDefinitions(false)}>{t('web.definitions_files')}</button>
      </div>
      <p>
        <a href="#" data-drafts-link onClick={(e) => (e.preventDefault(), showPanel('drafts'))}>{t('settings.drafts_link')}</a>
      </p>
    </>
  );
}

/** The marker segments (§18.151, the core's `Session::marker_choices`): the marker stream's line and dialect (found,
 * or chosen: `SetMarkerStream`), the stream found, its segments each with Analyze (`AnalyzeSegment`, then the segment
 * shown), all of the part again, the segments written out (`ExportSegments`); as the desktop app offers them. */
function MarkerSegments() {
  type Row = { path: string; depth: number; s: number; e: number; problems: number; from: string; to: string };
  type Stream = { pin?: string | null; dialect?: string | null };
  const m = () => st()?.marker_segments;
  const stream = (): Stream => m()?.stream ?? {};
  const choose = (k: 'pin' | 'dialect', v: string) => {
    const s: Stream = { ...stream(), [k]: v || null };
    void cmd({ SetMarkerStream: s });
  };
  const analyze = (r: Row) => {
    void cmd({ AnalyzeSegment: r.path });
    const w = Math.max(1, r.e - r.s);
    void cmd({ ShowRange: { t0: r.s - w * 0.05, t1: r.e + w * 0.05 } });
  };
  return (
    <Show when={st()?.doc}>
      <div data-marker-segments>
        <h4>{t('ui.marker_segments')}</h4>
        <Dim>{t('ui.marker_segments_hint')}</Dim>
        <div class="row wrap">
          <label>
            {t('ui.marker_line')}:{' '}
            <select ref={holds(() => stream().pin ?? '')} data-marker-line value={stream().pin ?? ''} onChange={(e) => choose('pin', e.currentTarget.value)}>
              <option value="">{t('ui.marker_found')}</option>
              <For each={m()?.lines ?? []}>{(l: string) => <option value={l}>{l}</option>}</For>
            </select>
          </label>
          <label>
            {t('ui.marker_dialect')}:{' '}
            <select ref={holds(() => stream().dialect ?? '')} data-marker-dialect value={stream().dialect ?? ''} onChange={(e) => choose('dialect', e.currentTarget.value)}>
              <option value="">{t('ui.marker_found')}</option>
              <For each={m()?.dialects ?? []}>{(d: string) => <option value={d}>{d}</option>}</For>
            </select>
          </label>
        </div>
        <Show when={m()?.found} fallback={<p class="dim small" data-marker-none>{t('ui.marker_none')}</p>}>
          {(f) => <p class="small" data-marker-found>{`${f().bus} · ${f().dialect} · ${f().segments} ${t('ui.segments')}`}</p>}
        </Show>
        <Show when={m()?.segment}>
          {(g) => (
            <p class="small" data-segment-in-view>
              {t('ui.segment_in_view')}: <b>{`${g().path} (${g().from} – ${g().to})`}</b>
            </p>
          )}
        </Show>
        <div class="segments">
          <For each={m()?.found?.list ?? []}>
            {(r: Row) => (
              <div class="row" data-segment={r.path} style={{ 'padding-left': `${12 * Math.max(0, r.depth - 1)}px` }}>
                <span class={`mono small${r.problems ? ' draft-warn' : ''}`} style={{ 'font-weight': m()?.asked === r.path ? 'bold' : undefined }}>{r.path}</span>
                <span class="dim small grow">{`${r.from} – ${r.to}`}</span>
                <button aria-label={`${t('ui.segment_analyze')} ${r.path}`} onClick={() => analyze(r)}>{t('ui.segment_analyze')}</button>
              </div>
            )}
          </For>
        </div>
        <div class="row wrap">
          <button data-segment-whole disabled={!m()?.asked} onClick={() => cmd({ AnalyzeSegment: null })}>{t('ui.segment_whole')}</button>
          <button data-segments-export disabled={!m()?.found} onClick={() => cmd('ExportSegments')}>{t('ui.segments_export')}</button>
        </div>
      </div>
    </Show>
  );
}

/** The definitions written here (the core's `drafts`, kept in this browser: `drafts.ts`): each one's place and what
 * it did on the recording (else why not), Edit and ×; a place and a text from a template, Apply (refused: the fields
 * kept, why under them). */
export function DraftsPanel() {
  type Row = { path: string; lines: { tone: 'pass' | 'dim' | 'warn' | 'fail'; text: string }[] };
  const rows = (): Row[] => st()?.drafts ?? [];
  const [path, setPath] = createSignal('');
  const [text, setText] = createSignal('');
  const [why, setWhy] = createSignal<string | null>(null);
  const [templates, setTemplates] = createSignal<{ key: string; path: string; text: string }[]>([]);
  void draftTemplates().then(setTemplates);
  const start = (p: string, x: string) => {
    setPath(p);
    setText(x);
    setWhy(null);
  };
  return (
    <div data-drafts>
      <Dim>{t('ui.drafts_hint')}</Dim>
      <For each={rows()}>
        {(r: Row) => (
          <div class="def" data-draft={r.path}>
            <div class="row">
              <b class="grow mono">{r.path}</b>
              <button data-draft-edit onClick={() => start(r.path, draftText(r.path))}>{t('ui.draft_edit')}</button>
              <button title={t('ui.remove')} onClick={() => void removeDraft(r.path)}>×</button>
            </div>
            <For each={r.lines}>{(l) => <p class={`small draft-${l.tone}`}>{l.text}</p>}</For>
          </div>
        )}
      </For>
      <div class="row wrap">
        <span>{t('ui.draft_template')}:</span>
        <For each={templates()}>
          {(x) => <button data-draft-template={x.key} onClick={() => start(x.path, x.text)}>{t(x.key)}</button>}
        </For>
      </div>
      <label class="row">
        <span>{t('ui.draft_path')}:</span>
        <input data-draft-path class="grow mono" value={path()} onInput={(e) => setPath(e.currentTarget.value)} />
      </label>
      <DraftEditor path={path()} text={text()} setText={setText} />
      <Show when={why()}><p class="small error" data-draft-error>{why()}</p></Show>
      <div class="row wrap">
        <button
          data-draft-apply
          disabled={!path().trim() || !text().trim()}
          onClick={async () => setWhy(await putDraft(path(), text()))}
        >
          {t('ui.draft_apply')}
        </button>
      </div>
    </div>
  );
}

/** A definition's text: a text field over its text coloured as TOML (the core's `draft_text` pieces, `.tk-*`), and
 * what may be written at the cursor under it (keys, values, sections by its place), one chosen by a click or with the
 * keys (the core's `draft_text::Pick`: Ctrl+Space opens the list with the first picked or puts the only one in, up
 * and down pick, Enter puts it in, Esc closes) (the word before the cursor replaced, the cursor after it), as the
 * desktop app's. */
function DraftEditor(p: { path: string; text: string; setText: (s: string) => void }) {
  let ta!: HTMLTextAreaElement;
  let pre!: HTMLPreElement;
  const [info, setInfo] = createSignal<(DraftInfo & { text: string; path: string }) | null>(null);
  // the list picked from with the keys: closed, or open with one picked (draft_text::Pick's rule)
  const [pick, setPick] = createSignal<{ open: boolean; at: number }>({ open: false, at: 0 });
  let asked = 0;
  const ask = () => {
    const n = ++asked;
    const [path, text] = [p.path, p.text];
    const cur = ta ? ta.selectionStart : text.length;
    void draftInfo(path, text, cur).then((x) => n === asked && setInfo({ ...x, text, path }));
  };
  createEffect(
    () => [p.text, p.path],
    () => ask(),
  );
  // the pieces as spans (none while the pieces are another text's)
  const shown = () => {
    const x = info();
    const s = p.text;
    if (!x || x.text !== s) return [s, '\n'];
    const out: (string | HTMLElement)[] = [];
    let at = 0;
    for (const [a, b, kind] of x.tokens) {
      if (a > at) out.push(s.slice(at, a));
      const span = document.createElement('span');
      span.className = `tk-${kind}`;
      span.textContent = s.slice(a, b);
      out.push(span);
      at = b;
    }
    out.push(s.slice(at) + '\n');
    return out;
  };
  const items = () => {
    const x = info();
    return x && x.text === p.text && x.path === p.path && document.activeElement === ta ? x.items.slice(0, 16) : [];
  };
  const complete = (k: number) => {
    setPick({ open: false, at: 0 });
    const x = info();
    const c = x?.items[k];
    if (!x || !c || x.text !== p.text) return;
    const cur = ta.selectionStart;
    const s = p.text;
    p.setText(s.slice(0, x.from) + c.insert + s.slice(cur));
    const at = x.from + c.insert.length;
    queueMicrotask(() => {
      ta.focus();
      ta.setSelectionRange(at, at);
      ask();
    });
  };
  return (
    <>
      <div class="draft-edit">
        <pre class="draft-hl mono" aria-hidden="true" ref={pre}>{shown()}</pre>
        <textarea
          ref={ta}
          data-draft-text
          class="draft-text mono"
          aria-label={t('ui.draft_text')}
          rows={12}
          wrap="off"
          spellcheck={false}
          value={p.text}
          onInput={(e) => p.setText(e.currentTarget.value)}
          onScroll={() => {
            pre.scrollTop = ta.scrollTop;
            pre.scrollLeft = ta.scrollLeft;
          }}
          onKeyUp={(e) => !e.ctrlKey && !e.metaKey && ask()}
          onClick={ask}
          onFocus={ask}
          onBlur={() => {
            setPick({ open: false, at: 0 });
            setInfo((x) => (x ? { ...x } : x));
          }}
          onKeyDown={(e) => {
            const n = items().length;
            const pk = pick();
            const at = Math.min(pk.at, Math.max(n - 1, 0));
            const open = pk.open && n > 0;
            const take = () => {
              e.preventDefault();
              e.stopPropagation();
            };
            if (e.key === ' ' && (e.ctrlKey || e.metaKey)) {
              take();
              if (n === 0) return;
              if (open) complete(at);
              else if (n === 1) complete(0);
              else setPick({ open: true, at: 0 });
            } else if (!open || e.ctrlKey || e.metaKey || e.altKey || e.shiftKey) {
              return;
            } else if (e.key === 'ArrowDown') {
              take();
              setPick({ open: true, at: (at + 1) % n });
            } else if (e.key === 'ArrowUp') {
              take();
              setPick({ open: true, at: (at + n - 1) % n });
            } else if (e.key === 'Enter') {
              take();
              complete(at);
            } else if (e.key === 'Escape') {
              take();
              setPick({ open: false, at: 0 });
            }
          }}
        />
      </div>
      <Show when={items().length}>
        <div class="row wrap" data-draft-complete>
          <span class="dim small">{t('ui.draft_complete')}:</span>
          <For each={items()}>
            {(c, k) => (
              <button
                class={`mono small${pick().open && Math.min(pick().at, items().length - 1) === k() ? ' on' : ''}`}
                aria-current={pick().open && Math.min(pick().at, items().length - 1) === k() ? 'true' : undefined}
                title={c.detail}
                onMouseDown={(e) => e.preventDefault()}
                onClick={() => complete(k())}
              >
                {c.label}
              </button>
            )}
          </For>
        </div>
      </Show>
    </>
  );
}

export let focusSearch: () => void = () => {};

/** "Find": what was read (a word of the results), the next error / edge / short pulse, a pattern of several channels,
 * the markers. */
export function SearchPanel() {
  const [q, setQ] = createSignal(st()?.search?.query ?? '');
  let input!: HTMLInputElement;
  focusSearch = () => input?.focus();
  const s = () => st()?.search;
  const go = () => cmd({ Search: input.value });
  const chosen = () => st()?.detail?.subject?.Marker ?? null;
  return (
    <>
      <Title>{t('side.find')}</Title>
      <h4>{t('find.values')}</h4>
      <div class="row">
        <input
          ref={input}
          class="grow search"
          aria-label={t('panel.search')}
          placeholder={t('msg.search_hint')}
          value={q()}
          onInput={(e) => setQ(e.currentTarget.value)}
          // the query goes when it is committed (Enter), so a word in conversion (IME) is not searched half-made
          onKeyDown={(e) => e.key === 'Enter' && !e.isComposing && go()}
        />
        <button title={t('panel.search')} onClick={go}>▶</button>
      </div>
      <Show when={s()?.query}>
        <div class="row">
          {s().count} {t('ui.hits')}
          <button title={t('ui.prev')} onClick={() => cmd('SearchPrev')}>◀</button>
          <button title={t('ui.next')} onClick={() => cmd('SearchNext')}>▶</button>
        </div>
      </Show>
      <Hint>{t('ui.search_help')}</Hint>
      <h4>{t('find.jump')}</h4>
      <table class="jump">
        <tbody>
          <For each={['error', 'edge', 'glitch']}>
            {(k) => (
              <tr>
                <td>{t(`find.${k}`)}</td>
                <td><button title={t(`${k}.prev`)} aria-label={t(`${k}.prev`)} onClick={() => runId(`${k}.prev`)}>◀</button></td>
                <td><button title={t(`${k}.next`)} aria-label={t(`${k}.next`)} onClick={() => runId(`${k}.next`)}>▶</button></td>
              </tr>
            )}
          </For>
        </tbody>
      </table>
      <h4>{t('find.waves')}</h4>
      <button onClick={() => showPanel('pattern')}>{t('find.pattern')}</button>
      <h4>{t('panel.markers')}</h4>
      <Show when={!(st()?.markers ?? []).length}>
        <Hint>{t('find.no_markers')}</Hint>
      </Show>
      <For each={(st()?.markers ?? []) as { id: number; name: string; note: string; color: string | null; at: string }[]} keyed={false}>
        {(m) => <Item bar={m().color ?? '#f2a63b'} name={m().name} detail={m().note} value={m().at} on={chosen() === m().id} onClick={() => void cmd({ JumpMarker: m().id })} />}
      </For>
      <div class="row wrap">
        <button disabled={!st()?.doc} onClick={() => cmd({ AddMarker: { t: null, name: null } })}>{t('ui.add_marker')}</button>
        <button onClick={() => showPanel('markers')}>{t('find.markers')}</button>
      </div>
    </>
  );
}

/** "Measure": the tools by what they are for, each a line; one opens under the waveform. */
export function ToolsPanel() {
  const GROUPS: [string, [Kind, string][]][] = [
    ['tools.time', [['stats', 'tools.stats'], ['periods', 'tools.periods'], ['delays', 'tools.delays']]],
    ['tools.compare', [['compare', 'tools.other']]],
    ['tools.analog', [['spectrum', 'tools.spectrum'], ['xy', 'tools.xy'], ['persist', 'tools.persist']]],
  ];
  const none = (head: string) => head === 'tools.analog' && !(st()?.doc?.analog ?? []).length;
  return (
    <>
      <Title>{t('side.measure')}</Title>
      <For each={GROUPS}>
        {([head, tools]) => (
          <>
            <h4>{t(head)}</h4>
            <Show when={!none(head)} fallback={<Hint>{t('tools.no_analog')}</Hint>}>
              <For each={tools}>
                {([k, about]) => <Item data={{ 'data-tool': k }} name={t(`panel.${k}`)} detail={t(about)} on={openTools().includes(k)} onClick={() => showPanel(k)} />}
              </For>
            </Show>
          </>
        )}
      </For>
    </>
  );
}

export function JobsPanel() {
  return (
    <div>
      <Show when={(st()?.jobs ?? []).length} fallback={<p class="dim">{t('ui.no_jobs')}</p>}>
        <For each={st()?.jobs ?? []}>
          {(j: { id: number; kind: string; label: string; state: string; live: boolean; error: string | null; progress: number }) => (
            <div class="row">
              <span class="job">{j.kind} {j.label}</span>
              <progress max={1} value={j.progress} />
              <span class="dim small">{j.state}{j.error ? `: ${j.error}` : ''}</span>
              <Show when={j.live}><button title={t('ui.cancel')} onClick={() => cmd({ CancelJob: j.id })}>×</button></Show>
            </div>
          )}
        </For>
      </Show>
    </div>
  );
}

export function RecordingPanel() {
  const d = () => st()?.doc;
  return (
    <Show when={d()} fallback={<None />}>
      <table class="kv">
        <tbody>
          <tr><td>{t('ui.file')}</td><td>{d().title}</td></tr>
          <tr><td>{t('ui.rate')}</td><td>{d().rate}</td></tr>
          <tr><td>{t('ui.lines')}</td><td>{d().lines.length} + {d().analog.length}</td></tr>
          <tr><td>{t('ui.changes')}</td><td>{d().changes}</td></tr>
          <tr><td>{t('ui.length')}</td><td>{d().length}</td></tr>
          <Show when={d().wall}><tr><td>{t('tb.wall')}</td><td>{d().wall}</td></tr></Show>
        </tbody>
      </table>
      <Show when={d().failed}>
        <p class="err">{t('doc.lost')}</p>
        <For each={d().losses}>{(l: { after_part: number; reason: string }) => <p>{t('doc.loss')} {l.after_part}: {l.reason}</p>}</For>
      </Show>
      <RecordingMore />
    </Show>
  );
}

/** The recording's parts (one chosen is opened) when there are several, what its file says of it as it
 * is, and its notes. */
export function RecordingMore() {
  const d = () => st()?.doc;
  return (
    <Show when={d()}>
      <Show when={d().parts.length > 1}>
        <h4>{t('doc.part')}</h4>
        <div class="row wrap" data-parts>
          <For each={d().parts as number[]}>
            {(n, i) => (
              <button class={{ on: i() === d().part }} onClick={() => i() !== d().part && cmd({ OpenPart: i() })}>
                {n}
              </button>
            )}
          </For>
        </div>
      </Show>
      <details>
        <summary>meta</summary>
        <pre class="small">{d().meta}</pre>
      </details>
      <h4>{t('panel.notes')}</h4>
      <For each={d().notes}>
        {(n: { time: string; text: string; withdrawn?: boolean }) => (
          <p>
            <span class="dim small">{n.time}</span>
            <br />
            {n.withdrawn ? <s class="dim" data-withdrawn title={t('notes.withdrawn')}>{n.text}</s> : n.text}
          </p>
        )}
      </For>
      <Show when={d().kind}>
        <NoteForm />
        <Dim>{t('web.notes_kept')}</Dim>
      </Show>
    </Show>
  );
}

/** The time now as the notes' log writes it ("2026-12-02T10:00:00+09:00"): the browser's clock and zone. */
function isoLocal(d = new Date()) {
  const p = (n: number) => String(Math.trunc(Math.abs(n))).padStart(2, '0');
  const off = -d.getTimezoneOffset();
  return (
    `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}T${p(d.getHours())}:${p(d.getMinutes())}:${p(d.getSeconds())}` +
    `${off >= 0 ? '+' : '-'}${p(off / 60)}:${p(off % 60)}`
  );
}

/** A note added to the recording (written into it; kept with it when saved). */
function NoteForm() {
  const [text, setText] = createSignal('');
  return (
    <div class="note-form">
      <textarea rows={2} placeholder={t('ui.note_hint')} value={text()} onInput={(e) => setText(e.currentTarget.value)} />
      <button
        disabled={!text().trim()}
        onClick={() => cmd({ AddNoteAt: { text: text(), time: isoLocal() } }).then((o) => o.ok && setText(''))}
      >
        {t('ui.add_note')}
      </button>
    </div>
  );
}

interface Form {
  protocol: string;
  set: number;
  pins: Record<string, string>;
  settings: Record<string, string>;
}

/** The bus the form describes (its settings as numbers where they take numbers), or what is wrong with it. */
function formBus(p: Protocol, f: Form): { bus?: object; error?: string } {
  const params: Record<string, unknown> = {};
  for (const [k, v] of Object.entries(f.settings)) {
    if (!v.trim()) continue;
    const s = p.settings.find((x) => x.key === k);
    if (!s) return { error: `no setting ${k}` };
    if (s.kind.int) {
      const n = Number(v);
      if (!Number.isInteger(n)) return { error: `${k}: ${v}` };
      params[k] = n;
    } else if (s.kind.float) {
      const n = Number(v);
      if (!Number.isFinite(n)) return { error: `${k}: ${v}` };
      params[k] = n;
    } else params[k] = s.kind.choice?.find((c) => String(c) === v) ?? v;
  }
  const pins = Object.entries(f.pins).filter(([, l]) => l);
  return { bus: { protocol: p.name, pins, params } };
}

/** The form of a decode by hand (shared: a claim's "It is…" fills it). */
const [decodeForm, setDecodeForm] = createSignal<Form>({ protocol: '', set: 0, pins: {}, settings: {} });

export function DecodePanel() {
  const [ps, setPs] = createSignal<Protocol[] | undefined>(undefined);
  void protocols().then(setPs);
  const [f, setF] = [decodeForm, setDecodeForm];
  const [err, setErr] = createSignal('');
  const proto = () => (ps() ?? []).find((p) => p.name === f().protocol) ?? ps()?.[0];
  const lines = () => (st()?.doc?.lines ?? []) as string[];
  const add = async () => {
    const p = proto();
    if (!p) return;
    const r = formBus(p, f());
    if (r.error) return setErr(r.error);
    const o = await cmd({ AddManualBus: r.bus });
    setErr(o.ok ? '' : (o.error ?? ''));
  };
  // the same bus as a hint: the automatic reading steered by it, not replaced
  const hint = async () => {
    const p = proto();
    if (!p) return;
    const r = formBus(p, f());
    if (r.error) return setErr(r.error);
    const o = await cmd({ AddHint: { Is: r.bus } });
    setErr(o.ok ? '' : (o.error ?? ''));
  };
  return (
    <Show when={st()?.doc} fallback={<None />}>
      <Dim>{t('ui.decode_hint')}</Dim>
      <table class="kv">
        <tbody>
          <tr>
            <td>{t('ui.protocol')}</td>
            <td>
              <select value={proto()?.name} onChange={(e) => setF({ protocol: e.currentTarget.value, set: 0, pins: {}, settings: {} })}>
                <For each={ps() ?? []}>{(p) => <option value={p.name} selected={p.name === proto()?.name}>{p.title}</option>}</For>
              </select>
            </td>
          </tr>
          <Show when={(proto()?.role_sets.length ?? 0) > 1}>
            <tr>
              <td>{t('ui.roles')}</td>
              <td>
                <For each={proto()!.role_sets}>
                  {(rs, k) => (
                    <button class={{ on: f().set === k() }} onClick={() => setF({ ...f(), set: k(), pins: {} })}>
                      {rs.map((r) => r.name.toUpperCase()).join(' ')}
                    </button>
                  )}
                </For>
              </td>
            </tr>
          </Show>
          <For each={proto()?.role_sets[Math.min(f().set, (proto()?.role_sets.length ?? 1) - 1)] ?? []}>
            {(r) => (
              <tr>
                <td>{r.name.toUpperCase()} {r.optional ? t('ui.optional') : ''}</td>
                <td>
                  <select ref={holds(() => f().pins[r.name] ?? '')} value={f().pins[r.name] ?? ''} onChange={(e) => setF({ ...f(), pins: { ...f().pins, [r.name]: e.currentTarget.value } })}>
                    <option value="">–</option>
                    <For each={lines()}>{(l) => <option value={l}>{l}</option>}</For>
                  </select>
                </td>
              </tr>
            )}
          </For>
          <For each={proto()?.settings ?? []}>
            {(s) => (
              <tr>
                <td>{s.label}</td>
                <td>
                  <Show
                    when={s.kind.choice}
                    fallback={
                      <input
                        placeholder={s.kind.int ? `${s.kind.int[0]}…${s.kind.int[1]}` : s.kind.float ? `${s.kind.float[0]}…${s.kind.float[1]}` : ''}
                        value={f().settings[s.key] ?? ''}
                        onInput={(e) => setF({ ...f(), settings: { ...f().settings, [s.key]: e.currentTarget.value } })}
                      />
                    }
                  >
                    <select value={f().settings[s.key] ?? ''} onChange={(e) => setF({ ...f(), settings: { ...f().settings, [s.key]: e.currentTarget.value } })}>
                      <option value="">–</option>
                      <For each={s.kind.choice}>{(c) => <option value={String(c)}>{String(c)}</option>}</For>
                    </select>
                  </Show>
                </td>
              </tr>
            )}
          </For>
        </tbody>
      </table>
      <Show when={err()}><p class="warn">{err()}</p></Show>
      <div class="row wrap">
        <button onClick={add}>{t('ui.add_decode')}</button>
        <button onClick={hint}>{t('ui.hint_add')}</button>
      </div>
      <Dim>{t('ui.hint_note')}</Dim>
      <h4>{t('ui.manual_buses')}</h4>
      <For each={st()?.manual ?? []} fallback={<Dim>{t('ui.auto_analysis')}</Dim>}>
        {(b: { protocol: string; pins: [string, string][]; params: object }, i) => (
          <div class="row">
            {(ps() ?? []).find((p) => p.name === b.protocol)?.title ?? b.protocol} ({b.pins.map(([r, l]) => `${r.toUpperCase()}=${l}`).join(' ')}) <span class="small">{Object.keys(b.params).length ? JSON.stringify(b.params) : ''}</span>
            <button onClick={() => cmd({ RemoveManualBus: i() })}>×</button>
          </div>
        )}
      </For>
    </Show>
  );
}

export const [binding, setBinding] = createSignal<string | null>(null);

export function KeysPanel() {
  const [rows, setRows] = createSignal<Awaited<ReturnType<typeof keysList>> | undefined>(undefined);
  const refetch = () => keysList().then(setRows);
  createEffect(
    () => [st()?.lang, JSON.stringify(st()?.layout?.radix), keysChanged()],
    () => void refetch(),
  );
  // the list again when a key is bound or the language changes (each change gives a new state)
  const again = (p: Promise<unknown>) => p.then(() => refetch());
  return (
    <div>
      <Show when={binding()} fallback={<Dim>{t('ui.keys_hint')}</Dim>}>
        <p class="accent">{t('ui.press_key')} {binding()} (Esc)</p>
      </Show>
      <table class="grid">
        <thead>
          <tr><th>{t('ui.command')}</th><th>{t('ui.key')}</th><th /></tr>
        </thead>
        <tbody>
          <For each={rows() ?? []}>
            {(r) => (
              <tr>
                <td title={r.id}>{r.label}</td>
                <td class="mono">{r.keys.join(', ')}</td>
                <td class="acts">
                  <button onClick={() => setBinding(r.id)}>{t('ui.bind')}</button>
                  <For each={r.keys}>{(k) => <button onClick={() => again(cmd({ UnbindKey: chord(k) }))}>× {k}</button>}</For>
                  <button title={t('ui.run')} onClick={() => runId(r.id)}>▶</button>
                </td>
              </tr>
            )}
          </For>
        </tbody>
      </table>
      <button onClick={() => again(cmd({ SetKeymap: { bindings: defaultBindings } }))}>{t('ui.default_keys')}</button>
    </div>
  );
}

/** "Ctrl+Shift+N" as the core's KeyChord. */
export function chord(s: string) {
  const parts = s === '+' ? ['+'] : s.split('+');
  const key = parts.pop() ?? '';
  const m = parts.map((x) => x.toLowerCase());
  return { ctrl: m.includes('ctrl'), shift: m.includes('shift'), alt: m.includes('alt'), key };
}
/** The keymap as it starts (the core's defaults: the first `keys` list seen). */
export let defaultBindings: unknown[] = [];
export async function rememberDefaultKeys() {
  const rows = await keysList();
  defaultBindings = rows.flatMap((r) => r.keys.map((k) => [chord(k), r.id]));
}

/** The capture side (`start.tsx`). */
export function CapturePanel() {
  return <SetupPanel />;
}

interface RunSection {
  path: string;
  file: string | null;
  part: number;
  ng: boolean;
}
interface RunResult {
  path: string;
  check: string;
  status: string;
  ng: boolean;
  reason: string;
  section: number | null;
}

/** A result's section shown: its capture (and part) opened first when another is open, as the desktop app does. */
async function showResult(x: RunResult) {
  const r = st()?.run;
  if (!r || x.section === null) return;
  const sec: RunSection = r.sections[x.section];
  const d = st()?.doc;
  const here = sec.file === r.here && d && d.parts[d.part] === sec.part;
  if (!here) {
    const k = r.captures.indexOf(sec.file);
    if (k < 0) return;
    await openRunCapture(k, sec.part);
    if (st()?.confirm) return; // asked first about the one open: shown once answered and asked again
  }
  cmd({ ShowSection: x.section });
}

/** The run's results and the recording's verdicts listed only where NG. */
function NgOnly() {
  return (
    <label class="small">
      <input type="checkbox" data-ng-only checked={!!st()?.run_ng_only} onChange={(e) => cmd({ RunNgOnly: e.currentTarget.checked })} />{' '}
      {t('ui.ng_only')}
    </label>
  );
}

/** A column's head of the run's results or the recording's verdicts: a click sorts by it, again descending, again
 * in their order (`RunSort`). */
function SortHead(p: { col: string; label: string }) {
  const now = () => {
    const s = st()?.run_sort as [string, boolean] | null;
    return s && s[0] === p.col ? s[1] : null;
  };
  return (
    <th class="link" data-sort={p.col} title={t('ui.sort_hint')} onClick={() => cmd({ RunSort: now() === null ? { column: p.col, desc: false } : now() === false ? { column: p.col, desc: true } : { column: null, desc: false } })}>
      {t(p.label)}
      {now() === null ? '' : now() ? ' ▼' : ' ▲'}
    </th>
  );
}

/** A row of the recording's verdicts (`Session::verdict_rows`). */
interface VerdictRow {
  section: number;
  part: number;
  here: boolean;
  at: string;
  length: string;
  path: string;
  status: string;
  ng: boolean;
  check: string;
  reason: string;
}

/** No run open: the verdicts the recording keeps (verify/verdicts.json), a check a row; a click shows the section
 * (its part opened first when another is in view). */
function Verdicts() {
  const v = () => st()?.verdicts;
  return (
    <>
      <p class="dim small">{t('ui.verdicts_hint')}</p>
      <div class="row">
        <button onClick={() => runId('run.prev_ng')}>{t('run.prev_ng')}</button>
        <button onClick={() => runId('run.next_ng')}>{t('run.next_ng')}</button>
        <NgOnly />
      </div>
      <table class="grid" data-verdicts>
        <thead>
          <tr>
            <SortHead col="Status" label="col.status" />
            <Show when={v()?.parts}><SortHead col="Part" label="doc.part" /></Show>
            <SortHead col="Time" label="col.time" />
            <SortHead col="Length" label="col.duration" />
            <SortHead col="Section" label="ui.section" />
            <SortHead col="Check" label="ui.check" />
            <SortHead col="Reason" label="ui.reason" />
          </tr>
        </thead>
        <tbody>
          <For each={v()?.rows ?? []}>
            {(x: VerdictRow) => (
              <tr class={{ ng: x.ng, link: true }} onClick={() => cmd({ ShowSection: x.section })}>
                <td>{x.status}</td>
                <Show when={v()?.parts}><td>{x.part}</td></Show>
                <td>{x.at}</td><td>{x.length}</td><td>{x.path}</td><td>{x.check}</td><td>{x.reason}</td>
              </tr>
            )}
          </For>
        </tbody>
      </table>
    </>
  );
}

/** The test run (its folder opened here, or served by `wireskein gui`): its summary, its captures, the NG steps, its results (a click
 * shows the section); its sections are the bands on the time axis. */
export function RunPanel() {
  const r = () => st()?.run;
  return (
    <Show
      when={r()}
      fallback={
        <Show when={st()?.verdicts} fallback={<>
          <p class="dim">{t('ui.no_run')}</p>
          <p><button data-run-open onClick={() => void pickRun()}>{t('ui.open_run')}</button></p>
          <p class="dim small">{t('web.run_native')}</p>
          <Show when={served()?.runs}>
            <p class="small"><a href="/browse" target="_blank">{t('web.run_browse')}</a></p>
          </Show>
        </>}>
          <Verdicts />
        </Show>
      }
    >
      <p class="small dim">{r().dir}</p>
      <Show when={r().error}>
        <p class="err">{t('ui.run_failed')}: {r().error}</p>
      </Show>
      <Show when={!r().error && !r().verified}>
        <p class="dim">{t('ui.run_verifying')}</p>
        {/* verified a section at a time (`runs.ts`): as the desktop app's bar */}
        <Show when={runProgress()?.dir === r().dir ? runProgress() : null}>
          {(p) => (
            <div class="row run-progress">
              <progress max={1} value={p().progress} />{' '}
              <span class="small" data-run-judged>
                {p().judged[1] > 0 ? `${p().judged[0]} / ${p().judged[1]} ${t('ui.run_judged')}` : `${Math.round(p().progress * 100)} %`}
              </span>
            </div>
          )}
        </Show>
      </Show>
      <Show when={r().verified}>
        <p class={{ ng: r().ng }} data-run-summary>{r().summary}</p>
      </Show>
      <div class="row wrap">
        <For each={r().captures}>
          {(c: string, k) => (
            <button class={{ on: c === r().here }} onClick={() => c !== r().here && openRunCapture(k())}>{c}</button>
          )}
        </For>
      </div>
      <div class="row">
        <button onClick={() => runId('run.prev_ng')}>{t('run.prev_ng')}</button>
        <button onClick={() => runId('run.next_ng')}>{t('run.next_ng')}</button>
        <button onClick={() => cmd('CloseRun')}>{t('ui.close_run')}</button>
        <NgOnly />
      </div>
      <RunVsRecorded rows={r().compare ?? []} />
      <table class="grid">
        <thead>
          <tr>
            <SortHead col="Status" label="col.status" />
            <SortHead col="Section" label="ui.section" />
            <SortHead col="Check" label="ui.check" />
            <SortHead col="Reason" label="ui.reason" />
          </tr>
        </thead>
        <tbody>
          <For each={r().results}>
            {(x: RunResult) => (
              <tr class={{ ng: x.ng, link: x.section !== null }} onClick={() => showResult(x)}>
                <td>{x.status}</td><td>{x.path}</td><td>{x.check}</td><td>{x.reason}</td>
              </tr>
            )}
          </For>
        </tbody>
      </table>
    </Show>
  );
}

/** A check of a section in the run beside the recording's own verdict (`Session::run_vs_recorded`). */
type CompareRow = { path: string; check: string; differs: boolean; run: string | null; recorded: string | null; run_ng: boolean; recorded_ng: boolean; run_reason: string; recorded_reason: string };

/** The recording's own verdicts (verify --mark) beside the run's: those that differ, or all of them. */
function RunVsRecorded(p: { rows: CompareRow[] }) {
  const [all, setAll] = createSignal(false);
  const n = () => p.rows.filter((x) => x.differs).length;
  return (
    <Show when={p.rows.length}>
      <details class="run-compare" open={n() > 0} data-run-compare={n()}>
        <summary class={{ ng: n() > 0 }}>{`${t('run.compare')} (${t('run.differ')} ${n()})`}</summary>
        <label><input type="checkbox" checked={!all()} onChange={(e) => setAll(!e.currentTarget.checked)} /> {t('run.differ_only')}</label>
        <table class="grid">
          <thead>
            <tr><th>{t('ui.section')}</th><th>{t('ui.check')}</th><th>{t('run.in_run')}</th><th>{t('run.in_recording')}</th></tr>
          </thead>
          <tbody>
            <For each={p.rows.filter((x) => all() || x.differs)}>
              {(x) => (
                <tr class={{ diff: x.differs, link: true }} title={t('run.compare_show')} onClick={() => cmd({ ShowCompared: { path: x.path } })}>
                  <td>{x.path}</td><td>{x.check}</td>
                  <td class={{ ng: x.run_ng }} title={x.run_reason}>{x.run ?? '–'}</td>
                  <td class={{ ng: x.recorded_ng }} title={x.recorded_reason}>{x.recorded ?? '–'}</td>
                </tr>
              )}
            </For>
          </tbody>
        </table>
      </details>
    </Show>
  );
}

/** A second recording beside the one open, aligned in time: open it, see how it is aligned, align it another way. */
export function ComparePanel() {
  const r = () => st()?.reference;
  const [mainM, setMainM] = createSignal<number | null>(null);
  const [refM, setRefM] = createSignal<number | null>(null);
  const nudge = (k: number) => {
    if (r()) cmd({ ShiftReference: { seconds: k * 1e-6 } });
  };
  return (
    <Show when={st()?.doc} fallback={<None />}>
      <Dim>{t('ref.hint')}</Dim>
      <div class="row">
        <button onClick={() => pickReference()}>{t('web.ref_open')}</button>
        <Show when={r()}>
          <button onClick={() => cmd('CloseReference')}>{t('ref.close')}</button>
        </Show>
      </div>
      <Show when={r()} fallback={<p class="dim">{t('ref.none')}</p>}>
        {(x) => (
          <>
            <p>
              <b>{x().title}</b> · {x().by_text} · {x().offset} · ×{Number(x().scale).toPrecision(7)}
            </p>
            <label class="row">
              <input
                type="checkbox"
                data-ref-math-own
                checked={x().math_own}
                onChange={(e) => cmd({ SetReferenceMath: { own: e.currentTarget.checked } })}
              />
              {t('ref.math_own')} ({x().own_math})
            </label>
            <label class="row">
              <input
                type="checkbox"
                data-ref-derived-own
                checked={x().derived_own}
                onChange={(e) => cmd({ SetReferenceDerived: { own: e.currentTarget.checked } })}
              />
              {t('ref.derived_own')} ({x().own_derived})
            </label>
            <h4>{t('ref.align')}</h4>
            <div class="row">
              <For each={[['Auto', 'ref.auto'], ['File', 'ref.by_file'], ['Clock', 'ref.by_clock'], ['Wall', 'ref.by_wall']]}>
                {([by, key]) => (
                  <button class={{ on: x().by === by.toLowerCase() }} onClick={() => cmd({ AlignReference: by })}>
                    {t(key)}
                  </button>
                )}
              </For>
            </div>
            <div class="row">
              {t('ref.offset')}{' '}
              <input
                type="number"
                step="0.000001"
                value={x().offset_s}
                onChange={(e) => cmd({ AlignReference: { Offset: { seconds: Number(e.currentTarget.value) } } })}
              />
            </div>
            <div class="row">
              {t('ref.nudge')}{' '}
              <For each={[-1000, -1, 1, 1000]}>{(k) => <button onClick={() => nudge(k)}>{k > 0 ? '+' : ''}{k} µs</button>}</For>{' '}
              <button data-ref-save disabled={x().by === 'file'} title={t('ref.save_hint')} onClick={() => cmd('SaveReferenceAlignment')}>
                {t('ref.save')}
              </button>
            </div>
            <div class="row">
              {t('ref.main_marker')}{' '}
              <select onChange={(e) => setMainM(Number(e.currentTarget.value))}>
                <option value="">–</option>
                <For each={x().main_markers}>{(m: { id: number; name: string }) => <option value={m.id}>{m.name}</option>}</For>
              </select>{' '}
              {t('ref.ref_marker')}{' '}
              <select onChange={(e) => setRefM(Number(e.currentTarget.value))}>
                <option value="">–</option>
                <For each={x().markers}>{(m: { id: number; name: string }) => <option value={m.id}>{m.name}</option>}</For>
              </select>{' '}
              <button
                disabled={mainM() === null || refM() === null}
                onClick={() => cmd({ AlignReference: { Markers: { main: mainM(), reference: refM() } } })}
              >
                {t('ref.align')}
              </button>
            </div>
            <Differences d={x().differences} r={x()} />
          </>
        )}
      </Show>
    </Show>
  );
}

/** A difference of the two recordings as the core's state lists it. */
interface DiffRow {
  i: number;
  name: string;
  ref_name: string;
  /** the line as it is shown, or both where they have other names */
  shown: string;
  at: string;
  len: string;
}

/** A line of the main recording and the reference's it is compared with (null: not compared). */
interface DiffPair {
  main: string;
  /** the main one's line as it is shown */
  name: string;
  reference: string | null;
  by_name: boolean;
}

/** The lines compared: each of the main one's with a line of the reference (by default the one of its name). */
function Pairs(p: { r: any }) {
  return (
    <details class="ref-pairs">
      <summary>{t('ref.pairs')}</summary>
      <Dim>{t('ref.pairs_hint')}</Dim>
      <table class="grid">
        <tbody>
          <For each={p.r.pairs}>
            {(x: DiffPair) => (
              <tr>
                <td>{x.name}</td>
                <td>
                  <select
                    data-pair={x.main}
                    onChange={(e) => {
                      const v = e.currentTarget.value;
                      cmd({ SetDiffPair: { main: x.main, reference: v === '' ? null : v } });
                    }}
                  >
                    <option value="" selected={x.reference === null}>{t('ref.pair_none')}</option>
                    <For each={p.r.lines}>
                      {(l: { key: string; name: string }) => (
                        <option value={l.key} selected={x.reference === l.key}>
                          {l.name}{x.by_name && x.reference === l.key ? ` (${t('ref.pair_by_name')})` : ''}
                        </option>
                      )}
                    </For>
                  </select>
                </td>
              </tr>
            )}
          </For>
        </tbody>
      </table>
      <Show when={p.r.pairs.some((x: DiffPair) => !x.by_name)}>
        <button onClick={() => cmd('ResetDiffPairs')}>{t('ref.pairs_reset')}</button>
      </Show>
    </details>
  );
}

/** The differences of the two recordings: the tolerance, how many, the next / previous, the list (a click shows one). */
function Differences(p: { d: any; r: any }) {
  const d = () => p.d;
  return (
    <Show when={d()}>
      <h4>{t('ref.diffs')}</h4>
      <Dim>{t('ref.diff_hint')}</Dim>
      <Pairs r={p.r} />
      <div class="row">
        {t('ref.diff_tol')}{' '}
        <input
          class="diff-tol"
          type="number"
          min="0"
          step="0.000001"
          value={d().tolerance_s}
          onChange={(e) => {
            const v = Number(e.currentTarget.value);
            if (Number.isFinite(v) && v >= 0) cmd({ SetDiffTolerance: { seconds: v } });
          }}
        />{' '}
        <Show when={!d().default}>
          <button onClick={() => cmd({ SetDiffTolerance: { seconds: null } })}>{t('ref.diff_default')}</button>
        </Show>
      </div>
      <Show when={!d().finding} fallback={
        <p class="dim">{t('ref.diff_finding')}{d().progress != null ? ` ${Math.round(d().progress * 100)} %` : ''}</p>
      }>
        <Show when={!d().why} fallback={<p class="dim">{d().why}</p>}>
          <div class="row diffs-head">
            <b class="warn">{d().shown != null ? `${d().shown + 1} / ` : ''}{d().count}</b>{' '}
            <Show when={d().truncated}><span class="dim small">{t('ref.diffs_more')}</span>{' '}</Show>
            <button onClick={() => cmd('PrevDifference')}>{t('ref.prev_diff')}</button>
            <button class="next-diff" onClick={() => cmd('NextDifference')}>{t('ref.next_diff')}</button>
          </div>
          <table class="grid diffs">
            <tbody>
              <For each={d().items}>
                {(x: DiffRow) => (
                  <tr class={['link', { on: d().shown === x.i }]} onClick={() => cmd({ ShowDifference: x.i })}>
                    <td>{x.shown}</td><td>{x.at}</td><td>{x.len}</td>
                  </tr>
                )}
              </For>
            </tbody>
          </table>
        </Show>
      </Show>
    </Show>
  );
}

export function PerfPanel() {
  const [tick, setTick] = createSignal(0);
  setInterval(() => setTick((n) => n + 1), 500);
  return (
    <div>
      {(tick(), '')}
      <table class="kv">
        <tbody>
          <tr><td>GPU</td><td>{gpuInfo || '–'}</td></tr>
          <tr><td>frame (worker / wasm)</td><td>{perf.last.worker.toFixed(2)} / {perf.last.wasm.toFixed(2)} ms</td></tr>
          <tr><td>round trip</td><td>{perf.last.roundTrip.toFixed(2)} ms</td></tr>
          <tr><td>draw (GPU + texts)</td><td>{perf.last.draw.toFixed(2)} ms, {perf.last.shapes} shapes</td></tr>
          <tr><td>memory</td><td>core wasm {(perf.mem.wasm / 1e6).toFixed(0)} MB, summaries {(perf.mem.summaries / 1e6).toFixed(0)} MB</td></tr>
          <tr><td>first paint</td><td>{perf.firstPaint?.toFixed(0) ?? '–'} ms</td></tr>
        </tbody>
      </table>
      <Show when={benchText()}><pre class="small">{benchText()}</pre></Show>
    </div>
  );
}
