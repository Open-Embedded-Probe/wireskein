// The details of what is chosen (the core's `detail`: one thing at a time - a channel, a bus, an item read, a marker,
// a range, else the recording): its facts, and what can be done with it, as the desktop app's detail.rs. Beside a
// channel, an item, a range or the recording, what is at the pointer and between the cursors.

import { For, Show } from 'solid-js';
import { cmd, runId, st, t } from './core';
import { Acts, Hint, Pair, Said, type Level } from './look';
import { MeasurePanel, RecordingMore, claimAct, fmtSecs, hexOf, rgbOf, thresholdText, type Derived } from './panels';
import { showPanel } from './screen';

type Subject = 'Recording' | 'Range' | { Channel: string } | { Bus: number } | { Item: { claim: number; layer: number; row: number } } | { Marker: number };
interface Detail {
  subject: Subject;
  kind: string;
  title: string;
  state: [Level, string] | null;
  rows: { label: string; value: string }[];
  notes: [Level, string][];
}

export function DetailPanel() {
  const d = (): Detail | null => st()?.detail ?? null;
  const of = (k: string) => {
    const s = d()?.subject;
    return s && typeof s === 'object' && k in s ? (s as unknown as Record<string, never>)[k] : null;
  };
  return (
    <Show when={d()} fallback={<Hint>{t('doc.none')}</Hint>}>
      <div class="detail" data-detail={typeof d()!.subject === 'string' ? (d()!.subject as string) : Object.keys(d()!.subject)[0]}>
        <div class="row">
          <span class="dim small grow">{d()!.kind}</span>
          {/* the way back to the recording */}
          <Show when={d()!.subject !== 'Recording'}>
            <button class="quiet" data-detail-back title={t('detail.recording')} onClick={() => cmd({ Choose: 'Recording' })}>×</button>
          </Show>
        </div>
        <Show when={d()!.title}>
          <h3 class="title cut" title={d()!.title}>{d()!.title}</h3>
        </Show>
        <Show when={d()!.state}>{(x) => <Said level={x()[0]} text={x()[1]} />}</Show>
        <For each={d()!.rows} keyed={false}>{(r) => <Pair name={r().label} value={r().value} />}</For>
        <For each={d()!.notes} keyed={false}>{(n) => <Said level={n()[0]} text={n()[1]} />}</For>
        <Show when={d()!.subject === 'Recording'}>
          <MeasurePanel />
          <RecordingMore />
          <Hint>{t('detail.hint')}</Hint>
        </Show>
        <Show when={of('Channel')} keyed>{(k: string) => <Channel of={k} />}</Show>
        <Show when={of('Bus') !== null}>
          <Bus of={of('Bus')!} />
        </Show>
        <Show when={of('Item')}>
          {(it) => (
            <>
              <Acts
                of={[
                  { name: t('detail.show_bus'), run: () => void cmd({ Choose: { Bus: (it() as { claim: number }).claim } }) },
                  { name: t('marker.of_item'), run: () => void cmd({ MarkItem: it() }) },
                ]}
              />
              <MeasurePanel />
            </>
          )}
        </Show>
        <Show when={of('Marker') !== null}>
          <Marker of={of('Marker')!} />
        </Show>
        <Show when={d()!.subject === 'Range'}>
          <Range />
        </Show>
      </div>
    </Show>
  );
}

function Channel(p: { of: string }) {
  const k = p.of;
  const lay = () => st()?.layout;
  const c = () => (lay()?.channels ?? []).find((x: { key: string }) => x.key === k);
  return (
    <Show when={c()}>
      <h4>{t('detail.look')}</h4>
      <div class="row">
        <input type="color" class="channel-color" aria-label={t('detail.colour')} value={hexOf(c().color)} onChange={(e) => cmd({ SetChannelColor: { key: k, color: rgbOf(e.currentTarget.value) } })} />
        <input class="grow channel-name" aria-label={t('detail.name')} value={c().label ?? ''} placeholder={k} onChange={(e) => cmd({ RenameChannel: { key: k, name: e.currentTarget.value || null } })} />
        <label>
          <input type="checkbox" class="channel-shown" checked={!c().hidden} onChange={(e) => cmd({ HideChannel: { key: k, hidden: !e.currentTarget.checked } })} />
          {t('ui.shown')}
        </label>
      </div>
      <ChannelFields of={k} />
      <h4>{t('detail.with_channel')}</h4>
      <Acts
        of={[
          c().analog
            ? { name: t('panel.spectrum'), run: () => showPanel('spectrum') }
            : { name: t('panel.periods'), run: () => (void cmd({ Periods: { Line: k } }), showPanel('periods')) },
          { name: t('panel.stats'), run: () => showPanel('stats') },
          { name: t('panel.pattern'), run: () => showPanel('pattern') },
        ]}
      />
      <MeasurePanel />
    </Show>
  );
}

