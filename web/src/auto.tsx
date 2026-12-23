// The automation panel (crates/wireskein-view automation.rs, as the desktop app's): the rules as a table (on / off,
// the event, the condition, the actions, how many times each acted and when last, its last log entry), a form to add
// one or put one in place of another, the rules as a file. The core decides and acts (`automate`, called by the
// core's worker with the events). The rules are kept in this browser's storage and given to every new tab.

import { For, Show, createEffect, createSignal } from 'solid-js';
import { browserNotices, cmd, setBrowserNotices, shareWithNewTabs, st, t } from './core';

/** A rule as the core keeps it. */
export interface Rule {
  name: string;
  on: string;
  at_least: number | null;
  every: number | null;
  times: number | null;
  when?: string | null;
  then: Action[];
  enabled: boolean;
}
type Action = { command: string } | { save: string } | { notify: string } | { run: { program: string; args: string[]; timeout: number } } | 'mark' | 'sound';

const KEY = 'wireskein.auto_rules';

function load(): Rule[] {
  try {
    const v = JSON.parse(localStorage.getItem(KEY) ?? '[]');
    return Array.isArray(v) ? v : [];
  } catch {
    return [];
  }
}

/** Whether the rules kept were given to the core (until then, the core's empty ones are not kept over them). */
let restored = false;

/** The rules kept in this browser given to the core (at the start) and to the tabs made after. */
export async function restoreRules() {
  const rules = load();
  if (rules.length) {
    const c = { Auto: { SetRules: rules } };
    shareWithNewTabs('Auto', c);
    await cmd(c);
  }
  restored = true;
}

/** The rules of the tab in front kept when they change (added, turned on or off, off by their times). */
export function keepRules() {
  createEffect(
    () => JSON.stringify((st()?.tools?.auto?.rules ?? null)?.map((r: { rule: Rule }) => r.rule) ?? null),
    (text) => {
      if (text === 'null' || !restored) return;
      try {
        if (text === (localStorage.getItem(KEY) ?? '[]')) return;
        if (text === '[]') localStorage.removeItem(KEY);
        else localStorage.setItem(KEY, text);
      } catch {
        // no storage here: they last while the page is open
      }
      shareWithNewTabs('Auto', { Auto: { SetRules: JSON.parse(text) } });
    },
  );
}

const num = (s: string) => {
  const x = s.trim();
  if (!x) return null;
  const n = Number(x);
  return Number.isInteger(n) && n >= 1 ? n : NaN;
};

