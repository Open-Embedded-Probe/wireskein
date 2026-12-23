// A context menu at a point, and the command palette (the core's: fuzzy over the commands' names in either
// language, `Session::palette`).

import { For, Show, createEffect, createSignal, onCleanup } from 'solid-js';
import { render } from '@solidjs/web';
import { palette, runId, t } from './core';

export interface MenuItem {
  label: string;
  run: () => void;
  /** what it is (a catalogue id): `data-item` on its button */
  id?: string;
  /** nothing to do here now */
  off?: boolean;
}

let closeMenu: (() => void) | null = null;

export function showMenu(x: number, y: number, items: MenuItem[]) {
  closeMenu?.();
  const el = document.createElement('div');
  el.className = 'menu';
  el.style.left = `${x}px`;
  el.style.top = `${y}px`;
  document.body.appendChild(el);
  const dispose = render(
    () => (
      <For each={items}>
        {(it) => (
          <button
            data-item={it.id}
            disabled={it.off}
            onClick={() => {
              close();
              it.run();
            }}
          >
            {it.label}
          </button>
        )}
      </For>
    ),
    el,
  );
  const r = el.getBoundingClientRect();
  if (r.right > window.innerWidth) el.style.left = `${Math.max(0, window.innerWidth - r.width - 4)}px`;
  if (r.bottom > window.innerHeight) el.style.top = `${Math.max(0, window.innerHeight - r.height - 4)}px`;
  const away = (e: Event) => {
    if (!el.contains(e.target as Node)) close();
  };
  const esc = (e: KeyboardEvent) => e.key === 'Escape' && close();
  setTimeout(() => {
    window.addEventListener('pointerdown', away, true);
    window.addEventListener('keydown', esc, true);
  });
  function close() {
    window.removeEventListener('pointerdown', away, true);
    window.removeEventListener('keydown', esc, true);
    dispose();
    el.remove();
    closeMenu = null;
  }
  closeMenu = close;
}

export const [paletteOpen, setPaletteOpen] = createSignal(false);

export function Palette() {
  const [q, setQ] = createSignal('');
  const [items, setItems] = createSignal<{ id: string; label: string; keys: string[] }[]>([]);
  const [cur, setCur] = createSignal(0);
  let input!: HTMLInputElement;
  createEffect(
    () => [q(), paletteOpen()] as const,
    ([query, open]) => {
      if (!open) return;
      palette(query).then((xs) => {
        setItems(xs);
        setCur(0);
      });
    },
  );
  createEffect(paletteOpen, (open) => {
    if (open) {
      setQ('');
      queueMicrotask(() => input?.focus());
    }
  });
  const pick = (id: string) => {
    setPaletteOpen(false);
    runId(id);
  };
  const key = (e: KeyboardEvent) => {
    if (e.isComposing) return;
    if (e.key === 'Escape') setPaletteOpen(false);
    else if (e.key === 'ArrowDown') setCur((c) => Math.min(c + 1, items().length - 1));
    else if (e.key === 'ArrowUp') setCur((c) => Math.max(c - 1, 0));
    else if (e.key === 'Enter') {
      const it = items()[cur()];
      if (it) pick(it.id);
    } else return;
    e.preventDefault();
    e.stopPropagation();
  };
  const away = (e: PointerEvent) => {
    if (!(e.target as HTMLElement).closest('.palette')) setPaletteOpen(false);
  };
  window.addEventListener('pointerdown', away, true);
  onCleanup(() => window.removeEventListener('pointerdown', away, true));
  return (
    <Show when={paletteOpen()}>
      <div class="palette">
        <input ref={input} placeholder={t('ui.palette_hint')} value={q()} onInput={(e) => setQ(e.currentTarget.value)} onKeyDown={key} />
        <div class="items">
          <For each={items().slice(0, 40)}>
            {(it, i) => (
              <button class={{ cur: i() === cur() }} onClick={() => pick(it.id)} onPointerEnter={() => setCur(i())}>
                <span>{it.label}</span>
                <span class="keys">{it.keys.join(' ')}</span>
              </button>
            )}
          </For>
        </div>
      </div>
    </Show>
  );
}
