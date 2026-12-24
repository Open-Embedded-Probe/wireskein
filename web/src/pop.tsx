// What opens under a button: a menu, a list of choices, a group of the ribbon folded. One is open at a time, by its
// id; one opened from inside another has an id that begins with the outer one's and a "/" ("g:lines/f:lines"), so the
// outer stays open under it. Closed by a press elsewhere or Escape.

import { createSignal, onSettled } from 'solid-js';

const [open, setOpen] = createSignal<string | null>(null);
/** The id of the innermost one open. */
export const popOpen = open;
export const setPopOpen = setOpen;
/** Whether the one of this id is open: itself, or one opened from inside it. */
export const popIsOpen = (id: string) => {
  const o = open();
  return o === id || (!!o && o.startsWith(`${id}/`));
};
/** Opened, or (open already, itself the innermost) closed back to the one it is in. */
export function togglePop(id: string) {
  const outer = id.includes('/') ? id.slice(0, id.lastIndexOf('/')) : null;
  setOpen(open() === id ? outer : id);
}
/** The innermost one closed. */
export function closePop() {
  const o = open();
  if (o) setOpen(o.includes('/') ? o.slice(0, o.lastIndexOf('/')) : null);
}

/** What opens under its parent (a `.has-pop` with its id in `data-pop`, which holds the button too): kept inside the
 * window. */
export function Pop(p: { cls: string; width?: number; children: unknown }) {
  let el!: HTMLDivElement;
  onSettled(() => {
    const at = el.parentElement!.getBoundingClientRect();
    // as wide as it wants (measured from the window's left: beside a button at the right it was given the little room
    // there), its left edge at its button's; of a button in the right half, its right edge at its button's
    el.style.left = '4px';
    const w = el.offsetWidth;
    const x = at.left + at.right > window.innerWidth ? at.right - w : at.left;
    el.style.left = `${Math.max(4, Math.min(x, window.innerWidth - w - 4))}px`;
    // under its button; where the window ends too soon below it (a sheet's foot), over it
    const below = window.innerHeight - at.bottom - 10;
    if (below >= 160 || below >= at.top) {
      el.style.top = `${at.bottom + 2}px`;
      el.style.maxHeight = `${Math.max(80, below)}px`;
    } else {
      el.style.bottom = `${window.innerHeight - at.top + 2}px`;
      el.style.maxHeight = `${Math.max(80, at.top - 10)}px`;
    }
    // a press outside every one open closes them all; one inside an outer one closes those opened from inside it
    const away = (e: Event) => {
      const holder = (e.target as HTMLElement).closest?.('.has-pop.open') as HTMLElement | null;
      const id = holder?.dataset.pop;
      if (!holder) setOpen(null);
      else if (id && open() !== id && open()?.startsWith(`${id}/`)) setOpen(id);
    };
    const esc = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || !el.isConnected) return;
      // (the innermost answers: the others are asked after it and find the event taken)
      if (e.defaultPrevented) return;
      e.preventDefault();
      e.stopPropagation();
      const b = el.parentElement?.querySelector('button');
      closePop();
      b?.focus();
    };
    window.addEventListener('pointerdown', away, true);
    window.addEventListener('keydown', esc, true);
    return () => {
      window.removeEventListener('pointerdown', away, true);
      window.removeEventListener('keydown', esc, true);
    };
  });
  return (
    <div ref={el} class={`pop ${p.cls}`} style={{ width: p.width ? `min(${p.width}px, calc(100vw - 8px))` : undefined }}>
      {p.children as never}
    </div>
  );
}