export function AutoPanel() {
  const a = () => st()?.tools?.auto;
  const [name, setName] = createSignal('');
  const [on, setOn] = createSignal('mask_fail');
  const [atLeast, setAtLeast] = createSignal('');
  const [every, setEvery] = createSignal('');
  const [times, setTimes] = createSignal('');
  const [when, setWhen] = createSignal('');
  const [then, setThen] = createSignal<Action[]>([]);
  const [kind, setKind] = createSignal('mark');
  const [command, setCommand] = createSignal('marker.save');
  const [notice, setNotice] = createSignal('{event}: {count}');
  const [editing, setEditing] = createSignal<number | null>(null);
  const [said, setSaid] = createSignal('');
  const label = (x: Action) => {
    if (x === 'mark') return t('auto.act_mark');
    if (x === 'sound') return t('auto.act_sound');
    if ('save' in x) return `${t('auto.act_save')} ${x.save}`;
    if ('notify' in x) return `${t('auto.act_notify')} ${x.notify}`;
    if ('run' in x) return `${t('auto.act_run')} ${x.run.program}`;
    return a()?.commands.find((c: { id: string }) => c.id === x.command)?.label ?? x.command;
  };
  const clear = () => {
    setName('');
    setAtLeast('');
    setEvery('');
    setTimes('');
    setWhen('');
    setThen([]);
    setEditing(null);
  };
  const edit = (i: number, r: Rule) => {
    setName(r.name);
    setOn(r.on);
    setAtLeast(r.at_least?.toString() ?? '');
    setEvery(r.every?.toString() ?? '');
    setTimes(r.times?.toString() ?? '');
    setWhen(r.when ?? '');
    setThen(r.then);
    setEditing(i);
  };
  const addAction = () =>
    setThen([...then(), kind() === 'mark' ? 'mark' : kind() === 'sound' ? 'sound' : kind() === 'notify' ? { notify: notice() } : { command: command() }]);
  const submit = async () => {
    const n = [num(atLeast()), num(every()), num(times())];
    if (n.some((x) => Number.isNaN(x))) return setSaid(t('auto.bad_number'));
    const w = when().trim();
    const rule: Rule = { name: name().trim(), on: on(), at_least: n[0], every: n[1], times: n[2], when: w || null, then: then(), enabled: true };
    const i = editing();
    const o = await cmd({ Auto: i === null ? { Add: rule } : { Replace: { index: i, rule } } });
    if (o.ok) {
      clear();
      setSaid('');
    } else setSaid(o.error ?? '');
  };
  const pickFile = () => {
    const el = document.createElement('input');
    el.type = 'file';
    el.accept = '.json,application/json';
    el.onchange = async () => {
      const f = el.files?.[0];
      if (f) void cmd({ Auto: { Import: await f.text() } });
    };
    el.click();
  };
  const ago = (s: number) => `${Math.max(0, Math.round(Date.now() / 1e3 - s))} ${t('auto.ago')}`;
  return (
    <div class="auto">
      <p class="dim small">{t('auto.hint')}</p>
      <Show when={(a()?.rules ?? []).length} fallback={<p class="dim">{t('auto.none')}</p>}>
        <table class="grid">
          <tbody>
            <For each={a()?.rules ?? []}>
              {(x: { rule: Rule; texts: { event: string; when: string; then: string }; state: { fired: number; last: number | null; log: { ok: boolean; text: string }[] } }, i) => (
                <tr data-rule={i()}>
                  <td>
                    <label>
                      <input type="checkbox" data-rule-on={i()} checked={x.rule.enabled} onChange={(e) => cmd({ Auto: { Enable: { index: i(), on: e.currentTarget.checked } } })} />{' '}
                      {x.rule.name || `#${i() + 1}`}
                    </label>
                  </td>
                  <td>
                    {x.texts.event}
                    <Show when={x.texts.when}>
                      <div class="dim small">{x.texts.when}</div>
                    </Show>
                  </td>
                  <td>{x.texts.then}</td>
                  <td data-rule-fired={i()}>
                    {t('auto.fired')} {x.state.fired}
                    {x.rule.times ? `/${x.rule.times}` : ''}
                    <Show when={x.state.last !== null}>
                      <div class="dim small">
                        {t('auto.last')} {ago(x.state.last!)}
                      </div>
                    </Show>
                    <Show when={x.state.log.length}>
                      <div class={['small', x.state.log[x.state.log.length - 1].ok ? 'dim' : 'fail']} data-rule-log={i()}>
                        {x.state.log[x.state.log.length - 1].text}
                      </div>
                    </Show>
                  </td>
                  <td>
                    <button data-rule-edit={i()} onClick={() => edit(i(), x.rule)}>{t('auto.edit')}</button>
                    <button data-rule-remove={i()} title={x.rule.name} onClick={() => cmd({ Auto: { Remove: i() } })}>×</button>
                  </td>
                </tr>
              )}
            </For>
          </tbody>
        </table>
      </Show>
      <hr />
      <table class="kv">
        <tbody>
          <tr>
            <td>{t('auto.name')}</td>
            <td>
              <input data-auto-name value={name()} onInput={(e) => setName(e.currentTarget.value)} />
            </td>
          </tr>
          <tr>
            <td>{t('auto.event')}</td>
            <td>
              <select data-auto-event value={on()} onChange={(e) => setOn(e.currentTarget.value)}>
                <For each={a()?.events ?? []}>{(e: { key: string; label: string }) => <option value={e.key} selected={e.key === on()}>{e.label}</option>}</For>
              </select>
            </td>
          </tr>
          <tr>
            <td>{t('auto.at_least')}</td>
            <td>
              <input class="num" data-auto-at-least value={atLeast()} onInput={(e) => setAtLeast(e.currentTarget.value)} />
            </td>
          </tr>
          <tr>
            <td>{t('auto.every')}</td>
            <td>
              <input class="num" data-auto-every value={every()} onInput={(e) => setEvery(e.currentTarget.value)} />
            </td>
          </tr>
          <tr>
            <td>{t('auto.times')}</td>
            <td>
              <input class="num" data-auto-times value={times()} onInput={(e) => setTimes(e.currentTarget.value)} />
            </td>
          </tr>
          <tr>
            <td>{t('auto.when')}</td>
            <td>
              <input data-auto-when value={when()} placeholder={t('auto.when_hint')} title={t('auto.when_hint')} onInput={(e) => setWhen(e.currentTarget.value)} />
            </td>
          </tr>
          <tr>
            <td>{t('auto.actions')}</td>
            <td>
              <For each={then()}>
                {(x, i) => (
                  <div data-auto-action={i()}>
                    {i() + 1}. {label(x)}{' '}
                    <button onClick={() => setThen(then().filter((_, k) => k !== i()))}>×</button>
                  </div>
                )}
              </For>
              <div class="row wrap">
                <select data-auto-kind value={kind()} onChange={(e) => setKind(e.currentTarget.value)}>
                  <option value="mark">{t('auto.act_mark')}</option>
                  <option value="command">{t('auto.act_command')}</option>
                  <option value="notify">{t('auto.act_notify')}</option>
                  <option value="sound">{t('auto.act_sound')}</option>
                </select>
                <Show when={kind() === 'notify'}>
                  <input data-auto-notice value={notice()} onInput={(e) => setNotice(e.currentTarget.value)} />
                </Show>
                <Show when={kind() === 'command'}>
                  <select data-auto-command value={command()} onChange={(e) => setCommand(e.currentTarget.value)}>
                    <For each={a()?.commands ?? []}>{(c: { id: string; label: string }) => <option value={c.id} selected={c.id === command()}>{c.label}</option>}</For>
                  </select>
                </Show>
                <button data-auto-add-action onClick={addAction}>{t('auto.add_action')}</button>
              </div>
            </td>
          </tr>
        </tbody>
      </table>
      <div class="row wrap">
        <button class="primary" data-auto-submit onClick={() => void submit()}>{t(editing() === null ? 'auto.add' : 'auto.replace')}</button>
        <Show when={editing() !== null}>
          <button onClick={clear}>{t('auto.cancel')}</button>
        </Show>
        <Show when={said()}>
          <span class="fail small" data-auto-said>{said()}</span>
        </Show>
      </div>
      <hr />
      {/* the rules' notices shown by the browser too (asked for once); kept in this browser */}
      <div class="row wrap">
        <label>
          <input type="checkbox" data-auto-browser checked={browserNotices() === 'on'} disabled={!('Notification' in window)} onChange={(e) => void setBrowserNotices(e.currentTarget.checked)} />{' '}
          {t('auto.browser_notices')}
        </label>
        <Show when={browserNotices() === 'denied'}>
          <span class="fail small" data-auto-browser-denied>{t('auto.browser_denied')}</span>
        </Show>
      </div>
      <hr />
      <div class="row wrap">
        <Show when={(a()?.rules ?? []).length}>
          <button data-auto-export onClick={() => cmd({ Auto: 'Export' })}>{t('auto.export')}</button>
        </Show>
        <button data-auto-import onClick={pickFile}>{t('auto.import')}</button>
        <Show when={(a()?.rules ?? []).some((r: { state: { log: unknown[] } }) => r.state.log.length)}>
          <button onClick={() => cmd({ Auto: 'ClearLog' })}>{t('auto.clear_log')}</button>
        </Show>
      </div>
    </div>
  );
}
