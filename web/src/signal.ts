// A signal whose reads give back at once what was last written to it, as Solid 1's did. Solid 2 shows a write only
// when its batch is flushed (the next microtask), but this screen's code reads back what it has just written all
// along (a list's length set from the rows that came, then its scroll worked out from it; a tab brought to the front,
// then the tabs listed). Reads in JSX, memos and effects still track the signal and run again once the write lands.
// Only the signals read back so are made with it (the state, the tabs, the lists' and the terminal's rows); the
// others are Solid 2's own `createSignal`.

import { createSignal } from 'solid-js';

export type Setter<T> = (v: T | ((prev: T) => T)) => T;

export function signal<T>(value: T): [() => T, Setter<T>] {
  let now = value;
  // (a function stored as a value, not taken for a derived signal or an update)
  const [read, write] = createSignal<{ v: T }>({ v: value });
  const get = () => (read(), now);
  const set: Setter<T> = (v) => {
    const next = typeof v === 'function' ? (v as (prev: T) => T)(now) : v;
    if (!Object.is(next, now)) {
      now = next;
      write({ v: next });
    }
    return next;
  };
  return [get, set];
}
