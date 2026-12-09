// Whether the screen is used by touch, kept on the root element as `data-touch` (style.css makes the panels' widgets
// a finger's size there: buttons, fields, check boxes, tabs, menus, a mask's corners). At the start: whether the
// device's main pointer is coarse (a phone, a tablet). Then the pointer last used: the fingers lifted (a moment after
// the last: the widgets do not move under a tap or a press on its way), a mouse moved (at once: it is aimed after).
// A pen is a fine pointer. The windows of the panels popped out follow the main one (`watchTouch`).

let touching = typeof matchMedia === 'function' && matchMedia('(pointer: coarse)').matches;
const windows = new Set<Window>();
let timer: ReturnType<typeof setTimeout> | undefined;
/** The fingers down now (by pointer id). */
const down = new Set<number>();

/** The delay after a finger is lifted before the widgets grow (its tap's click is done by then). */
export const TOUCH_DELAY_MS = 400;

function apply() {
  for (const w of windows) {
    const root = w.document?.documentElement;
    if (!root) continue;
    if (touching) root.dataset.touch = '';
    else delete root.dataset.touch;
  }
}

function set(on: boolean) {
  clearTimeout(timer);
  if (on === touching) return;
  touching = on;
  apply();
}

/** Whether the widgets are a finger's size now. */
export const isTouch = () => touching;

/** A window followed (the main one at the start, each popped-out one when it opens). */
export function watchTouch(w: Window) {
  if (windows.has(w)) return;
  windows.add(w);
  apply();
  // not while a finger is down: the widgets moving under a press (a long one, a drag) would let it go
  w.addEventListener('pointerdown', (e) => {
    if (e.pointerType !== 'touch') return;
    down.add(e.pointerId);
    clearTimeout(timer);
  }, { capture: true, passive: true });
  const up = (e: PointerEvent) => {
    if (e.pointerType !== 'touch') return;
    down.delete(e.pointerId);
    clearTimeout(timer);
    if (down.size === 0) timer = setTimeout(() => set(true), TOUCH_DELAY_MS);
  };
  w.addEventListener('pointerup', up, { capture: true, passive: true });
  w.addEventListener('pointercancel', up, { capture: true, passive: true });
  w.addEventListener('pointermove', (e) => {
    if (e.pointerType === 'mouse' && (e.movementX || e.movementY)) set(false);
  }, { capture: true, passive: true });
  w.addEventListener('pagehide', () => windows.delete(w));
}
