// The start screen and the capture's settings in four steps (docs/tutorial.md §4.1-4.2), drawn from the core's
// models (state.rs: `start` = start::start_view, `setup` = start::setup_view); every change goes back as the core's
// command (`Capture: ...`). In the browser the demo device stands in for hardware (wireskein_capture::demo_now:
// its samples made at once): the same flow, Try the demo -> the four steps -> Start -> the summary.

import { For, Show, createEffect, createSignal } from 'solid-js';
import { cmd, runId, st, t } from './core';

type Setup = {
  unavailable: string | null;
  devices: { source: string; label: string; detail: string; chosen: boolean }[];
  listing: boolean;
  opening: boolean;
  open_error: string | null;
  source: string;
  device: boolean;
  protocols: { name: string; clocked: boolean }[];
  buses: {
    protocol: string;
    speed: number | null;
    clocked: boolean;
    label: string;
    pins: { role: string; name: string; names: string[]; line: string | null; optional: boolean }[];
    want: string | null;
    short: string | null;
  }[];
  lines: { id: string; name: string; on: boolean; bus: number | null; role: string | null }[];
  rate_hz: number;
  how: string;
  hows: { how: string; text: string; detail: string; on: boolean }[];
  ended: string | null;
  rate_auto: boolean;
  rates: number[];
  rate_free: boolean;
  rate_max: number | null;
  rate_note: { text: string; warn: boolean } | null;
  modes: { mode: string; name: string }[];
  mode: string;
  length: { Samples?: number; Seconds?: number };
  triggers: string[];
  trigger: { line: string; kind: string } | null;
  thresholds: null | { steps: number[] } | { min: number; max: number; step: number };
  threshold_v: number | null;
  conditions: Record<string, boolean>;
  condition_names: { key: string; name: string }[];
  problem: { field: string; text: string } | null;
  can_start: boolean;
  capturing: boolean;
  progress: { state: string; fraction: number | null; failed: boolean } | null;
  presets: string[];
  last: boolean;
};

const C = (c: unknown) => cmd({ Capture: c } as never);
/** A rate as read ("2 MS/s"). */
export const fmtRate = (hz: number) => {
  const [k, u] = hz >= 1e9 ? [1e9, 'GS/s'] : hz >= 1e6 ? [1e6, 'MS/s'] : hz >= 1e3 ? [1e3, 'kS/s'] : [1, 'S/s'];
  return `${Number((hz / k).toPrecision(4))} ${u}`;
};
/** "100k", "1.5M", "9600" -> a number (none: not one). */
const parseSi = (s: string) => {
  const m = s.trim().match(/^([0-9.]+(?:e[-+]?\d+)?)\s*([kKMG]?)/);
  if (!m) return null;
  const v = Number(m[1]) * ({ '': 1, k: 1e3, K: 1e3, M: 1e6, G: 1e9 }[m[2]] ?? 1);
  return Number.isFinite(v) && v > 0 ? v : null;
};

/** Where the waveform goes while no recording is open: New capture, Open a file, Try the demo; the devices, the
 * presets (the web keeps no recent files). */
