// The ribbon above the waveform (docs/design.md §6), drawn from what the core says is in it (`state.ribbon`: the tabs,
// each band's groups, each group's items; `state.fields`: what each field of the band shown offers and sends), as the
// desktop app draws it (crates/wireskein-gui ribbon.rs): the row of tabs, the band of the tab shown, a group that does not fit folded to a button of its caption and
// its value (it opens below when pressed), "More ▾" at the band's end (the rest of the tab, `band.more`, in groups with
// captions; and the groups that find no room even folded), and the panels that drop below the band from a group. Every
// control says what a press does (`item.tip`) or why it cannot be used now (`item.why`) as its title. Folded, a tab
// pressed unfolds the band. On a phone's screen every group is such a button and opens a sheet from below.
//
// No width is fixed to a text: every group is measured as it would be drawn (a copy not seen), and which fold is the
// core's to say from those widths (`fitBand`: `ribbon::folds`, the same as the desktop app's).

import { For, Show, createEffect, createMemo, createSignal, onSettled } from 'solid-js';
import { cmd, fitBand, runId, st, t, typed, type Fit } from './core';
import { arrange, deleteSaved, keepArrangement, layoutNames } from './dock';
import { PANELS, type Single } from './kinds';
import { LaneHeight } from './laneheight';
import { Hint, Item as Row, levelDot, type Level } from './look';
import { paletteOpen } from './menu';
import { binding } from './panels';
import { ResultLine } from './resultline';
import { Pop, closePop, popIsOpen, popOpen, setPopOpen, togglePop } from './pop';
import { AddProbe, ChannelGrid, ChoiceGrid, blocked } from './start';
import { sideScroll } from './touch';
import { KINDS, TITLE, bandCmd, change, coreScreen, fixed, keyNames, lineBeside, setLineBeside, openTools, panelShown, phone, place, resetScreen, screenCmd, setFixed, setUnfoldOptional, shell, showPanel, type Kind, type RTab } from './screen';

type Act = { cmds: unknown[] } | { id: string } | { panel: string } | { ui: string };
interface Choice {
  label: string;
  detail: string;
  tip: string;
  on: boolean;
  enabled: boolean;
  act: Act;
}
interface Check {
  label: string;
  on: boolean | null;
  enabled: boolean;
  set: unknown;
  unset: unknown;
}
interface Typed {
  edit: string;
  label: string;
  value: string | null;
  hint: string;
  enabled: boolean;
  number: [number, number] | null;
  suffix: string;
}
/** A field as the core has it (`fields::FieldModel`). */
export interface Model {
  field: string;
  enabled: boolean;
  /** why it is not enabled, where the field itself knows (no device is open); empty: nothing to say */
  why: string;
  shape: 'plain' | 'list' | 'radio' | 'menu' | 'swatches';
  value: string | null;
  level: Level | null;
  names: { name: string; color: string }[];
  alert: string | null;
  notes: string[];
  choices: Choice[];
  /** the choices of each thing of many, a row each (the trigger's: a line and the conditions it can be given) */
  rows: { name: string; choices: Choice[] }[];
  actions: Choice[];
  checks: Check[];
  typed: Typed[];
}
interface Item {
  kind: { command: string } | { panel: { name: string; place: string } } | { field: string };
  label: string;
  /** what a press does, in one sentence (the core's `Item::tip`), the command's key after it */
  tip: string;
  enabled: boolean;
  /** why it is not enabled, in words (the core's `Item::why`); empty while it is enabled */
  why: string;
}
export interface Group {
  id: string;
  caption: string;
  value: string;
  /** how long it stays as it is when the band has no room (the core's `ribbon::keep_of`) */
  keep: number;
  items: Item[];
}
interface Band {
  tab: RTab;
  name: string;
  groups: Group[];
  /** what is under "More" at the band's end: the rest of the tab, in groups with captions */
  more: Group[];
  more_label: string;
  more_tip: string;
}

const bands = (): Band[] => st()?.ribbon ?? [];
const model = (f: string): Model | undefined => ((st()?.fields ?? []) as Model[]).find((m) => m.field === f);
/** Attributes a driver finds a part by: not on the copy that is only measured. */
const d = (ghost: boolean | undefined, a: Record<string, string>) => (ghost ? {} : a);

/** "Capture" pressed: started with what is set. It never shows a panel instead: with nothing to capture from yet or
 * something wrong its buttons are greyed with why (`blocked`), and one asked for anyway (F5) is refused in the same
 * words by the core, which has the screen show the setting to put right (`capture_nudge`). */
