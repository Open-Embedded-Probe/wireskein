// The card of the channels chosen (docs/design.md §6; the core's `chancard`, `state.chan_card`): a channel's settings
// in rows with a caption each, opened at the channel's lane label by a press on its name, over the waveform at the
// right of the labels' column; on a phone's screen a sheet from below. One channel or several: the same rows, a
// change going to all. It closes at Escape, at its × and at a press outside it, and stays while something is edited
// in it (a list opened from it is part of it).
//
// What a row holds is drawn by what draws the ribbon's bands (ribbon.tsx's `ItemView`): one implementation.

import { For, Show, createSignal, onSettled } from 'solid-js';
import { cmd, st, t } from './core';
import { popOpen, setPopOpen } from './pop';
import { ItemView, type Group, type Model } from './ribbon';
import { phone, screenCmd } from './screen';

interface Press {
  label: string;
  tip: string;
  enabled: boolean;
  act: { cmds?: unknown[] };
}
interface Card {
  keys: string[];
  title: string;
  head: Model & { actions: Press[] };
  rows: Group[];
  fields: Model[];
  table: Press;
  close: string;
}

/** Where the card stands, in the window: the top of the first chosen channel's lane, where the plot begins (said by
 * the waveform that drew it: wave.tsx). */
const [at, setAt] = createSignal<{ x: number; y: number } | null>(null, { equals: (a, b) => a?.x === b?.x && a?.y === b?.y });
export const setCardAt = setAt;

const run = async (p: Press) => {
  for (const c of p.act.cmds ?? []) await cmd(c as never);
};
const close = () => void screenCmd({ Card: false });

export function ChanCard() {
  const card = () => (st()?.chan_card ?? null) as Card | null;
  let el: HTMLDivElement | undefined;
  onSettled(() => {
    // a press outside it closes it (one inside a list opened from it is inside it); Escape too, unless a list is
    // open over it or a text is being typed in it (then the field is left)
    const away = (e: Event) => {
      if (!card() || !el?.isConnected) return;
      const to = e.target as HTMLElement;
      if (el.contains(to) || to.closest?.('.pop, .sheet-back')) return;
      close();
    };
    const esc = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || e.defaultPrevented || e.isComposing || !card() || popOpen()) return;
      const a = document.activeElement as HTMLElement | null;
      if (a && el?.contains(a) && a.matches('input:not([type=checkbox]):not([type=color]), textarea, select')) a.blur();
      else close();
      // (heard before the waveform's keys, which take Escape for their own: with the card open it closes the card)
      e.preventDefault();
      e.stopImmediatePropagation();
    };
    window.addEventListener('pointerdown', away, true);
    window.addEventListener('keydown', esc, true);
    return () => {
      window.removeEventListener('pointerdown', away, true);
      window.removeEventListener('keydown', esc, true);
    };
  });
  const said = (c: Card) => t('card.title').replace('{name}', c.title);
  const Body = (p: { c: Card }) => (
    <>
      <div class="row card-head">
        <span class="card-names grow" data-card-title={p.c.title}>
          <For each={p.c.head.names} keyed={false}>{(n) => <b style={{ color: n().color || undefined }}>{n().name}</b>}</For>
        </span>
        <For each={p.c.head.actions} keyed={false}>
          {(a, i) => (
            <button type="button" class="quiet" disabled={!a().enabled} title={a().tip || undefined} aria-label={a().tip || a().label} data-card-act={['prev', 'next', 'unchoose'][i] ?? String(i)} onClick={() => void run(a())}>
              {a().label}
            </button>
          )}
        </For>
        <button type="button" class="quiet" data-card-close title={p.c.close} aria-label={p.c.close} onClick={close}>
          ×
        </button>
      </div>
      <Show when={p.c.head.notes[0]}>
        <div class="dim small card-note">{p.c.head.notes[0]}</div>
      </Show>
      <div class="card-rows">
        <For each={p.c.rows} keyed={(g) => g.id}>
          {(g) => (
            <div class="card-row" data-card-row={g().id}>
              <div class="dim small card-cap">{g().caption}</div>
              <div class="card-items">
                <For each={g().items} keyed={false}>{(it) => <ItemView it={it()} pid="card" models={p.c.fields} onPanel={close} />}</For>
              </div>
            </div>
          )}
        </For>
      </div>
      <button type="button" class="link card-table" data-card-table title={p.c.table.tip} onClick={() => (setPopOpen(null), void run(p.c.table))}>
        {p.c.table.label}
      </button>
    </>
  );
  return (
    <Show when={card()}>
      {(c) => (
        <Show
          when={!phone()}
          fallback={
            <>
              <div class="sheet-back" onClick={close} />
              <div class="sheet chan-card-sheet" role="dialog" aria-modal="true" aria-label={said(c())} data-chan-card={c().keys.join(' ')} ref={el}>
                <div class="sheet-body">
                  <Body c={c()} />
                </div>
              </div>
            </>
          }
        >
          <div
            class="chan-card"
            role="dialog"
            aria-label={said(c())}
            data-chan-card={c().keys.join(' ')}
            ref={el}
            style={{
              // at the label, kept inside the window: as high as the lane, no lower than leaves it room
              left: `${Math.max(4, Math.min(at()?.x ?? 204, window.innerWidth - 408))}px`,
              top: `${Math.max(44, Math.min(at()?.y ?? 160, window.innerHeight - 330))}px`,
              // (and no further down than the window: what does not fit is scrolled inside it, its foot stays in sight)
              'max-height': `${window.innerHeight - Math.max(44, Math.min(at()?.y ?? 160, window.innerHeight - 330)) - 8}px`,
            }}
          >
            <Body c={c()} />
          </div>
        </Show>
      )}
    </Show>
  );
}