export function StartScreen() {
  const v = () => st()?.start;
  return (
    <div class="empty start" data-start>
      <h2>{t('start.title')}</h2>
      <div class="start-buttons">
        <button data-start-new onClick={() => cmd({ NewCapture: { source: null, preset: null } })}>
          ● {t('start.new')} (F5)
        </button>
        <button data-start-open onClick={() => runId('app.open')}>{t('start.open')} (Ctrl+O)</button>
        <button data-start-demo onClick={() => C('Demo')} title={t('start.demo_hint')}>{t('start.demo')}</button>
      </div>
      <p class="dim small">{t('start.web')}</p>
      <div class="start-cols">
        <div>
          <h4>{t('start.devices')}</h4>
          <Show when={(v()?.devices ?? []).length} fallback={<p class="dim">{t('start.no_devices')}</p>}>
            <For each={v()?.devices ?? []}>
              {(d: Setup['devices'][number]) => (
                <button class="start-device" title={d.source} onClick={() => cmd({ NewCapture: { source: d.source, preset: null } })}>
                  {d.label}
                  <Show when={d.detail}>
                    <br />
                    <span class="dim small">{d.detail}</span>
                  </Show>
                </button>
              )}
            </For>
          </Show>
        </div>
        <div>
          <h4>{t('start.presets')}</h4>
          <Show when={(v()?.presets ?? []).length} fallback={<p class="dim">{t('start.no_presets')}</p>}>
            <For each={v()?.presets ?? []}>
              {(p: string) => (
                <p>
                  <a href="#" onClick={(e) => { e.preventDefault(); cmd({ NewCapture: { source: null, preset: p } }); }}>{p}</a>
                </p>
              )}
            </For>
          </Show>
        </div>
      </div>
      <p class="dim small">{t('web.open_hint')}</p>
    </div>
  );
}

const Warn = (p: { text: string | null | undefined }) => (
  <Show when={p.text}>
    <p class="warn small">▲ {p.text}</p>
  </Show>
);