export function captureNow() {
  if (st()?.setup?.capturing) return void runId('capture.stop');
  void cmd({ Capture: 'Start' });
}

/** What a press of a field's choice does (`fields::Act`). `el`: what was pressed (a panel it opens drops from there). */
async function runAct(act: Act, el?: HTMLElement) {
  const x = el?.getBoundingClientRect().left;
  if ('cmds' in act) {
    for (const c of act.cmds) await cmd(c as never);
  } else if ('id' in act) await runId(act.id);
  else if ('panel' in act) {
    change((s) => (s.drop = null));
    showPanel(act.panel, x);
  } else if (act.ui === 'capture') captureNow();
  else if (act.ui === 'optional') {
    setUnfoldOptional(true);
    change((s) => (s.drop = null));
    showPanel('capture', x);
  } else if (act.ui === 'keep_layout') keepArrangement();
  else if (act.ui === 'reset_layout') void resetScreen();
  else if (act.ui === 'fixed') setFixed(!fixed());
  else if (act.ui.startsWith('arrange:')) void arrange(act.ui.slice(8));
}

// ------------------------------------------------------------------------------------------------ the ribbon

/** The ribbon: the tabs, the band of the one shown, what drops from it. `free`: over the dock of the user's own
 * arrangement (a panel a group asks for is the dock's then). */
export function Ribbon() {
  const sc = coreScreen;
  const band = () => bands().find((b) => b.tab === sc().tab);
  const open = () => !sc().folded;
  // a tab's name pressed (the core's `ScreenCmd::Press`): folded, the band unfolds at it (what is under it moves
  // down: never laid over the waveform); the one shown pressed again folds it; another is switched to
  const press = (tab: RTab) => {
    if (tab !== sc().tab) change((s) => (s.drop = null));
    void bandCmd({ Press: tab });
    setPopOpen(null);
  };
  let root!: HTMLDivElement;
  // the line of results at the right of the tabs where it has the room (a phone's width: in a row of its own)
  let row!: HTMLDivElement;
  let names!: HTMLDivElement;
  let fold!: HTMLButtonElement;
  const LINE_BESIDE_TABS = 640;
  const place = () => {
    const last = names?.lastElementChild as HTMLElement | null;
    const first = names?.firstElementChild as HTMLElement | null;
    const wide = last && first ? last.offsetLeft + last.offsetWidth - first.offsetLeft : 0;
    setLineBeside(fixed() && !phone() && row.clientWidth - wide - fold.offsetWidth - 24 >= LINE_BESIDE_TABS);
  };
  onSettled(() => {
    const ro = new ResizeObserver(place);
    for (const e of [row, names, fold]) ro.observe(e);
    return () => ro.disconnect();
  });
  createEffect(
    () => [fixed(), phone(), bands().map((b) => b.name).join()].join('|'),
    () => queueMicrotask(place),
  );
  // a capture asked for that could not start (F5) while a recording is open: the Capture tab's band shown, the
  // setting to put right focused (with nothing open the start screen does the same with its steps)
  createEffect(
    () => st()?.capture_nudge as number | undefined,
    (n, was) => {
      if (was === undefined || n === was || document.querySelector('[data-start]')) return;
      void screenCmd({ Tab: 'capture' });
      void screenCmd({ Fold: false });
      const field = { device: 'device', channels: 'lines', how: 'how', trigger: 'trigger' }[blocked()?.step ?? 'device'];
      setTimeout(() => root?.querySelector<HTMLElement>(`[data-field-open="${field}"]`)?.focus(), 80);
    },
  );
  onSettled(() => {
    // a panel dropped goes at Escape (heard before the waveform's keys, which take Escape for their own; what is open
    // over it goes first)
    const esc = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || e.defaultPrevented || e.isComposing || popOpen() || shell().settings) return;
      if (st()?.confirm || st()?.chan_card || binding() || paletteOpen()) return;
      const s = shell();
      if (s.sheet) change((x) => (x.sheet = null));
      else if (s.drop && fixed()) change((x) => (x.drop = null));
      else return;
      e.preventDefault();
      e.stopImmediatePropagation();
    };
    window.addEventListener('keydown', esc, true);
    return () => {
      window.removeEventListener('keydown', esc, true);
    };
  });
  return (
    <div class={['ribbon', { folded: sc().folded, narrow: phone() }]} ref={root} data-ribbon={sc().tab}>
      <div class={['rtabs', { 'with-line': lineBeside() }]} ref={row}>
        <div class="rtabs-in" role="tablist" ref={(e: HTMLDivElement) => { names = e; return sideScroll(e); }}>
          <For each={bands()} keyed={(b) => b.tab}>
            {(b) => {
              const on = () => b().tab === sc().tab && open();
              return (
                <button
                  type="button"
                  role="tab"
                  class={['rtab', { on: on(), now: b().tab === sc().tab }]}
                  data-rtab={b().tab}
                  aria-selected={on() ? 'true' : 'false'}
                  onClick={() => press(b().tab)}
                >
                  {b().name}
                </button>
              );
            }}
          </For>
        </div>
        <Show when={lineBeside()}>
          <ResultLine />
        </Show>
        <button
          type="button"
          ref={fold}
          class="quiet rfoldall"
          data-ribbon-fold
          aria-label={t(sc().folded ? 'rb.unfold' : 'rb.fold')}
          aria-expanded={sc().folded ? 'false' : 'true'}
          onClick={() => void bandCmd({ Fold: !sc().folded })}
        >
          <span class="word">{t(sc().folded ? 'rb.unfold' : 'rb.fold')}</span> {sc().folded ? '▼' : '▲'}
        </button>
      </div>
      <Show when={open() && band()}>
        <div class="band-wrap">
          <div class="band" data-band={sc().tab} role="tabpanel" aria-label={band()!.name}>
            <BandBody band={band()!} />
          </div>
          <Show when={fixed() && !phone()}>
            <Dropped />
          </Show>
        </div>
      </Show>
      <Show when={phone()}>
        <Sheets band={band()} />
      </Show>
    </div>
  );
}

