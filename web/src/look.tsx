// What the sides, the details and the settings are drawn with, so that the same thing looks the same everywhere (the
// desktop app's look.rs): a side's title, a name and its value, a line with a dot, an item of a list, a folded part
// with what is in it said on its head, and the icons of the bar on the left.

import { For, Show, createEffect, createSignal } from 'solid-js';
import type { Side } from './screen';

export type Level = 'ok' | 'note' | 'warn' | 'fail' | 'dim';
const DOT: Record<Level, string> = { ok: 'v-pass', note: 'v-likely', warn: 'v-doubt', fail: 'v-fail', dim: 'v-dim' };
export const levelDot = (l: Level) => DOT[l] ?? 'v-dim';

/** A side's title. */
export const Title = (p: { children: string }) => <h3 class="title">{p.children}</h3>;
/** A line of help: dim, small. */
export const Hint = (p: { children: string | undefined | null }) => <p class="dim small hint">{p.children}</p>;

/** A name and its value, the value at the right. */
export const Pair = (p: { name: string; value: string }) => (
  <div class="pair">
    <span class="dim">{p.name}</span>
    <span class="value">{p.value}</span>
  </div>
);

/** A line with a dot before it; given `onClick`, it goes somewhere. */
export function Said(p: { level: Level; text: string; onClick?: () => void }) {
  return (
    <div class="said" data-level={p.level}>
      <span class={`dot ${levelDot(p.level)}`} />
      <Show when={p.onClick} fallback={<span>{p.text}</span>}>
        <a href="#" onClick={(e) => (e.preventDefault(), p.onClick?.())}>{p.text}</a>
      </Show>
    </div>
  );
}

/** An item of a list: a ring (`radio`), a dot or a strip (`bar`) of a colour before its name, a dimmer line under it,
 * a value at its end, something to look at under it. */
export function Item(p: {
  name: string;
  on?: boolean;
  radio?: boolean;
  /** a dot's class (`v-pass`) or, with `bar`, the strip's colour */
  dot?: string;
  bar?: string;
  detail?: string | null;
  value?: string | null;
  /** the value as text to read, not dimmed */
  plain?: boolean;
  warn?: string | null;
  tip?: string;
  data?: Record<string, string>;
  onClick?: (e: MouseEvent) => void;
  onContextMenu?: (e: MouseEvent) => void;
}) {
  const whole = () => p.tip ?? [p.name, p.detail, p.value, p.warn].filter(Boolean).join(' · ');
  return (
    <button
      type="button"
      class={['item', { on: !!p.on }]}
      aria-pressed={p.on ? 'true' : 'false'}
      title={whole()}
      {...(p.data ?? {})}
      onClick={(e) => p.onClick?.(e)}
      onContextMenu={(e) => p.onContextMenu?.(e)}
    >
      <Show when={p.radio}>
        <i class="ring" />
      </Show>
      <Show when={p.dot}>
        <i class={`dot ${p.dot}`} />
      </Show>
      <Show when={p.bar}>
        <i class="strip" style={{ background: p.bar }} />
      </Show>
      <span class="body">
        <span class="line">
          <span class="name">{p.name}</span>
          <Show when={p.value}>
            <span class={['value', { dim: !p.plain }]}>{p.value}</span>
          </Show>
        </span>
        <Show when={p.detail}>
          <span class="under dim">{p.detail}</span>
        </Show>
        <Show when={p.warn}>
          <span class="under warn">{p.warn}</span>
        </Show>
      </span>
    </button>
  );
}

/** A folded part: its head says what is in it while it is folded (`what`). `open` made true unfolds it. */
export function Folded(p: { name: string; what?: string | null; open?: boolean; id?: string; children: unknown }) {
  const [on, setOn] = createSignal(false);
  createEffect(
    () => !!p.open,
    (o) => void (o && setOn(true)),
  );
  return (
    <details class="folded" open={on()} data-folded={p.id} onToggle={(e) => setOn(e.currentTarget.open)}>
      <summary>
        {p.name}
        <Show when={p.what}>
          <span class="warn small what">{p.what}</span>
        </Show>
      </summary>
      <div class="in">{p.children as never}</div>
    </details>
  );
}

/** An icon of the bar on the left ('settings': its foot's), in a square of 24 units. */
export function Icon(p: { of: Side | 'settings' }) {
  const spokes = Array.from({ length: 8 }, (_, i) => {
    const [c, s] = [Math.cos((Math.PI * i) / 4), Math.sin((Math.PI * i) / 4)];
    return `M${12 + 5.8 * c} ${12 + 5.8 * s}L${12 + 9 * c} ${12 + 9 * s}`;
  }).join('');
  const PATHS: Record<Side | 'settings', { d?: string; ring?: [number, number, number]; dot?: number }> = {
    capture: { ring: [12, 12, 8], dot: 3.6 },
    results: { d: 'M4 12L9 17L20 6' },
    channels: { d: 'M2 16H6V8H11V16H16V8H22' },
    find: { ring: [10.5, 10.5, 6], d: 'M15 15L21 21' },
    measure: { d: 'M3 17L17 3L21 7L7 21ZM8 12L10 14M11 9L13 11M14 6L16 8' },
    settings: { ring: [12, 12, 5.4], dot: 1.8, d: spokes },
  };
  const x = PATHS[p.of];
  return (
    <svg class="icon" viewBox="0 0 24 24" aria-hidden="true">
      {x.ring && <circle cx={x.ring[0]} cy={x.ring[1]} r={x.ring[2]} />}
      {x.dot && <circle class="full" cx={12} cy={12} r={x.dot} />}
      {x.d && <path d={x.d} />}
    </svg>
  );
}

/** Buttons in a row that wraps, each with its tip. */
export function Acts(p: { of: { name: string; tip?: string; can?: boolean; data?: Record<string, string>; run: () => void }[] }) {
  return (
    <div class="row wrap acts">
      <For each={p.of} keyed={false}>
        {(a) => (
          <button type="button" title={a().tip} disabled={a().can === false} {...(a().data ?? {})} onClick={() => a().run()}>
            {a().name}
          </button>
        )}
      </For>
    </div>
  );
}