/** How a channel is drawn and read, field by field: its lane's height, the glitch filter or the vertical scale, an
 * analog line's probe, offset and unit, a math line's expression, the threshold that makes a digital line. */
function ChannelFields(p: { of: string }) {
  const k = p.of;
  const lay = () => st()?.layout;
  const c = () => (lay()?.channels ?? []).find((x: { key: string }) => x.key === k);
  const derived = (): Derived[] => lay()?.derived ?? [];
  const made = () => derived().find((x) => x.name === k);
  const def = () => (c()?.analog ? derived().find((x) => x.name === `${k}_d` && x.from === k) : made());
  const math = () => ((lay()?.math ?? []) as { name: string; expr: string }[]).find((m) => m.name === k);
  // a field typed and sent when it is left
  const Field = (f: { cls: string; name: string; tip: string; hint: string; value: string; send: (v: string) => void }) => (
    <label class="field" title={f.tip}>
      <span class="dim">{f.name}</span>
      <input class={f.cls} value={f.value} placeholder={f.hint} onChange={(e) => f.send(e.currentTarget.value)} />
    </label>
  );
  return (
    <div class="fields">
      <label class="field">
        <span class="dim">{t('ui.height')} (px)</span>
        <input class="height" type="number" min={8} max={600} value={c()?.height ?? 22} onChange={(e) => cmd({ SetChannelHeight: { key: k, height: Number(e.currentTarget.value) } })} />
      </label>
      <Show
        when={c()?.analog}
        fallback={<Field cls="glitch" name={t('ui.glitch')} tip={t('ui.glitch_hint')} hint="50ns" value={c()?.glitch_s ? fmtSecs(c().glitch_s) : ''} send={(v) => cmd({ SetGlitchFilter: { key: k, width: v } })} />}
      >
        <Field cls="range" name={t('ui.analog_range')} tip={t('ui.analog_range_hint')} hint={t('ui.analog_range_short')} value={c()?.range ? `${c().range[0]}..${c().range[1]}` : ''} send={(v) => cmd({ SetAnalogRange: { key: k, range: v } })} />
        <div class="field">
          <span />
          <button class="fit" title={t('ui.analog_fit_hint')} onClick={() => cmd({ FitAnalog: { key: k } })}>{t('ui.analog_fit')}</button>
        </div>
        <Field cls="probe" name={t('ui.analog_probe')} tip={t('ui.analog_probe_hint')} hint="×1" value={c()?.probe ? `×${c().probe}` : ''} send={(v) => cmd({ SetAnalogProbe: { key: k, probe: v } })} />
        <Field cls="offset" name={t('ui.analog_offset')} tip={t('ui.analog_offset_hint')} hint="0" value={c()?.offset ? `${c().offset > 0 ? '+' : ''}${c().offset}` : ''} send={(v) => cmd({ SetAnalogOffset: { key: k, offset: v } })} />
        <Field cls="unit" name={t('ui.analog_unit')} tip={t('ui.analog_unit_hint')} hint="V" value={c()?.unit ?? ''} send={(v) => cmd({ SetAnalogUnit: { key: k, unit: v } })} />
      </Show>
      {/* a math line: its expression (empty: let go) */}
      <Show when={math()}>
        <Field cls="math-expr" name={t('ui.math')} tip={t('ui.math_hint')} hint="A0 - A1" value={math()!.expr} send={(v) => cmd({ SetMath: { name: k, expr: v } })} />
      </Show>
      {/* a digital line made by a threshold: from an analog line, or the line made (its analog line said) */}
      <Show when={c()?.analog || made()}>
        <Field
          cls="threshold"
          name={!c()?.analog && made() ? `${t('ui.threshold')} (${made()!.from})` : t('ui.threshold')}
          tip={t('ui.threshold_hint')}
          hint="1.65"
          value={def() ? thresholdText(def()!) : ''}
          send={(v) => cmd({ SetDerived: { name: def()?.name ?? `${k}_d`, from: def()?.from ?? k, threshold: v } })}
        />
      </Show>
    </div>
  );
}