/** Between two groups: the room on both sides of the line between them (style.css `.rgroup`). */
const GAP = 17;

/** A tab's groups as a phone's buttons: the band's, then those under "More"; two of one caption ("Zoom" on the band
 * and under "More") are one button. */
function buttonsOf(b: Band): Group[] {
  const out: Group[] = [];
  for (const g of [...b.groups, ...b.more]) {
    const at = out.findIndex((o) => o.caption === g.caption);
    if (at < 0) out.push(g);
    else out[at] = { ...out[at], value: out[at].value || g.value, items: [...out[at].items, ...g.items] };
  }
  return out;
}

/** The band of the tab shown: its groups left to right, those that do not fit folded. */
function BandBody(p: { band: Band }) {
  const [fits, setFits] = createSignal<Fit[]>([]);
  const fit = (i: number): Fit => fits()[i] ?? (phone() ? 'folded' : 'open');
  let row!: HTMLDivElement;
  let meas!: HTMLDivElement;
  let last = '';
  const refit = () => {
    if (!row?.isConnected || !meas) return;
    const g = p.band.groups;
    const opens = [...meas.querySelectorAll<HTMLElement>(':scope > .rgroup')];
    const folds = [...meas.querySelectorAll<HTMLElement>(':scope > .has-pop')];
    if (opens.length !== g.length || folds.length !== g.length) return;
    // ("More" is always at the band's end: the groups have what is left of it)
    const more = (meas.querySelector<HTMLElement>(':scope > .rmore')?.offsetWidth ?? 60) + GAP;
    const asked = {
      groups: g.map((x, i) => ({ open: opens[i].offsetWidth, folded: folds[i].offsetWidth, keep: x.keep })),
      room: row.clientWidth - (phone() ? 0 : more),
      gap: GAP,
      more: 0,
      narrow: phone(),
    };
    const key = `${p.band.tab}${JSON.stringify(asked)}`;
    if (key === last) return;
    last = key;
    void fitBand(asked).then((f) => key === last && setFits(f));
  };
  onSettled(() => {
    const ro = new ResizeObserver(refit);
    ro.observe(row);
    ro.observe(meas);
    return () => ro.disconnect();
  });
  // another tab, another language, another value: measured again once drawn
  createEffect(
    () => [JSON.stringify(p.band), phone(), JSON.stringify(st()?.fields ?? null)],
    () => queueMicrotask(refit),
  );
  const over = () => p.band.groups.filter((_, i) => fit(i) === 'over');
  const folded = () => p.band.groups.filter((_, i) => fit(i) !== 'open').length;
  return (
    <>
      <div class="band-row" ref={row} data-band-row data-band-folded={phone() ? undefined : folded()}>
        <For each={phone() ? [] : p.band.groups} keyed={(g) => g.id}>
          {(g, i) => (
            <Show when={fit(i()) !== 'over'}>
              <Show when={fit(i()) === 'open'} fallback={<FoldedGroup g={g()} tab={p.band.tab} />}>
                <GroupView g={g()} tab={p.band.tab} pid="" />
              </Show>
            </Show>
          )}
        </For>
        {/* the rest of the tab, at the band's end: what is used less often in groups with captions, and before
            them the groups that found no room on the band. A phone's screen has each as a button of its own */}
        <Show when={phone()}>
          <For each={buttonsOf(p.band)} keyed={(g) => g.id}>{(g) => <FoldedGroup g={g()} tab={p.band.tab} />}</For>
        </Show>
        <Show when={!phone() && p.band.more.length + over().length}>
          <div class={['has-pop', 'rmore-box', { open: popIsOpen('more') }]} data-pop="more">
            <button type="button" class="rmore" data-band-more title={p.band.more_tip} aria-label={p.band.more_label} aria-haspopup="true" aria-expanded={popIsOpen('more') ? 'true' : 'false'} onClick={() => togglePop('more')}>
              {p.band.more_label} <span class="tri">▾</span>
            </button>
            <Show when={popIsOpen('more')}>
              <Pop cls="group-pop more-pop">
                <For each={over()} keyed={(g) => g.id}>{(g) => <GroupView g={g()} tab={p.band.tab} pid="more" free />}</For>
                <For each={p.band.more} keyed={(g) => g.id}>{(g) => <GroupView g={g()} tab={p.band.tab} pid="more" free more />}</For>
              </Pop>
            </Show>
          </div>
        </Show>
      </div>
      {/* every group as it would be drawn, and as its button: not seen, only measured */}
      <div class="band-measure" ref={meas} inert aria-hidden="true">
        <For each={p.band.groups} keyed={(g) => g.id}>{(g) => <GroupView g={g()} tab={p.band.tab} pid="" ghost />}</For>
        <For each={p.band.groups} keyed={(g) => g.id}>{(g) => <FoldedGroup g={g()} tab={p.band.tab} ghost />}</For>
        <button type="button" class="rmore">
          {p.band.more_label} <span class="tri">▾</span>
        </button>
      </div>
    </>
  );
}

