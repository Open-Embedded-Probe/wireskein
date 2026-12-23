// The lanes' height (the core's `Session::lane_height`, `state.lane_height`), as the line over a waveform and the
// "View" tab of the ribbon show it: lower, the scale now in a field of a width of its own (typed: set by hand),
// taller, and "Auto" shown pressed while the lanes are fitted to the view's height. The field is there fitted or not
// and says the scale the fitting came to, so nothing beside it moves when "Auto" is chosen (docs/design.md §6).

import { Show } from 'solid-js';
import { cmd, runId, st, typed } from './core';

interface Press {
  label: string;
  tip: string;
  on: boolean;
  act: { cmds?: unknown[]; id?: string };
}
interface Model {
  typed: { edit: string; label: string; value: string | null; suffix: string; number: [number, number] | null }[];
  actions: Press[];
  choices: Press[];
}

const run = async (p: Press) => {
  if (p.act.id) await runId(p.act.id);
  for (const c of p.act.cmds ?? []) await cmd(c as never);
};

/** `ghost`: the copy of a band that is only measured (nothing a driver finds). */
export function LaneHeight(p: { ghost?: boolean }) {
  const m = () => st()?.lane_height as Model | undefined;
  const hook = (a: Record<string, string>) => (p.ghost ? {} : a);
  const Step = (q: { i: number; name: string }) => (
    <Show when={m()?.actions[q.i]}>
      {(a) => (
        <button type="button" class="lh-step" title={a().tip} aria-label={a().tip} {...hook({ 'data-lanes': q.name })} onClick={() => void run(a())}>
          {a().label}
        </button>
      )}
    </Show>
  );
  return (
    <Show when={m()}>
      <span class="lane-height" role="group" aria-label={m()!.typed[0]?.label} {...hook({ 'data-lane-height': m()!.choices[0]?.on ? 'auto' : 'hand' })}>
        <Step i={0} name="shorter" />
        <Show when={m()!.typed[0]}>
          {(x) => (
            <span class="lh-value">
              <span class="dim">{x().suffix}</span>
              <input
                class="num"
                type="text"
                inputmode="decimal"
                value={x().value ?? ''}
                aria-label={x().label}
                {...hook({ 'data-lanes': 'value' })}
                onKeyDown={(e) => e.key === 'Enter' && !e.isComposing && e.currentTarget.blur()}
                onChange={(e) => {
                  // (the field kept: the event's own target is gone once the command has answered)
                  const el = e.currentTarget;
                  if (el.value.trim() !== (x().value ?? '')) void typed(x().edit, el.value).then(() => el.isConnected && (el.value = (st()?.lane_height as Model | undefined)?.typed[0]?.value ?? ''));
                }}
              />
            </span>
          )}
        </Show>
        <Step i={1} name="taller" />
        <Show when={m()!.choices[0]}>
          {(c) => (
            <button type="button" class={['lh-auto', { on: c().on }]} title={c().tip} aria-pressed={c().on ? 'true' : 'false'} {...hook({ 'data-lanes': 'auto' })} onClick={() => void run(c())}>
              {c().label}
            </button>
          )}
        </Show>
      </span>
    </Show>
  );
}
