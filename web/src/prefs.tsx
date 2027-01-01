// The settings, over the rest of the screen (Ctrl+, or the foot of the bar on the left), as the desktop app's
// prefs.rs: their pages at the left with a field to find one, one column at the right, each done at once. The pages
// that mean nothing in a browser (the sigrok-cli programs, the automation API's port, the file types) are left out.

import { For, Show, createEffect, createSignal, onSettled } from 'solid-js';
import { browserNotices, openSynth, setBrowserNotices, st, t } from './core';
import { setAutoReload } from './files';
import { gpuUsed } from './gpu';
import { Hint, Item, holds } from './look';
import { DefinitionsPanel, KeysPanel, PerfPanel, binding } from './panels';
import { paletteOpen } from './menu';
import { PAGES, change, dev, fixed, resetScreen, setDev, setFixed, setLang, setTheme, shell, theme, type Page, type Theme } from './screen';

const PAGE_NAME: Record<Page, string> = { general: 'settings.general', analysis: 'settings.analysis', keys: 'settings.keys', dev: 'settings.dev', about: 'settings.about' };
/** The words a page is found by beside its rows' own. */
const WORDS: Partial<Record<Page, string[]>> = {
  analysis: ['ui.definitions', 'web.definitions', 'ui.drafts'],
  keys: ['ui.keys_hint', 'ui.command', 'ui.key'],
};
interface Row {
  name: string;
  tip?: string;
  control: () => unknown;
}
const Check = (p: { name: string; on: boolean; set: (on: boolean) => void }) => <input type="checkbox" aria-label={p.name} checked={p.on} onChange={(e) => p.set(e.currentTarget.checked)} />;

/** An address of Help's (the core's `links`), as a row of "About this app". */
const link = (key: string): Row => ({
  name: key,
  control: () => {
    const url = () => (st()?.help ?? []).find((l: { key: string; url: string }) => l.key === key)?.url;
    return <a href={url()} title={`${t('help.tip')} ${url()}`} target="_blank" rel="noopener">{t('ui.open')}</a>;
  },
});

const ROWS: Partial<Record<Page, Row[]>> = {
  general: [
    {
      name: 'settings.lang',
      control: () => (
        <select ref={holds(() => st()?.lang)} data-lang aria-label={t('settings.lang')} value={st()?.lang} onChange={(e) => void setLang(e.currentTarget.value)}>
          <For each={(st()?.langs ?? []) as { code: string; name: string }[]}>{(l) => <option value={l.code}>{l.name}</option>}</For>
        </select>
      ),
    },
    {
      name: 'settings.theme',
      control: () => (
        <select data-theme-choice aria-label={t('settings.theme')} value={theme()} onChange={(e) => setTheme(e.currentTarget.value as Theme)}>
          <option value="system">{t('settings.theme_os')}</option>
          <option value="dark">{t('settings.theme_dark')}</option>
          <option value="light">{t('settings.theme_light')}</option>
        </select>
      ),
    },
    { name: 'settings.reload', tip: 'settings.reload_tip', control: () => <Check name={t('settings.reload')} on={!!st()?.auto_reload} set={(on) => void setAutoReload(on)} /> },
    { name: 'settings.notices', tip: 'settings.notices_tip', control: () => <Check name={t('settings.notices')} on={browserNotices() === 'on'} set={(on) => void setBrowserNotices(on)} /> },
    { name: 'arrange.fixed', tip: 'arrange.fixed_tip', control: () => <Check name={t('arrange.fixed')} on={fixed()} set={(on) => setFixed(on)} /> },
    { name: 'arrange.reset', control: () => <button data-reset onClick={() => void resetScreen()}>{t('arrange.reset_short')}</button> },
  ],
  dev: [
    { name: 'settings.dev_on', tip: 'settings.dev_on_tip', control: () => <Check name={t('settings.dev_on')} on={dev()} set={setDev} /> },
    {
      name: 'settings.synth',
      tip: 'settings.synth_tip',
      control: () => (
        <For each={['1e6', '1e7', '1e8', '1e9']}>
          {(n) => <button data-synth={n} onClick={() => (change((s) => (s.settings = null)), void openSynth(Number(n)))}>{n}</button>}
        </For>
      ),
    },
  ],
  about: [
    { name: 'settings.version', control: () => <span class="dim">WireSkein {st()?.version}</span> },
    { name: 'settings.license', control: () => <span class="dim">{st()?.license}</span> },
    { name: 'settings.kept_in', control: () => <span class="dim">{t('web.kept_in')}</span> },
    { name: 'settings.gpu', control: () => <span class="dim">{gpuUsed || '–'}</span> },
    ...['help.start', 'help.app', 'help.samples', 'help.docs', 'help.report'].map(link),
  ],
};