/** A group folded: a button of its caption and its value now (of its caption alone: nothing in it has
 * one); pressed, the group opens below it (on a phone's screen: as a sheet from below). */
function FoldedGroup(p: { g: Group; tab: RTab; ghost?: boolean }) {
  const id = () => `g:${p.g.id}`;
  const on = () => !p.ghost && (phone() ? shell().sheet === p.g.id : popIsOpen(id()));
  const said = () => `${p.g.caption} ${p.g.value}`.trim();
  return (
    <div class={['has-pop', 'rfold-box', { open: on() }]} data-pop={id()}>
      <button
        type="button"
        class="rfold"
        {...d(p.ghost, { 'data-group-fold': p.g.id })}
        aria-label={said()}
        aria-haspopup="true"
        aria-expanded={on() ? 'true' : 'false'}
        onClick={() => (phone() ? change((s) => (s.sheet = s.sheet === p.g.id ? null : p.g.id)) : togglePop(id()))}
      >
        <Show when={p.g.value}>
          <span class="rfold-cap">{p.g.caption}</span>
        </Show>
        <span class={['rfold-val', { alone: !p.g.value }]}>
          {p.g.value || p.g.caption} <span class="tri">▼</span>
        </span>
      </button>
      <Show when={on() && !phone()}>
        <Pop cls="group-pop">
          <GroupView g={p.g} tab={p.tab} pid={id()} free />
        </Pop>
      </Show>
    </div>
  );
}

/** A group: what is in it, three rows high, and its caption under it; never narrower than its caption. `pid`: the id
 * of what it is opened in ('': the band); `free`: opened from its button, its items as they come; `ghost`: the copy
 * that is only measured. */
function GroupView(p: { g: Group; tab: RTab; pid: string; ghost?: boolean; free?: boolean; more?: boolean }) {
  return (
    <div class={['rgroup', `g-${p.g.id}`, { free: !!p.free }]} {...d(p.ghost, p.more ? { 'data-more-group': p.g.id } : { 'data-group': p.g.id })}>
      <div class="rbody">
        <For each={p.g.items} keyed={false}>{(it) => <ItemView it={it()} pid={p.pid} ghost={p.ghost} />}</For>
      </div>
      <div class="rcap">{p.g.caption}</div>
    </div>
  );
}

/** An item: a command's button, a panel's, or a field by what it is. `models`: the fields' models where they are
 * not the band's (the card of the channels chosen: chancard.tsx); `onPanel`: a panel was opened from it. */