function Bus(p: { of: number }) {
  const act = async (a: 'not' | 'is' | 'bus') => {
    await claimAct(p.of, a);
    // read again with what was said of it: the claims may be others
    if (a !== 'is') void cmd({ Choose: 'Recording' });
  };
  const hidden = () => (st()?.layout?.hidden_claims ?? []).includes(p.of);
  const rows = (): { key: string; label: string; shown: boolean }[] => st()?.claims?.claims?.[p.of]?.rows ?? [];
  return (
    <>
      <h4>{t('detail.with_bus')}</h4>
      <Acts
        of={[
          {
            name: t('detail.in_list'),
            run: () => (void cmd({ ListShow: { list: st()?.lists?.[0]?.id ?? 1, claim: p.of, layer: 0 } }), showPanel('list')),
          },
          { name: t('ui.terminal'), data: { 'data-bus-act': 'term' }, run: () => void claimAct(p.of, 'term') },
          { name: t('results.name_lines'), tip: t('results.name_lines_tip'), run: () => void cmd({ NameByRoles: p.of }) },
          { name: t('ui.as_group'), run: () => void cmd({ GroupClaim: p.of }) },
        ]}
      />
      <label class="row">
        <input type="checkbox" class="on-wave" checked={!hidden()} onChange={(e) => cmd({ HideClaim: { claim: p.of, hidden: !e.currentTarget.checked } })} />
        {t('ui.on_wave')}
      </label>
      {/* its rows on the waveform, a tick each (hidden: kept for this kind of bus) */}
      <Show when={rows().length > 1}>
        <div class="row bus-rows" data-bus-rows>
          <span class="dim">{t('rows.title')}</span>
          <For each={rows()}>
            {(r) => (
              <label class="row">
                <input
                  type="checkbox"
                  data-bus-row={r.key}
                  checked={r.shown}
                  onChange={(e) => {
                    const box = e.currentTarget;
                    const shown = box.checked;
                    void cmd({ HideRow: { claim: p.of, row: r.key, hidden: !shown } }).then((o) => {
                      // (refused: a bus's last row is not hidden; the tick is as the core has it)
                      if (!o?.ok) box.checked = !shown;
                    });
                  }}
                />
                {r.label}
              </label>
            )}
          </For>
        </div>
      </Show>
      <h4>{t('detail.wrong')}</h4>
      <Acts
        of={[
          { name: t('detail.fix'), tip: t('ui.hint_is_tip'), data: { 'data-bus-act': 'is' }, run: () => void act('is') },
          { name: t('detail.not_this'), tip: t('ui.not_this_tip'), data: { 'data-bus-act': 'not' }, run: () => void act('not') },
          { name: t('ui.one_bus'), tip: t('ui.one_bus_tip'), data: { 'data-bus-act': 'bus' }, run: () => void act('bus') },
        ]}
      />
    </>
  );
}

function Marker(p: { of: number }) {
  const m = () => (st()?.markers ?? []).find((x: { id: number }) => x.id === p.of);
  return (
    <Show when={m()}>
      <div class="row">
        <input type="color" aria-label={t('detail.colour')} value={m().color ?? '#f2a63b'} onChange={(e) => cmd({ SetMarkerColor: { id: p.of, color: rgbOf(e.currentTarget.value) } })} />
        <input class="grow" aria-label={t('detail.name')} value={m().name} onChange={(e) => cmd({ RenameMarker: { id: p.of, name: e.currentTarget.value } })} />
      </div>
      <textarea class="fill" rows={2} placeholder={t('ui.note')} aria-label={t('ui.note')} value={m().note} onChange={(e) => cmd({ SetMarkerNote: { id: p.of, note: e.currentTarget.value } })} />
      <label class="row">
        {t('marker.line')}
        <select class="grow" data-marker-line onChange={(e) => cmd({ SetMarkerLine: { id: p.of, line: e.currentTarget.value || null } })}>
          <option value="" selected={!m().line}>{t('marker.every_line')}</option>
          <For each={(st()?.marker_lines ?? []) as [string, string][]}>
            {(l) => <option value={l[0]} selected={m().line === l[0]}>{l[1]}</option>}
          </For>
        </select>
      </label>
      <Acts
        of={[
          { name: t('ui.jump'), run: () => void cmd({ JumpMarker: p.of }) },
          { name: m().zero ? 't = 0 ✓' : 't = 0', tip: t('tb.marker'), run: () => void cmd({ SetTimeBase: m().zero ? 'Start' : { Marker: p.of } }) },
          { name: t('ui.snap_now'), run: () => void cmd({ SnapMarker: { id: p.of, line: null } }) },
          { name: t('ui.remove'), run: () => void cmd({ RemoveMarker: p.of }) },
        ]}
      />
    </Show>
  );
}

function Range() {
  const sel = () => st()?.measure?.selection;
  return (
    <>
      <h4>{t('detail.with_range')}</h4>
      <Acts
        of={[
          ...['view.zoom_range', 'analysis.range', 'export.range', 'range.crop'].map((id) => ({ name: t(id), run: () => void runId(id) })),
          { name: t('ui.span_marker'), run: () => sel() && void cmd({ AddSpanMarker: { t0: sel().t0, t1: sel().t1, name: null } }) },
          // the range between the cursors, its edges counted a line
          {
            name: t('ui.cursors'),
            run: () => sel() && (void cmd({ SetCursor: { which: 'A', t: sel().t0 } }), void cmd({ SetCursor: { which: 'B', t: sel().t1 } })),
          },
          { name: t('ui.clear'), run: () => void cmd('ClearRange') },
        ]}
      />
      <MeasurePanel />
    </>
  );
}