/** The settings' screen. */
export function Settings() {
  const page = () => shell().settings ?? 'general';
  const [find, setFind] = createSignal('');
  const q = () => find().trim().toLowerCase();
  const says = (k: string | undefined, w: string) => !!k && t(k).toLowerCase().includes(w);
  const rowsFor = (p: Page, w: string) => (ROWS[p] ?? []).filter((r) => !w || says(r.name, w) || says(r.tip, w));
  // a page found by its own name or words: all of it; else its rows with the words
  const whole = (p: Page) => says(PAGE_NAME[p], q()) || (WORDS[p] ?? []).some((k) => says(k, q()));
  const found = () => PAGES.filter((p) => whole(p) || rowsFor(p, q()).length);
  let box!: HTMLDivElement;
  const close = () => change((s) => (s.settings = null));
  onSettled(() => {
    const esc = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || e.isComposing || binding() || paletteOpen() || st()?.confirm || document.querySelector('.has-pop.open')) return;
      e.preventDefault();
      e.stopPropagation();
      close();
    };
    window.addEventListener('keydown', esc, true);
    return () => window.removeEventListener('keydown', esc, true);
  });
  createEffect(page, () => {
    if (box) box.scrollTop = 0;
  });
  return (
    <div class="settings" data-settings={page()}>
      <nav>
        <input class="fill" placeholder={t('settings.search')} aria-label={t('settings.search')} value={find()} onInput={(e) => setFind(e.currentTarget.value)} />
        <div class="pages">
          <For each={PAGES}>
            {(p) => (
              <Item
                data={{ 'data-page': p }}
                on={!q() && page() === p}
                name={t(PAGE_NAME[p])}
                onClick={() => {
                  setFind('');
                  change((s) => (s.settings = p));
                }}
              />
            )}
          </For>
        </div>
      </nav>
      <div class="prefs" ref={box}>
        <div class="column">
          <div class="row">
            <h2 class="grow">{t(q() ? 'settings.title' : PAGE_NAME[page()])}</h2>
            <button data-settings-close title="Esc" onClick={close}>{t('settings.close')}</button>
          </div>
          <Show when={q()} fallback={<Show when={page()} keyed>{(p: Page) => <PageBody of={p} rows={ROWS[p] ?? []} whole />}</Show>}>
            <Show when={!found().length}>
              <Hint>{t('settings.nothing')}</Hint>
            </Show>
            <For each={found()}>
              {(p) => (
                <>
                  <h4>{t(PAGE_NAME[p])}</h4>
                  <PageBody of={p} rows={whole(p) ? (ROWS[p] ?? []) : rowsFor(p, q())} whole={whole(p)} />
                </>
              )}
            </For>
          </Show>
        </div>
      </div>
    </div>
  );
}

function PageBody(p: { of: Page; rows: Row[]; whole: boolean }) {
  return (
    <>
      <For each={p.rows}>
        {(r) => (
          <div class="pref">
            <div class="what">
              {t(r.name)}
              <Show when={r.tip}>
                <div class="dim small">{t(r.tip!)}</div>
              </Show>
            </div>
            <div class="control">{r.control() as never}</div>
          </div>
        )}
      </For>
      <Show when={p.whole}>
        {p.of === 'analysis' && <DefinitionsPanel />}
        {p.of === 'keys' && <KeysPanel />}
        {p.of === 'dev' && (
          <>
            <h4>{t('panel.perf')}</h4>
            <PerfPanel />
          </>
        )}
      </Show>
    </>
  );
}