export function ItemView(p: { it: Item; pid: string; ghost?: boolean; models?: Model[]; onPanel?: () => void }) {
  const k = () => p.it.kind as { command?: string; panel?: { name: string; place: string }; field?: string };
  const panelOn = () => {
    const name = k().panel!.name as Kind;
    return !p.ghost && KINDS.includes(name) && (place(name).at === 'under' ? openTools().includes(name) && fixed() : panelShown(name));
  };
  // what a press does, in a sentence; where it cannot be pressed, why (said in its place, not after a press)
  const said = () => (p.it.enabled ? p.it.tip : p.it.why) || undefined;
  const hooks = () => d(p.ghost, p.it.enabled ? {} : { 'data-why': p.it.why });
  const openPanel = (e: MouseEvent) => {
    const name = k().panel!.name as Kind;
    // one that drops, dropped already: closed
    if (fixed() && place(name).at === 'drop' && shell().drop === name) return change((s) => (s.drop = null));
    setPopOpen(null);
    change((s) => (s.sheet = null));
    showPanel(name, (e.currentTarget as HTMLElement).getBoundingClientRect().left);
    p.onPanel?.();
  };
  return (
    <Show
      when={k().field}
      fallback={
        <Show
          when={k().command}
          fallback={
            <button type="button" class={['ritem', { on: panelOn() }]} disabled={!p.it.enabled} title={said()} aria-pressed={panelOn() ? 'true' : 'false'} {...d(p.ghost, { 'data-open': k().panel?.name ?? '' })} {...hooks()} onClick={openPanel}>
              {p.it.label}
            </button>
          }
        >
          <button
            type="button"
            class="ritem"
            disabled={!p.it.enabled}
            title={said() ?? keyNames()[k().command!]}
            {...d(p.ghost, { 'data-cmd': k().command! })}
            {...hooks()}
            onClick={() => {
              // (one under "More": the menu goes once it is pressed)
              if (p.pid === 'more') setPopOpen(null);
              void runId(k().command!);
            }}
          >
            {p.it.label}
          </button>
        </Show>
      }
    >
      <Show when={p.models ? p.models.find((m) => m.field === k().field) : model(k().field!)}>{(m) => <FieldView m={m()} label={p.it.label} enabled={p.it.enabled} said={(p.it.enabled && m().enabled ? p.it.tip : p.it.why || m().why || p.it.tip) || undefined} pid={p.pid} ghost={p.ghost} />}</Show>
    </Show>
  );
}

/** The fields that take the three rows of their group by themselves. */
const TALL = new Set(['device', 'lines', 'how', 'trigger', 'optional', 'go', 'target', 'role', 'analog', 'headline', 'lane_scale', 'arrangement']);
/** The fields whose name is said by their own box. */
const NO_LABEL = new Set(['shown', 'use', 'glitch']);

/** A field, drawn by what the core says it is: its name, its value, the alternatives (a list that opens, a few side
 * by side, colours), the boxes, the texts typed, the buttons, what is said under it. */
