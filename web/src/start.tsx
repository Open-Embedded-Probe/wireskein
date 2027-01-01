// The start screen and the capture's settings in full (docs/app.md §3.1-3.3, the desktop app's capture.rs), drawn
// from the core's models (state.rs: `start` = start::start_view, `setup` = start::setup_view); every change goes back
// as the core's command (`Capture: ...`). In the browser the devices are the OEP probes the user gives the page (WebUSB:
// `AddProbe`, usb.ts) and the demo device (wireskein_capture::demo_now: its samples made at once): the same flow for
// both, a device -> Capture -> the results.

import { For, Show, createEffect, createSignal } from 'solid-js';
import { chooseProbe, usbReach } from './capture';
import { cmd, lastError, notOpened, runId, setNotice, st, t } from './core';
import { openRecent } from './files';
import { forgetRecent, recentFiles } from './recent';
import { Folded, Hint, Item, Said, Title, holds } from './look';
import { captureNow } from './ribbon';
import { keyNames, setUnfoldOptional, showPanel, unfoldOptional } from './screen';

type Setup = {
  unavailable: string | null;
  devices: { source: string; label: string; detail: string; chosen: boolean; open: boolean }[];
  listing: boolean;
  failures: [string, string][];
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
  analog: { id: string; name: string; on: boolean }[];
  rate_hz: number;
  how: string;
  hows: { how: string; text: string; detail: string; on: boolean }[];
  ended: string | null;
  given: string | null;
  max_samples: number | null;
  pretrigger: number | null;
  rate_auto: boolean;
  rates: number[];
  rate_free: boolean;
  rate_max: number | null;
  rate_note: { text: string; warn: boolean } | null;
  modes: { mode: string; name: string }[];
  mode: string;
  length: { Samples?: number; Seconds?: number };
  triggers: string[];
  analog_triggers: string[];
  trigger: { line: string; kind: string } | null;
  trigger_volts: number | null;
  thresholds: null | { steps: number[] } | { min: number; max: number; step: number };
  threshold_v: number | null;
  conditions: Record<string, boolean>;
  condition_names: { key: string; name: string }[];
  problem: { field: string; text: string } | null;
  can_start: boolean;
  capturing: boolean;
  progress: { state: string; fraction: number | null; failed: boolean; advice: string | null } | null;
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

/** A setting of the capture as the core has it for the bar (`quick::Quick`): the start screen's steps are drawn from
 * the same (the band's fields are too, through `fields.rs`). */
type QuickChoice = { label: string; detail: string; on: boolean; cmd: unknown };
type Quick = {
  kind: 'device' | 'channels' | 'how' | 'trigger';
  name: string;
  value: string;
  enabled: boolean;
  choices: QuickChoice[];
  rows: { name: string; id: string; choices: QuickChoice[] }[];
  note: string | null;
};
/** Why "Capture" cannot start now (the core's `Session::capture_blocked`; null: it can). */
export const blocked = (): { step: Quick['kind']; text: string } | null => st()?.capture_blocked ?? null;

/** A line with the conditions it can be given, a row each (the trigger: ↑ ↓ H L); the one set marked, pressed again
 * off. Of the start screen (from `quick`) and of the band's trigger (from its field's model). */
export function ChoiceGrid(p: { rows: { name: string; choices: { label: string; on: boolean; tip: string; run: () => void }[] }[]; off?: boolean }) {
  return (
    <div class="tgrid" data-trigger-rows>
      <For each={p.rows} keyed={false}>
        {(r) => (
          <div class="tgrid-row" data-trigger-line={r().name}>
            <span class="mono tgrid-name">{r().name}</span>
            <span class="rseg" role="group" aria-label={r().name}>
              <For each={r().choices} keyed={false}>
                {(c) => (
                  <button type="button" class={['rsegb', { on: c().on }]} disabled={p.off} title={c().tip || undefined} aria-label={c().tip || `${r().name} ${c().label}`} aria-pressed={c().on ? 'true' : 'false'} data-trigger-mark={c().label} onClick={() => c().run()}>
                    {c().label}
                  </button>
                )}
              </For>
            </span>
          </div>
        )}
      </For>
    </div>
  );
}

const STEP = ['①', '②', '③', '④'];

/** Where the waveform goes while no recording is open: the capture's setup itself, in the order of the work and all
 * in place (nothing drops over it): ① the device (a press chooses it), ② the lines used, ③ the rate and the length,
 * ④ the trigger, then the one "Capture". The steps after the device are quiet until one is chosen, each saying why;
 * "Capture" is greyed until a capture can start, with why under it. Beside them: Open a file, Try the demo (one
 * press: the demo device chosen and captured), the recent files (where the browser gives their places), the presets. Every step is the
 * core's `quick` model, the same the band's fields are made of. */
export function StartScreen() {
  const v = () => st()?.start;
  const key = (id: string) => keyNames()[id] ?? '';
  const quick = (k: Quick['kind']) => ((st()?.quick ?? []) as Quick[]).find((x) => x.kind === k);
  const capturing = () => !!st()?.setup?.capturing;
  const why = () => (capturing() ? null : blocked());
  let root!: HTMLDivElement;
  // a capture asked for that could not start (F5, a script): the step to put right brought into view
  createEffect(
    () => st()?.capture_nudge as number | undefined,
    (n, was) => {
      if (was === undefined || n === was) return;
      const el = root?.querySelector<HTMLElement>(`[data-step="${blocked()?.step ?? 'device'}"]`);
      el?.scrollIntoView({ block: 'nearest' });
      el?.querySelector<HTMLElement>('button:not(:disabled)')?.focus();
    },
  );
  const Step = (p: { n: number; kind: Quick['kind']; children: unknown; head?: unknown }) => {
    const q = () => quick(p.kind);
    return (
      <section class={['start-step', { off: !q()?.enabled, missing: why()?.step === p.kind }]} data-step={p.kind} data-step-on={q()?.enabled ? '' : undefined} aria-label={q()?.name}>
        <div class="row start-step-head">
          <h4 class="grow">
            <span class="start-n">{STEP[p.n - 1]}</span> {q()?.name} <span class="dim start-value" data-step-value>{q()?.value}</span>
          </h4>
          {p.head as never}
        </div>
        <Show when={q()?.enabled} fallback={<p class="dim small" data-step-why>{q()?.note ?? t('start.after_device')}</p>}>
          {p.children as never}
        </Show>
      </section>
    );
  };
  const Choices = (p: { kind: Quick['kind'] }) => (
    <For each={quick(p.kind)?.choices ?? []} keyed={false}>
      {(c) => <Item radio on={c().on} name={c().label} detail={c().detail} data={{ 'data-step-choice': c().label }} onClick={() => !c().on && C(c().cmd)} />}
    </For>
  );
  return (
    <div class="empty start" data-start ref={root}>
      <h2>{t('start.title')}</h2>
      {/* (a link to a recording that could not be read lands here: the status bar's line alone is easily missed, and
          goes with the next command) */}
      <Show when={notOpened() ?? lastError()}>{(why) => <p class="err start-error" role="alert" data-start-error>{why()}</p>}</Show>
      <div class="start-cols">
        <div class="start-setup" data-start-setup>
          {/* (a wide window: what is captured with on the left, how on the right, all four in sight above "Capture") */}
          <div class="start-steps">
          <div class="start-half">
          <Step
            n={1}
            kind="device"
            head={
              <button type="button" class="small" data-start-rescan disabled={capturing()} onClick={() => C('Refresh')}>
                {t('cap.refresh')}
              </button>
            }
          >
            <For each={v()?.devices ?? []} keyed={false}>
              {(d: () => Setup['devices'][number]) => (
                <Item
                  radio
                  on={d().chosen}
                  name={d().label}
                  detail={[d().chosen ? t(d().open ? 'start.in_use' : 'start.not_open') : '', d().detail].filter(Boolean).join(' · ')}
                  tip={d().source}
                  data={{ 'data-start-device': d().source }}
                  onClick={() => {
                    if (capturing()) return;
                    C({ OpenDevice: d().source });
                    C('Shown');
                  }}
                />
              )}
            </For>
            <Show when={!(v()?.devices ?? []).length}>
              <p class="dim small">{t(v()?.listing ? 'cap.listing' : 'start.no_devices')}</p>
            </Show>
            <For each={v()?.failures ?? []} keyed={false}>{(f: () => [string, string]) => <Hint>{`${f()[0]}: ${f()[1]}`}</Hint>}</For>
            <Warn text={st()?.setup?.open_error} />
            <Show when={v()?.unavailable}>
              <p class="dim small">{v().unavailable}</p>
            </Show>
            <AddProbe where="start" />
          </Step>
          <Step n={2} kind="channels">
            <ChannelGrid />
          </Step>
          </div>
          <div class="start-half">
          <Step n={3} kind="how">
            <Choices kind="how" />
            {/* by hand: the mode, the rate and the length here, in place */}
            <Show when={st()?.setup?.how === 'Hand'}>
              <ByHand />
            </Show>
            <Show when={quick('how')?.note}>
              <Hint>{quick('how')!.note}</Hint>
            </Show>
          </Step>
          <Step n={4} kind="trigger">
            <Choices kind="trigger" />
            <Show when={quick('trigger')?.rows.length} fallback={<Hint>{quick('trigger')?.note}</Hint>}>
              <Folded name={t('start.trigger_lines')} open={!!st()?.setup?.trigger} id="start-trigger">
                <Hint>{t('start.trigger_tip')}</Hint>
                <ChoiceGrid
                  off={capturing()}
                  rows={(quick('trigger')?.rows ?? []).map((r) => ({
                    name: r.name,
                    choices: r.choices.map((c) => ({ label: c.label, on: c.on, tip: c.detail, run: () => void C(c.cmd) })),
                  }))}
                />
              </Folded>
            </Show>
          </Step>
          </div>
          </div>
          {/* the one "Capture": greyed until it can start, why said under it (and under the pointer); it stays in
              sight at the foot while the steps above scroll */}
          <div class="start-foot" data-start-foot>
          <button
            type="button"
            class="go big start-go"
            data-start-new
            disabled={capturing() || !!why()}
            title={why()?.text ?? key('capture.start')}
            data-why={why()?.text}
            aria-label={`${t('start.new')} ${key('capture.start')}`.trim()}
            aria-describedby="start-said"
            onClick={captureNow}
          >
            <span>● {t('quick.capture')}</span>
            <span class="small">{key('capture.start')}</span>
          </button>
          <p class={['start-said', why() ? 'warn' : 'dim']} id="start-said" data-start-said data-start-blocked={why()?.step}>
            {st()?.start_said}
          </p>
          </div>
        </div>
        <div class="start-side" data-start-side>
          <h4>{t('start.other')}</h4>
          <button type="button" data-start-open onClick={() => runId('app.open')}>
            {t('start.open')} <span class="keys">{key('app.open')}</span>
          </button>
          <p class="dim small">{t('web.open_hint')}</p>
          <button type="button" data-start-demo disabled={capturing()} onClick={() => C('TryDemo')} title={t('start.demo_hint')}>
            {t('start.demo')}
          </button>
          <p class="dim small">{t('start.demo_hint')}</p>
          {/* (where the browser gives a file's place: elsewhere there is nothing to keep) */}
          <Show when={recentFiles().length}>
            <h4>{t('start.recent')}</h4>
            <For each={recentFiles()}>
              {(f) => (
                <p>
                  <a href="#" data-start-recent={f.name} onClick={(e) => { e.preventDefault(); void openRecent(f.id); }}>{f.name}</a>
                </p>
              )}
            </For>
            <p class="small">
              <a href="#" class="dim" data-start-forget onClick={(e) => { e.preventDefault(); void forgetRecent(); }}>{t('start.forget_recent')}</a>
            </p>
          </Show>
          <h4>{t('start.presets')}</h4>
          <Show when={(v()?.presets ?? []).length} fallback={<p class="dim">{t('start.no_presets')}</p>}>
            <For each={v()?.presets ?? []}>
              {(p: string) => (
                <p>
                  <a href="#" data-start-preset={p} onClick={(e) => { e.preventDefault(); C({ LoadPreset: p }); C('Shown'); }}>{p}</a>
                </p>
              )}
            </For>
          </Show>
        </div>
      </div>
    </div>
  );
}

/** The browser's list of USB probes, asked for by a press: the one chosen is this page's from then on, and the capture's
 * device. Where the browser cannot, why, in its place. */
export function AddProbe(p: { where: 'start' | 'setup' | 'band' }) {
  const reach = usbReach();
  const add = async () => {
    try {
      const source = await chooseProbe();
      if (!source) return;
      await C('Refresh');
      await C({ OpenDevice: source });
      await C('Shown');
    } catch (e) {
      setNotice(String((e as Error).message ?? e));
    }
  };
  return (
    <>
      <Show when={reach === 'ok'}>
        <button type="button" class="small" data-add-probe={p.where} disabled={!!st()?.setup?.capturing} title={t('web.usb_add_tip')} onClick={() => void add()}>
          {t('web.usb_add')}
        </button>
      </Show>
      <Show when={p.where !== 'band'}>
        <p class="dim small" data-usb-reach={reach}>{t(`web.usb_${reach}`)}</p>
      </Show>
    </>
  );
}

const Warn = (p: { text: string | null | undefined }) => (
  <Show when={p.text}>
    <p class="warn small">▲ {p.text}</p>
  </Show>
);

const setup = (): Setup | undefined => st()?.setup;

/** The device's channels: how many are taken and the fastest rate for that many, many at a time, each a button of a
 * grid by the device's own name for it (of the capture side and of the bar at the top). */
export function ChannelGrid() {
  const s = setup;
  const q = () => (st()?.quick ?? []).find((x: { kind: string }) => x.kind === 'channels') as { note: string | null; choices: { label: string; cmd: unknown }[] } | undefined;
  // (of a device of voltages alone, those: `Settings::main_lines`)
  const main = () => (s()?.lines.length ? s()!.lines : (s()?.analog ?? []));
  const taken = () =>
    t('quick.taken')
      .replace('{on}', String(main().filter((l) => l.on).length))
      .replace('{n}', String(main().length));
  return (
    <div data-channel-grid>
      <Hint>{q()?.note ? `${taken()} · ${q()!.note}` : taken()}</Hint>
      <div class="row wrap">
        <For each={q()?.choices ?? []} keyed={false}>{(c) => <button type="button" class="small" onClick={() => C(c().cmd)}>{c().label}</button>}</For>
      </div>
      <div class="cgrid">
        <For each={s()?.lines ?? []} keyed={false}>
          {(l) => (
            <button
              type="button"
              class={['mono', { on: l().on }]}
              data-line={l().id}
              aria-pressed={l().on ? 'true' : 'false'}
              title={l().name && l().name !== l().id ? l().name : undefined}
              onClick={() => C({ SetLine: { id: l().id, on: !l().on } })}
            >
              {l().id}
            </button>
          )}
        </For>
      </div>
      <Show when={s()?.analog.length}>
        <Hint>{t('cap.analog')}</Hint>
        <div class="cgrid">
          <For each={s()?.analog ?? []} keyed={false}>
            {(l) => (
              <button
                type="button"
                class={['mono', { on: l().on }]}
                data-analog={l().id}
                aria-pressed={l().on ? 'true' : 'false'}
                title={l().name && l().name !== l().id ? l().name : undefined}
                onClick={() => C({ SetAnalog: { id: l().id, on: !l().on } })}
              >
                {l().id}
              </button>
            )}
          </For>
        </div>
      </Show>
    </div>
  );
}

/** The capture's settings in full (dropped below the band from "More"), in the order they are used: the device; its channels; how to capture (by itself, with what each way
 * comes to; by hand, the mode, the rate and the length), the trigger, the rest folded; what is optional, folded; the
 * presets; what is done after a capture. "Capture" itself is on the line at the top and on the band. */
export function SetupPanel() {
  const s = setup;
  const [preset, setPreset] = createSignal('');
  const problemOn = (...fields: string[]) => (fields.includes(s()?.problem?.field ?? '') ? s()?.problem?.text : null);
  // shown: F5 starts from now on
  createEffect(
    () => st()?.setup?.shown,
    (shown) => {
      if (shown === false) C('Shown');
    },
  );
  // (asked for by the results' "Set conditions": once)
  createEffect(unfoldOptional, (on) => void (on && queueMicrotask(() => setUnfoldOptional(false))));
  return (
    <div class="setup" data-setup>
      <Title>{t('side.capture')}</Title>
      <Show when={s()} fallback={<p class="dim">…</p>}>
        <Show when={s()!.unavailable}>
          <Hint>{s()!.unavailable}</Hint>
        </Show>
        <Show when={s()!.last && !s()!.capturing}>
          <button data-setup-repeat onClick={() => C('RepeatLast')} title={`${t('tip.capture.repeat')} (Ctrl+F5)`}>{t('cap.repeat')}</button>
        </Show>
        <Show when={s()!.progress}>{(p) => <Said level={p().failed ? 'fail' : 'ok'} text={p().state} />}</Show>
        <Show when={s()!.ended}>
          <Said level="warn" text={s()!.ended!} />
        </Show>
        <Show when={s()!.progress?.advice}>
          <p class="small">{s()!.progress!.advice}</p>
        </Show>

        <div class="row head">
          <h4 class="grow">{t('quick.device')}</h4>
          <button class="small" onClick={() => C('Refresh')}>{t('cap.refresh')}</button>
        </div>
        <For each={s()!.devices} keyed={false}>
          {(d) => (
            <Item
              radio
              on={d().chosen}
              name={d().label}
              detail={[d().chosen ? t(d().open ? 'start.in_use' : 'start.not_open') : '', d().detail].filter(Boolean).join(' · ')}
              tip={d().source}
              data={{ 'data-device': d().source }}
              onClick={() => C({ OpenDevice: d().source })}
            />
          )}
        </For>
        <Show when={!s()!.listing && !s()!.devices.length}>
          <Hint>{t('start.no_devices')}</Hint>
        </Show>
        <For each={s()!.failures} keyed={false}>{(f) => <Hint>{`${f()[0]}: ${f()[1]}`}</Hint>}</For>
        <Show when={s()!.opening}>
          <Hint>{t('cap.opening')}</Hint>
        </Show>
        <Warn text={s()!.open_error} />
        <Warn text={problemOn('Device')} />
        <AddProbe where="setup" />

        <Show when={s()!.device}>
          <h4>{t('quick.channels')}</h4>
          <ChannelGrid />
          <Warn text={problemOn('Lines')} />

          <h4>{t('cap.how')}</h4>
          <For each={s()!.hows} keyed={false}>
            {(h) => <Item radio on={h().on} name={h().text} detail={h().detail} data={{ 'data-setup-how': h().how }} onClick={() => !h().on && C({ SetHow: h().how })} />}
          </For>
          <Show when={s()!.how !== 'Hand' && s()!.rate_note}>
            <Note />
          </Show>
          <Show when={s()!.how === 'Hand'}>
            <ByHand />
          </Show>
          <Trigger />
          <For each={s()!.buses} keyed={false}>{(b) => <Warn text={b().short} />}</For>
          <Warn text={problemOn('Mode', 'Rate', 'Length', 'Segments', 'Trigger')} />
          <Show when={s()!.pretrigger != null || s()!.thresholds}>
            <Folded name={t('cap.more')} what={problemOn('Pretrigger', 'Threshold')} id="more">
              <Show when={s()!.pretrigger != null}>
                <label class="field">
                  <span>{t('cap.pretrigger')}</span>
                  <input type="number" min={0} value={s()!.pretrigger ?? 0} onChange={(e) => C({ SetPretrigger: Math.max(0, Math.round(Number(e.currentTarget.value))) })} />
                </label>
              </Show>
              <Show when={s()!.thresholds}>
                <label class="field">
                  <span>{t('cap.threshold')} (V)</span>
                  <input value={s()!.threshold_v ?? ''} placeholder={t('cap.threshold_device')} onChange={(e) => C({ SetThreshold: e.currentTarget.value ? Number(e.currentTarget.value) : null })} />
                </label>
              </Show>
            </Folded>
          </Show>
          <Optional />
          <Warn text={problemOn('Buses')} />
        </Show>
        <Show when={s()!.problem && !['Buses', 'Lines', 'Mode', 'Rate', 'Length', 'Segments', 'Trigger', 'Device', 'Pretrigger', 'Threshold'].includes(s()!.problem!.field)}>
          <Warn text={s()!.problem!.text} />
        </Show>

        <h4>{t('cap.presets')}</h4>
        <Show when={s()!.presets.length}>
          <select
            class="fill"
            value=""
            aria-label={t('cap.load')}
            onChange={(e) => {
              const p = e.currentTarget.value;
              e.currentTarget.value = '';
              if (p) C({ LoadPreset: p });
            }}
          >
            <option value="">{t('cap.load')}…</option>
            <For each={s()!.presets}>{(p) => <option value={p}>{p}</option>}</For>
          </select>
        </Show>
        <div class="row">
          <input class="grow" value={preset()} aria-label={t('cap.preset_save')} onInput={(e) => setPreset(e.currentTarget.value)} placeholder={t('cap.preset_save')} />
          <button disabled={!preset().trim()} onClick={() => C({ SavePreset: preset() })}>{t('unsaved.save')}</button>
        </div>
        <h4>{t('cap.after')}</h4>
        <a href="#" onClick={(e) => (e.preventDefault(), showPanel('auto'))}>{t('panel.auto')}</a>
      </Show>
    </div>
  );
}

/** Why the rate is what it is, or what to know of it. */
const Note = () => <Show when={setup()?.rate_note}>{(n) => (n().warn ? <Warn text={n().text} /> : <Hint>{n().text}</Hint>)}</Show>;

/** The mode, the rate and the length, as set by hand. */
function ByHand() {
  const s = () => setup()!;
  const secs = () => s().length.Seconds !== undefined;
  const samples = () => s().length.Samples ?? Math.round((s().length.Seconds ?? 0) * s().rate_hz);
  const seconds = () => s().length.Seconds ?? (s().length.Samples ?? 0) / Math.max(1, s().rate_hz);
  return (
    <div class="fields">
      <label class="field">
        <span>{t('cap.mode')}</span>
        <select data-setup-mode value={s().mode} onChange={(e) => C({ SetMode: e.currentTarget.value })}>
          <For each={s().modes}>{(m) => <option value={m.mode} selected={m.mode === s().mode}>{m.name}</option>}</For>
        </select>
      </label>
      <label class="field">
        <span>{t('quick.rate')}</span>
        <select ref={holds(() => String(s().rate_hz))} data-setup-rate value={String(s().rate_hz)} onChange={(e) => C({ SetRate: Number(e.currentTarget.value) })}>
          <Show when={!s().rates.includes(s().rate_hz)}>
            <option value={String(s().rate_hz)}>{fmtRate(s().rate_hz)}</option>
          </Show>
          <For each={s().rates}>{(r) => <option value={String(r)}>{fmtRate(r)}</option>}</For>
        </select>
      </label>
      <Show when={s().rate_free}>
        {/* any rate, in MS/s as the rest of the app says it (to the sample a second) */}
        <label class="field">
          <span>MS/s</span>
          <input data-setup-rate-free value={s().rate_hz / 1e6} onChange={(e) => {
            const hz = Math.round(Number(e.currentTarget.value) * 1e6);
            if (hz >= 1) C({ SetRate: hz });
          }} />
        </label>
      </Show>
      <label class="field" title={t('cap.rate_auto_tip')}>
        <span />
        <span>
          <input type="checkbox" checked={s().rate_auto} onChange={(e) => C({ SetRateAuto: e.currentTarget.checked })} />
          {t('cap.rate_auto')}
        </span>
      </label>
      <Note />
      <div class="field">
        <span>{t('cap.length')}</span>
        <span class="row">
          <input
            class="grow"
            data-setup-length
            aria-label={t('cap.length')}
            value={secs() ? seconds() : samples()}
            onChange={(e) => {
              const v = Number(e.currentTarget.value);
              if (v >= 0) C({ SetLength: secs() ? { Seconds: v } : { Samples: Math.round(v) } });
            }}
          />
          <select aria-label={t('cap.length')} value={secs() ? 's' : 'n'} onChange={(e) => C({ SetLength: e.currentTarget.value === 's' ? { Seconds: seconds() } : { Samples: samples() } })}>
            <option value="s">{t('cap.seconds')}</option>
            <option value="n">{t('cap.samples')}</option>
          </select>
        </span>
      </div>
      <Show when={s().max_samples}>
        <Hint>{`${t('cap.max_samples')} ${s().max_samples}`}</Hint>
      </Show>
    </div>
  );
}

/** The trigger, where the device has one: its line and edge. */
function Trigger() {
  const s = () => setup()!;
  // on an analog line it is a voltage crossed
  const isAnalog = (line: string) => s().analog.some((l) => l.id === line);
  const kindsOf = (line: string) => (isAnalog(line) ? s().analog_triggers : s().triggers);
  return (
    <Show when={s().triggers.length || s().analog_triggers.length}>
      <div class="field">
        <span>{t('cap.trigger')}</span>
        <span class="row">
          <select ref={holds(() => s().trigger?.line ?? '')}
            class="grow"
            data-setup-trigger
            aria-label={t('cap.trigger')}
            value={s().trigger?.line ?? ''}
            onChange={(e) => {
              const line = e.currentTarget.value;
              const kinds = kindsOf(line);
              const kind = s().trigger?.kind;
              C({ SetTrigger: line ? { line, kind: kind && kinds.includes(kind) ? kind : kinds[0] } : null });
            }}
          >
            <option value="">{t('cap.trigger_none')}</option>
            <For each={[...(s().triggers.length ? s().lines : []), ...(s().analog_triggers.length ? s().analog : [])].filter((l) => l.on)}>
              {(l) => <option value={l.id}>{l.name === l.id ? l.id : `${l.name} (${l.id})`}</option>}
            </For>
          </select>
          <Show when={s().trigger && isAnalog(s().trigger!.line)}>
            <input
              class="num"
              data-trigger-volts
              aria-label={`${t('cap.trigger')} ${t('cap.volts')}`}
              value={String(s().trigger_volts ?? '')}
              onChange={(e) => {
                const v = parseFloat(e.currentTarget.value);
                if (Number.isFinite(v)) C({ SetTriggerVolts: v });
                else e.currentTarget.value = String(s().trigger_volts ?? '');
              }}
            />
            <span>V</span>
          </Show>
          <Show when={s().trigger}>
            <select ref={holds(() => s().trigger!.kind)} aria-label={t('cap.trigger')} value={s().trigger!.kind} onChange={(e) => C({ SetTrigger: { line: s().trigger!.line, kind: e.currentTarget.value } })}>
              <For each={kindsOf(s().trigger!.line)}>{(k) => <option value={k}>{k}</option>}</For>
            </select>
          </Show>
        </span>
      </div>
    </Show>
  );
}

/** What is not needed to capture, folded: the buses to look for, the channels' names, the pass conditions. What is
 * given is said while it is folded, with a button that lets it go. */
function Optional() {
  const s = () => setup()!;
  return (
    <>
      <Folded name={t('cap.optional')} what={s().given} open={unfoldOptional()} id="optional">
        <Hint>{t('cap.optional_hint')}</Hint>
        <h4>{t('cap.opt_buses')}</h4>
        <div class="row">
          <button class={{ on: !s().buses.length }} title={t('plan.auto_hint')} onClick={() => s().buses.length && C('ClearBuses')}>{t('plan.auto')}</button>
          <select
            class="grow"
            data-plan-add
            aria-label={t('plan.add')}
            value=""
            onChange={(e) => {
              const p = e.currentTarget.value;
              e.currentTarget.value = '';
              if (p) C({ AddBus: { protocol: p, speed: null } });
            }}
          >
            <option value="">{t('plan.add')}</option>
            <For each={s().protocols}>{(p) => <option value={p.name}>{p.name}</option>}</For>
          </select>
        </div>
        <Show when={!s().buses.length}>
          <Hint>{t('plan.auto_hint')}</Hint>
        </Show>
        <For each={s().buses} keyed={false}>
          {(b, i) => (
            <div class="plan-bus" data-plan-bus={b().protocol}>
              <div class="row">
                <b class="grow">{b().protocol}</b>
                <button class="small" onClick={() => C({ RemoveBus: i })}>{t('plan.remove')}</button>
              </div>
              <label class="field">
                <span>{t('plan.speed')}</span>
                <input value={b().speed ?? ''} placeholder={t(b().clocked ? 'plan.speed_clock' : 'plan.speed_bit')} onChange={(e) => C({ SetBusSpeed: { bus: i, speed: parseSi(e.currentTarget.value) } })} />
              </label>
              <For each={b().pins} keyed={false}>
                {(p) => (
                  <div class="field">
                    <Show when={p().names.length} fallback={<span>{p().name}</span>}>
                      <select ref={holds(() => p().name)} data-plan-name={p().role} title={t('plan.name_choice')} value={p().name} onChange={(e) => C({ SetBusName: { bus: i, role: p().role, name: e.currentTarget.value } })}>
                        <For each={p().names}>{(n) => <option value={n}>{n}</option>}</For>
                      </select>
                    </Show>
                    <select ref={holds(() => p().line ?? '')} data-plan-pin={p().role} aria-label={p().name} value={p().line ?? ''} onChange={(e) => C({ SetBusPin: { bus: i, role: p().role, line: e.currentTarget.value || null } })}>
                      <Show when={p().optional || !p().line}>
                        <option value="">{t('plan.role_none')}</option>
                      </Show>
                      <For each={s().lines}>{(l) => <option value={l.id}>{l.name === l.id ? l.id : `${l.id} (${l.name})`}</option>}</For>
                    </select>
                  </div>
                )}
              </For>
              <Show when={b().want}>
                <Hint>{b().want}</Hint>
              </Show>
              <Warn text={b().short} />
            </div>
          )}
        </For>
        <Show when={s().buses.length}>
          <button title={t('cap.name_by_roles_tip')} onClick={() => C('NameByRoles')}>{t('cap.name_by_roles')}</button>
        </Show>
        <h4>{t('cap.opt_names')}</h4>
        <For each={s().lines.filter((l) => l.on)} keyed={(l) => l.id}>
          {(l) => (
            <label class="field">
              <span class="mono">{l().id}</span>
              {/* (empty: the device's own name) */}
              <input data-line-name={l().id} value={l().name === l().id ? '' : l().name} placeholder={l().id} onChange={(e) => C({ NameLine: { id: l().id, name: e.currentTarget.value.trim() || l().id } })} />
            </label>
          )}
        </For>
        <h4>{t('cap.opt_conditions')}</h4>
        <For each={s().condition_names}>
          {(c) => (
            <label class="row">
              <input type="checkbox" data-condition={c.key} checked={!!s().conditions[c.key]} onChange={(e) => C({ SetCondition: { key: c.key, on: e.currentTarget.checked } })} />
              {c.name}
            </label>
          )}
        </For>
        <Hint>{t('plan.conditions_hint')}</Hint>
      </Folded>
      <Show when={s().given}>
        <button data-forget onClick={() => C('Forget')}>{t('cap.forget')}</button>
      </Show>
    </>
  );
}