/** The capture's settings in four steps, Start and its progress, presets. */
export function SetupPanel() {
  const s = (): Setup | undefined => st()?.setup;
  const [preset, setPreset] = createSignal('');
  const problemOn = (field: string) => (s()?.problem?.field === field ? s()?.problem?.text : null);
  // shown: F5 starts from now on
  createEffect(
    () => st()?.setup?.shown,
    (shown) => {
      if (shown === false) C('Shown');
    },
  );
  return (
    <div class="setup" data-setup>
      <Show when={s()} fallback={<p class="dim">…</p>}>
        <Show when={s()!.unavailable}>
          <p class="dim">{s()!.unavailable}</p>
        </Show>
        <p class="dim small">{t('start.web')}</p>

        <h4>{t('plan.step_device')}</h4>
        <For each={s()!.devices}>
          {(d) => (
            <label class="row">
              <input type="radio" name="setup-device" checked={d.chosen} onChange={() => C({ OpenDevice: d.source })} />
              {d.label} <span class="dim small">{d.detail}</span>
            </label>
          )}
        </For>
        <Show when={s()!.opening}>
          <p class="dim small">{t('cap.opening')}</p>
        </Show>
        <Warn text={s()!.open_error} />
        <Warn text={problemOn('Device')} />

        <Show when={s()!.device}>
          <h4>{t('plan.step_measure')}</h4>
          <div class="row">
            <label>
              <input type="radio" name="setup-auto" checked={!s()!.buses.length} onChange={() => C('ClearBuses')} />
              {t('plan.auto')}
            </label>
            <select
              data-plan-add
              value=""
              onChange={(e) => {
                const p = e.currentTarget.value;
                e.currentTarget.value = '';
                if (p) C({ AddBus: { protocol: p, speed: null } });
              }}
            >
              <option value="">{t('plan.add')}</option>
              <For each={s()!.protocols}>{(p) => <option value={p.name}>{p.name}</option>}</For>
            </select>
          </div>
          <Show when={!s()!.buses.length}>
            <p class="dim small">{t('plan.auto_hint')}</p>
          </Show>
          <For each={s()!.buses}>
            {(b, i) => (
              <div class="plan-bus" data-plan-bus={b.protocol}>
                <b>{b.protocol}</b>{' '}
                <label>
                  {t('plan.speed')}{' '}
                  <input
                    size={10}
                    value={b.speed ?? ''}
                    placeholder={t(b.clocked ? 'plan.speed_clock' : 'plan.speed_bit')}
                    onChange={(e) => C({ SetBusSpeed: { bus: i(), speed: parseSi(e.currentTarget.value) } })}
                  />
                </label>
                <For each={b.pins}>
                  {(p) => (
                    <label>
                      {' '}
                      <Show when={p.names.length} fallback={p.name}>
                        <select
                          data-plan-name={p.role}
                          title={t('plan.name_choice')}
                          value={p.name}
                          onChange={(e) => C({ SetBusName: { bus: i(), role: p.role, name: e.currentTarget.value } })}
                        >
                          <For each={p.names}>{(n) => <option value={n}>{n}</option>}</For>
                        </select>
                      </Show>{' '}
                      <select
                        value={p.line ?? ''}
                        onChange={(e) => C({ SetBusPin: { bus: i(), role: p.role, line: e.currentTarget.value || null } })}
                      >
                        <Show when={p.optional || !p.line}>
                          <option value="">{t('plan.role_none')}</option>
                        </Show>
                        <For each={s()!.lines}>{(l) => <option value={l.id}>{l.name === l.id ? l.id : `${l.id} (${l.name})`}</option>}</For>
                      </select>
                    </label>
                  )}
                </For>{' '}
                <button class="small" onClick={() => C({ RemoveBus: i() })}>{t('plan.remove')}</button>
                <Show when={b.want}>
                  <span class="dim small"> {b.want}</span>
                </Show>
                <Warn text={b.short} />
              </div>
            )}
          </For>
          <Warn text={problemOn('Buses')} />
          <details>
            <summary>
              {t('cap.lines')} ({s()!.lines.filter((l) => l.on).length} / {s()!.lines.length})
            </summary>
            <table class="setup-lines">
              <tbody>
                <For each={s()!.lines}>
                  {(l) => (
                    <tr>
                      <td>
                        <input type="checkbox" checked={l.on} onChange={(e) => C({ SetLine: { id: l.id, on: e.currentTarget.checked } })} />
                      </td>
                      <td class="mono">{l.id}</td>
                      <td>
                        <input size={10} value={l.name} onChange={(e) => C({ NameLine: { id: l.id, name: e.currentTarget.value } })} />
                      </td>
                    </tr>
                  )}
                </For>
              </tbody>
            </table>
          </details>
          <Warn text={problemOn('Lines')} />

          <h4>{t('plan.step_settings')}</h4>
          <For each={s()!.hows}>
            {(h) => (
              <div class="row">
                <label>
                  <input type="radio" name="setup-how" data-setup-how={h.how} checked={h.on} onChange={() => C({ SetHow: h.how })} />
                  {h.text} <span class="dim small">{h.detail}</span>
                </label>
              </div>
            )}
          </For>
          <Show when={s()!.rate_note}>
            {(n) => (n().warn ? <Warn text={n().text} /> : <div class="dim small">{n().text}</div>)}
          </Show>
          <Show when={s()!.how === 'Hand'}>
            <div class="row">
              {t('cap.rate')}{' '}
              <select data-setup-rate value={String(s()!.rate_hz)} onChange={(e) => C({ SetRate: Number(e.currentTarget.value) })}>
                <Show when={!s()!.rates.includes(s()!.rate_hz)}>
                  <option value={String(s()!.rate_hz)}>{fmtRate(s()!.rate_hz)}</option>
                </Show>
                <For each={s()!.rates}>{(r) => <option value={String(r)}>{fmtRate(r)}</option>}</For>
              </select>
              <Show when={s()!.rate_max}>
                <span class="dim small"> {t('cap.rate_max')} {fmtRate(s()!.rate_max!)}</span>
              </Show>
              <Show when={s()!.buses.length}>
                <label>
                  {' '}
                  <input type="checkbox" checked={s()!.rate_auto} onChange={(e) => C({ SetRateAuto: e.currentTarget.checked })} />
                  {t('plan.rate_auto')}
                </label>
              </Show>
            </div>
            <For each={s()!.buses}>{(b) => <Warn text={b.short} />}</For>
            <Warn text={problemOn('Rate')} />
            <div class="row">
              {t('cap.mode')}{' '}
              <For each={s()!.modes}>
                {(m) => (
                  <label>
                    <input type="radio" name="setup-mode" checked={s()!.mode === m.mode} onChange={() => C({ SetMode: m.mode })} />
                    {m.name}{' '}
                  </label>
                )}
              </For>
            </div>
            <div class="row">
              {t('cap.length')}{' '}
              <input
                data-setup-length
                size={8}
                value={s()!.length.Seconds ?? (s()!.length.Samples ?? 0) / Math.max(1, s()!.rate_hz)}
                onChange={(e) => C({ SetLength: { Seconds: Number(e.currentTarget.value) } })}
              />{' '}
              {t('cap.seconds')}
            </div>
            <Warn text={problemOn('Length')} />
          </Show>
          <Show when={s()!.triggers.length}>
            <div class="row">
              {t('cap.trigger')}{' '}
              <select
                data-setup-trigger
                value={s()!.trigger?.line ?? ''}
                onChange={(e) => {
                  const line = e.currentTarget.value;
                  C({ SetTrigger: line ? { line, kind: s()!.trigger?.kind ?? s()!.triggers[0] } : null });
                }}
              >
                <option value="">{t('cap.trigger_none')}</option>
                <For each={s()!.lines.filter((l) => l.on)}>{(l) => <option value={l.id}>{`${l.name} (${l.id})`}</option>}</For>
              </select>
              <Show when={s()!.trigger}>
                <select value={s()!.trigger!.kind} onChange={(e) => C({ SetTrigger: { line: s()!.trigger!.line, kind: e.currentTarget.value } })}>
                  <For each={s()!.triggers}>{(k) => <option value={k}>{k}</option>}</For>
                </select>
              </Show>
            </div>
            <Warn text={problemOn('Trigger')} />
          </Show>
          <Show when={s()!.thresholds}>
            <div class="row">
              {t('cap.threshold')}{' '}
              <input
                size={6}
                value={s()!.threshold_v ?? ''}
                placeholder={t('cap.threshold_device')}
                onChange={(e) => C({ SetThreshold: e.currentTarget.value ? Number(e.currentTarget.value) : null })}
              />{' '}
              V
            </div>
          </Show>

          <h4>{t('plan.step_conditions')}</h4>
          <For each={s()!.condition_names}>
            {(c) => (
              <label class="row">
                <input
                  type="checkbox"
                  data-condition={c.key}
                  checked={!!s()!.conditions[c.key]}
                  onChange={(e) => C({ SetCondition: { key: c.key, on: e.currentTarget.checked } })}
                />
                {c.name}
              </label>
            )}
          </For>
          <p class="dim small">{t('plan.conditions_hint')}</p>
        </Show>

        <div class="row setup-start">
          <button data-setup-start disabled={!s()!.can_start} onClick={() => C('Start')} title="F5">
            {t('cap.start')}
          </button>
          <button disabled={!s()!.last || s()!.capturing} onClick={() => C('RepeatLast')} title="Ctrl+F5">
            {t('cap.repeat')}
          </button>
          <Show when={s()!.progress}>
            <span class={s()!.progress!.failed ? 'warn' : 'dim'}> {s()!.progress!.state}</span>
          </Show>
        </div>
        <Show when={s()!.problem && !['Buses', 'Lines', 'Rate', 'Length', 'Trigger', 'Device'].includes(s()!.problem!.field)}>
          <Warn text={s()!.problem!.text} />
        </Show>

        <h4>{t('cap.presets')}</h4>
        <div class="row">
          <select
            value=""
            onChange={(e) => {
              const p = e.currentTarget.value;
              e.currentTarget.value = '';
              if (p) C({ LoadPreset: p });
            }}
          >
            <option value="">{t('cap.load')}…</option>
            <For each={s()!.presets}>{(p) => <option value={p}>{p}</option>}</For>
          </select>{' '}
          <input size={14} value={preset()} onInput={(e) => setPreset(e.currentTarget.value)} placeholder={t('cap.preset_save')} />
          <button disabled={!preset().trim()} onClick={() => C({ SavePreset: preset() })}>
            {t('cap.preset_save')}
          </button>
        </div>
      </Show>
    </div>
  );
}