function FieldView(p: { m: Model; label: string; enabled: boolean; said?: string; pid: string; ghost?: boolean }) {
  const m = () => p.m;
  // (what it is does not change while it is there: its parts are made once and follow the state, so what is typed in
  // one or pressed stays while the state comes again)
  const f = createMemo(() => p.m.field);
  const id = () => `${p.pid}/f:${f()}`;
  const can = () => p.enabled && m().enabled;
  const press = (c: Choice, e: MouseEvent, keep = false) => {
    if (!keep) closePop();
    void runAct(c.act, e.currentTarget as HTMLElement);
  };
  const ChoiceButton = (q: { c: Choice; cls?: string }) => (
    <button
      type="button"
      class={[q.cls ?? 'ritem', { on: q.c.on }]}
      disabled={!q.c.enabled || (!can() && f() !== 'target')}
      title={q.c.tip || undefined}
      aria-label={q.c.tip && q.c.label.length <= 2 ? q.c.tip : undefined}
      aria-pressed={m().shape === 'radio' ? (q.c.on ? 'true' : 'false') : undefined}
      {...d(p.ghost, { 'data-choice': q.c.label })}
      onClick={(e) => press(q.c, e, true)}
    >
      {q.c.label}
    </button>
  );
  // a list or a menu that opens under the field's button
  const Opens = (q: { text: string; children: unknown; width?: number; onOpen?: () => void }) => (
    <div class={['has-pop', 'rlist', { open: !p.ghost && popIsOpen(id()) }]} data-pop={id()}>
      <button
        type="button"
        class="rvalue"
        disabled={!can()}
        aria-haspopup="true"
        aria-expanded={popIsOpen(id()) ? 'true' : 'false'}
        aria-label={p.label ? `${p.label} ${q.text}` : q.text}
        {...d(p.ghost, { 'data-field-open': f() })}
        onClick={() => {
          if (!popIsOpen(id())) q.onOpen?.();
          togglePop(id());
        }}
      >
        <span class="rvalue-text">{q.text}</span> <span class="tri">▼</span>
      </button>
      <Show when={!p.ghost && popIsOpen(id())}>
        <Pop cls="field-pop" width={q.width}>
          {q.children as never}
        </Pop>
      </Show>
    </div>
  );
  const Checks = () => (
    <For each={m().checks} keyed={false}>
      {(c) => (
        // (the rows differ: neither ticked nor not, said so)
        <label class={['rcheck', { off: !c().enabled, mixed: c().on === null }]} title={c().on === null ? t('rb.mixed') : undefined}>
          <input
            type="checkbox"
            checked={c().on === true}
            disabled={!c().enabled}
            aria-checked={c().on === null ? 'mixed' : undefined}
            {...d(p.ghost, { 'data-check': f() })}
            onChange={(e) => void cmd((e.currentTarget.checked ? c().set : c().unset) as never)}
          />
          {c().label}
        </label>
      )}
    </For>
  );
  const TypedOnes = () => (
    <For each={m().typed.filter((x) => x.edit !== 'Color')} keyed={false}>
      {(x) => (
        <span class="rtyped">
          <Show when={m().typed.length > 1 || f() === 'analog'}>
            <span class="dim rlabel">{x().label}</span>
          </Show>
          <input
            class={x().number ? 'num' : 'txt'}
            type={x().number ? 'number' : 'text'}
            min={x().number?.[0]}
            max={x().number?.[1]}
            value={x().value ?? ''}
            placeholder={x().value === null ? t('rb.mixed') : x().hint}
            // (as wide as what is in it, within reason: no width is the text's)
            size={Math.max(4, Math.min(18, (x().value ?? x().hint).length + 1))}
            disabled={!x().enabled || !can()}
            aria-label={x().label}
            {...d(p.ghost, { 'data-typed': x().edit })}
            onKeyDown={(e) => e.key === 'Enter' && !e.isComposing && e.currentTarget.blur()}
            onChange={(e) => e.currentTarget.value.trim() !== (x().value ?? '') && void typed(x().edit, e.currentTarget.value)}
          />
          <Show when={x().suffix}>
            <span class="dim">{x().suffix}</span>
          </Show>
        </span>
      )}
    </For>
  );
  const Notes = () => (
    <>
      <Show when={m().alert}>
        <div class="warn rnote" data-field-alert={p.ghost ? undefined : f()}>{m().alert}</div>
      </Show>
      <For each={m().notes.filter(Boolean)}>{(n) => <div class="dim small rnote">{n}</div>}</For>
    </>
  );
  const Actions = () => <For each={m().actions} keyed={false}>{(c) => <ChoiceButton c={c()} />}</For>;
  const custom = () => m().typed.find((x) => x.edit === 'Color');
  const body = () => {
    switch (f()) {
      case 'device':
        return (
          <>
            <Opens text={m().value ?? ''} width={330} onOpen={() => !st()?.setup?.capturing && void cmd({ Capture: 'Refresh' })}>
              <ChoiceRows />
              <AddProbe where="band" />
            </Opens>
            <div class="rline">
              <i class={`dot ${levelDot(m().level ?? 'dim')}`} />
              <span class="dim small">{m().notes[0] ?? ''}</span>
            </div>
            <div class="rline">
              <Actions />
            </div>
          </>
        );
      case 'lines':
        return (
          <>
            <Opens text={m().actions[0]?.label ?? ''} width={340}>
              <b>{t('rb.lines_title')}</b>
              <ChannelGrid />
              <Hint>{t('rb.lines_hint')}</Hint>
            </Opens>
            <div class="rline">
              <For each={m().choices} keyed={false}>{(c) => <ChoiceButton c={c()} />}</For>
            </div>
            <Notes />
          </>
        );
      case 'trigger':
        // at once, or every line taken with the conditions the device can wait for (the list stays open while they
        // are tried)
        return (
          <>
            <Opens text={m().value ?? ''} width={300}>
              <ChoiceRows />
              <Show when={m().rows.length}>
                <b>{t('start.trigger_lines')}</b>
                <Hint>{t('start.trigger_tip')}</Hint>
                <ChoiceGrid rows={m().rows.map((r) => ({ name: r.name, choices: r.choices.map((c) => ({ label: c.label, on: c.on, tip: c.tip, run: () => void runAct(c.act) })) }))} />
              </Show>
            </Opens>
            <Notes />
          </>
        );
      case 'how':
        // (a list: the ways side by side, each with what it is for, took the room of two groups)
        return (
          <>
            <Opens text={m().value ?? ''} width={420}>
              <ChoiceRows />
            </Opens>
            <Notes />
          </>
        );
      case 'go':
        return (
          <For each={m().actions} keyed={false}>
            {(c) => (
              // (greyed until a capture can start: why in its second line, in the key's place, and under the pointer)
              <button type="button" class={c().on ? 'stop big' : 'go big'} disabled={!c().enabled} title={c().enabled ? undefined : m().why} {...d(p.ghost, { 'data-band-capture': '' })} {...d(p.ghost, c().enabled ? {} : { 'data-why': m().why })} aria-label={`${m().value ?? ''} ${c().enabled ? c().tip : m().why}`.trim()} onClick={(e) => press(c(), e)}>
                <span>{c().label}</span>
                <span class="small go-why">{c().enabled ? c().tip : m().why}</span>
              </button>
            )}
          </For>
        );
      case 'target':
        return (
          <>
            <div class="rnames" {...d(p.ghost, { 'data-target': m().value ?? '' })}>
              <Show when={m().names.length} fallback={<span class="dim">{t('rb.no_target')}</span>}>
                <For each={m().names} keyed={false}>{(n) => <b style={{ color: n().color || undefined }}>{n().name}</b>}</For>
              </Show>
            </div>
            <Notes />
            <div class="rline">
              <Actions />
            </div>
          </>
        );
      case 'lane_scale':
        return <LaneHeight ghost={p.ghost} />;
      case 'headline':
        return (
          <div class="rheadline" data-level={m().level ?? 'dim'}>
            <i class={`dot ${levelDot(m().level ?? 'dim')}`} />
            <span>{m().value}</span>
          </div>
        );
      case 'arrangement':
        return (
          <>
            <Opens text={m().value ?? ''}>
              <For each={m().choices} keyed={false}>
                {(c) => (
                  <button type="button" class="mitem" {...d(p.ghost, { 'data-choice': c().label })} onClick={(e) => press(c(), e)}>
                    {c().label}
                  </button>
                )}
              </For>
              {/* those kept by a name in this browser: put in place, or let go */}
              <For each={layoutNames()}>
                {(n) => (
                  <div class="row">
                    <button type="button" class="mitem grow" data-arrange={n} onClick={() => (closePop(), void arrange(n))}>
                      ★ {n}
                    </button>
                    <button type="button" class="quiet" title={t('ui.remove')} aria-label={`${t('ui.remove')} ${n}`} onClick={() => deleteSaved(n)}>
                      ×
                    </button>
                  </div>
                )}
              </For>
            </Opens>
            <For each={m().actions} keyed={false}>
              {(c) => (
                <Show when={'ui' in c().act && (c().act as { ui: string }).ui === 'fixed'} fallback={<ChoiceButton c={c()} />}>
                  <label class="rcheck" title={c().tip}>
                    <input type="checkbox" checked={fixed()} {...d(p.ghost, { 'data-fixed': '' })} onChange={() => setFixed(!fixed())} />
                    {c().label}
                  </label>
                </Show>
              )}
            </For>
          </>
        );
      default:
        return (
          <>
            <Show when={m().shape === 'list'}>
              <Opens text={m().value ?? ''} width={m().choices.some((c) => c.detail) ? 280 : undefined}>
                <ChoiceRows />
              </Opens>
            </Show>
            <Show when={m().shape === 'menu'}>
              <Opens text={m().value ?? ''}>
                <For each={m().choices} keyed={false}>
                  {(c) => (
                    // (a key beside the name; a sentence, or why it cannot be pressed, as its title)
                    <button type="button" class="mitem" disabled={!c().enabled} title={c().tip.length > 12 ? c().tip : undefined} {...d(p.ghost, { 'data-choice': c().label })} {...d(p.ghost, 'id' in c().act ? { 'data-cmd': (c().act as { id: string }).id } : {})} onClick={(e) => press(c(), e)}>
                      <span class="grow">{c().label}</span>
                      <Show when={c().tip && c().tip.length <= 12}>
                        <span class="keys">{c().tip}</span>
                      </Show>
                    </button>
                  )}
                </For>
                <Checks />
              </Opens>
            </Show>
            <Show when={m().shape === 'radio'}>
              <span class="rseg" role="group" aria-label={p.label}>
                <For each={m().choices} keyed={false}>{(c) => <ChoiceButton c={c()} cls="rsegb" />}</For>
              </span>
            </Show>
            <Show when={m().shape === 'swatches'}>
              <span class="rswatches">
                <For each={m().choices} keyed={false}>
                  {(c) => (
                    <button
                      type="button"
                      class={['swatch', { on: c().on }]}
                      style={{ background: c().label }}
                      aria-label={`${p.label} ${c().label}`}
                      aria-pressed={c().on ? 'true' : 'false'}
                      {...d(p.ghost, { 'data-swatch': c().label })}
                      onClick={(e) => press(c(), e, true)}
                    />
                  )}
                </For>
                <Show when={custom()}>{(x) => <input type="color" value={(x().value ?? '#888888').slice(0, 7)} aria-label={x().label} onChange={(e) => void typed('Color', e.currentTarget.value)} />}</Show>
              </span>
            </Show>
            <Show when={m().shape === 'plain' && m().value !== null && !m().typed.length}>
              <span class="rtext">{m().value}</span>
            </Show>
            <Show when={m().shape === 'plain'}>
              <For each={m().choices} keyed={false}>{(c) => <ChoiceButton c={c()} />}</For>
            </Show>
            <Show when={m().shape !== 'menu'}>
              <Checks />
            </Show>
            <TypedOnes />
            <Actions />
            <Notes />
          </>
        );
    }
  };
  // the alternatives of a list: a row each, the one set marked, what is said of it under its name
  const ChoiceRows = () => (
    <For each={m().choices} keyed={false}>
      {(c) => <Row radio on={c().on} name={c().label} detail={c().detail} data={d(p.ghost, { 'data-choice': c().label })} onClick={(e) => c().enabled && press(c(), e)} />}
    </For>
  );
  return (
    <div class={['rfield', `f-${f()}`, { tall: TALL.has(f()), off: !can() }]} title={p.said} {...d(p.ghost, { 'data-field': f() })} {...d(p.ghost, can() ? {} : { 'data-why': p.said ?? '' })}>
      <Show when={p.label && !NO_LABEL.has(f())}>
        <span class="dim rlabel">{p.label}</span>
      </Show>
      {body()}
    </div>
  );
}

// ------------------------------------------------------------------------------------------------ what drops

/** A panel's content with its title and its ×. */
function PanelBox(p: { kind: Kind; close: () => void }) {
  return (
    <>
      <div class="row rdrop-head">
        <b class="grow">{t(TITLE[p.kind])}</b>
        <button type="button" class="quiet" data-drop-close title={t('rb.close')} aria-label={t('rb.close')} onClick={() => p.close()}>
          ×
        </button>
      </div>
      <div class="rdrop-body pad" data-panel={p.kind}>
        <Show when={p.kind} keyed>
          {(k: Kind) => {
            const C = PANELS[k as Single];
            return <C />;
          }}
        </Show>
      </div>
    </>
  );
}

/** The panel dropped below the band from a group (`Shell::drop`), over the waveform, until closed. */
function Dropped() {
  const kind = () => {
    const k = shell().drop;
    const p = k ? place(k) : null;
    return k && p?.at === 'drop' && p.of === coreScreen().tab ? k : null;
  };
  const wide = () => ['capture', 'decode', 'compare'].includes(kind() ?? '');
  return (
    <Show when={kind()}>
      <div class={['rdrop', { wide: wide() }]} role="dialog" aria-label={t(TITLE[kind()!])} data-drop={kind()!} style={{ '--x': `${shell().drop_x}px` }}>
        <PanelBox kind={kind()!} close={() => change((s) => (s.drop = null))} />
      </div>
    </Show>
  );
}

/** A phone's sheet from below: a group of the band opened from its button, or the panel a group dropped. */
function Sheets(p: { band: Band | undefined }) {
  const group = () => (p.band ? buttonsOf(p.band).find((g) => g.id === shell().sheet) : undefined);
  const kind = () => {
    const k = shell().drop;
    return k && fixed() && place(k).at === 'drop' ? k : null;
  };
  const close = () => change((s) => ((s.sheet = null), (s.drop = null)));
  return (
    <Show when={group() || kind()}>
      <div class="sheet-back" onClick={close} />
      <div class="sheet" role="dialog" aria-modal="true" aria-label={kind() ? t(TITLE[kind()!]) : group()!.caption} data-sheet={kind() ?? group()!.id}>
        <Show
          when={kind()}
          fallback={
            <>
              <div class="row rdrop-head">
                <b class="grow">{group()!.caption}</b>
                <button type="button" class="quiet" data-sheet-close title={t('rb.close')} aria-label={t('rb.close')} onClick={close}>
                  ×
                </button>
              </div>
              <div class="sheet-body">
                <GroupView g={group()!} tab={p.band!.tab} pid="sheet" free />
              </div>
            </>
          }
        >
          <PanelBox kind={kind()!} close={close} />
        </Show>
      </div>
    </Show>
  );
}

