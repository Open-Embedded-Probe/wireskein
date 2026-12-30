// The messages between the screen's thread and the core worker.

/** A command as serde writes crates/wireskein-view's `Command` ("Fit", {"ZoomAt": {"x": 1, "factor": 2}}). */
export type Cmd = string | Record<string, unknown>;

export interface PointerEv {
  k: 'move' | 'down' | 'up' | 'wheel' | 'leave' | 'dbl' | 'pinch' | 'long';
  x: number;
  y: number;
  b?: number;
  shift?: boolean;
  alt?: boolean;
  /** Ctrl or ⌘ held: a click on a channel's name picks it or lets it go */
  ctrl?: boolean;
  dx?: number;
  dy?: number;
  t?: number;
  /** a pinch's zoom: how much farther apart the two fingers are than at the last one */
  zoom?: number;
}

export interface FrameRequest {
  seq: number;
  charPx: number;
  views: { id: number; w: number; h: number; dt: number }[];
  lists: { id: number; first: number; count: number }[];
  bench?: { zoom: number; frame: number; sweep: boolean }[];
  /** when it was sent (performance.timeOrigin + performance.now(): the same clock in the worker) */
  sent?: number;
}

export type ToCore = { id?: number } & (
  | { t: 'cmd'; cmd: Cmd }
  | { t: 'run'; cmd: string }
  // a text typed into a field of the ribbon (the core makes its command: `Core::typed`)
  | { t: 'typed'; edit: string; text: string }
  // how what was measured fits its room (`Core::fit`: the band's groups, the line of results)
  | { t: 'fit'; asked: unknown }
  | { t: 'together'; names: string[]; bytes: ArrayBuffer; sizes: number[] }
  // every text made longer by so many percent of its length (a screen tried for a language of longer words)
  | { t: 'stretch'; percent: number }
  // the ids of the sessions left open with the page's probes, by unit (usb.ts)
  | { t: 'kept'; kept: Record<string, string> }
  | { t: 'key'; ctrl: boolean; shift: boolean; alt: boolean; key: string }
  | { t: 'open'; name: string; bytes: ArrayBuffer; part?: number; origin?: string }
  | { t: 'runCapture'; capture: number; name: string; bytes: ArrayBuffer; part: number; origin: string }
  | { t: 'reference'; name: string; bytes: ArrayBuffer }
  | { t: 'beside'; name: string; bytes: ArrayBuffer; origin: string }
  | { t: 'laid'; name: string; bytes: ArrayBuffer }
  | { t: 'sets'; laid: unknown[] }
  | { t: 'ptr'; view: number; ev: PointerEv }
  | { t: 'frame'; req: FrameRequest }
  | { t: 'palette'; q: string }
  | { t: 'keys' }
  | { t: 'texts' }
  | { t: 'protocols' }
  // the protocol tables in use, for a run's verification in a worker of its own (runs.ts)
  | { t: 'protocol_tables' }
  | { t: 'draft_templates' }
  | { t: 'draft_text'; path: string; text: string; cursor: number }
  | { t: 'range'; capId: string }
  | { t: 'tabRange'; capId: string }
  | { t: 'captureHandoff' }
  // the captures started in the page so far, whatever tab: the next one here is numbered after them
  | { t: 'captures'; n: number }
  | { t: 'markerFile'; i: number; capId: string }
  // (take: the screen keeps it, so the frames after it tell the state only when it changed from this one)
  | { t: 'state'; take?: boolean }
  | { t: 'periodRows'; first: number; count: number }
  | { t: 'delayRows'; first: number; count: number }
  | { t: 'fresh' }
  | { t: 'terminal'; term: number; first: number; count: number }
  | { t: 'termText'; term: number }
  | { t: 'api'; method: string; path: string; query: string; body?: string; timeout?: number }
  | { t: 'shot'; view?: number; query?: string; w: number; h: number; charPx: number }
);

export interface FrameReply {
  t: 'frame';
  seq: number;
  /** each wave view's shapes and its texts (`frame`: `json` parsed, once, on the screen's side) */
  views: { id: number; inst: Float32Array; json: string; frame?: FrameJson }[];
  /** each list's rows (null: the same as the last answer gave) */
  lists: { id: number; json: string | null }[];
  /** the state when it changed since the last frame */
  state: string | null;
  busy: boolean;
  /** the worker's time on it (`wait`: from sent until the worker took it; `state` and `lists`: of `worker`) */
  ms: { worker: number; wasm: number; wait: number; state: number; lists: number };
  mem: { wasm: number; summaries: number };
  timings: Record<string, number | null>;
}

/** What a command gives back (crates/wireskein-view-wasm core.rs `outcome_json`). */
export interface Outcome {
  ok: boolean;
  error?: string;
  text?: { name: string; mime: string; text: string };
  /** text for the clipboard, and what to say once it is there */
  copy?: { text: string; said: string };
  /** a file to keep (a recording with its markers written in), its bytes with it; `origin`: the URL it was
   * fetched from (served by `wireskein gui`, written back there), null: a download; `overwrite`: written back even
   * when the file changed there since it was fetched (the question's "overwrite anyway": `If-Match: *`) */
  file?: { name: string; mime: string; bytes: ArrayBuffer; origin: string | null; overwrite?: boolean };
  ui?: string;
  bound?: boolean;
  /** the keys bound, changed by an undo or redo (the core's `Keymap`; handed to the other tabs) */
  keymap?: unknown;
  /** a job done, said so (an export kept in the file) */
  notice?: string;
  /** the notice is a rule's (automation's Notify) */
  note?: boolean;
  /** a rule's sound (automation's Sound) */
  sound?: boolean;
  /** the claim of the annotation band a menu was asked over: its index and title */
  claim?: { index: number; title: string } | null;
  menu?: [number, number];
  /** the menu's place on the waveform (the tick and the line under it; null outside the plot) and its entries, made
   * for that place (`Session::wave_menu`): an entry's `cmd` is what choosing it sends, null: nothing to do now */
  at?: { t: number; line: number | null } | null;
  items?: { id: string; label: string; keys: string | null; cmd: unknown }[];
  /** a callout's text to edit in place (a double click on its box): its id, its box in the panel's pixels, its text */
  edit_callout?: { id: number; box: [number, number, number, number]; text: string };
  /** the trigger's mark on a channel's label pressed: where (the panel's pixels), the line, the marks to choose from */
  trigger?: { at: [number, number]; line: string; marks: { label: string; on: boolean; cmd: unknown }[] };
  /** what is under the pointer, in words, where a sign alone stands for it (a label's trigger mark, its eye) */
  tip?: string;
  /** the pointer is over a channel's name: a press chooses it and opens its card */
  press?: boolean;
  /** the pointer is over the compared recording's header, or drags it: it moves along the time */
  across?: boolean;
}

/** A wave panel's frame: its areas and texts (paint.rs). */
export interface Areas {
  w: number;
  h: number;
  plot_l: number;
  /** where a channel's name ends on its label (its marks from there to the plot) */
  label_r: number;
  row_r: number;
  mm_t: number;
  mm_b: number;
  strip_b: number;
  ruler_t: number;
  ruler_b: number;
  sect_t: number;
  sect_b: number;
  lanes_top: number;
}
/** [x, y, text, color, align (+ 9: x from the previous text's right end), font, clip, max width, ground] */
export type Text = [number, number, string, number, number, number, number, number, number | null];
export interface FrameJson {
  areas: Areas;
  texts: Text[];
  open: boolean;
  scroll?: number;
  height?: number;
  moving?: boolean;
  /** what of the lanes is out of sight, in words, and where the view is among them (the core's `LanesMore`) */
  more?: LanesMore;
  /** the height the lanes are shown in (`ScrollLanes`'s `room`) */
  room?: number;
  /** where the readings took their bits, as drawn: each clock's marks (the first one's x and the lane's middle on
   * the canvas, what it says under the pointer; the core's `reads`) */
  reads?: { claim: number; rise: boolean; n: number; x: number | null; y: number; said: string | null }[];
  /** what was read there, as drawn: each data line's bits in view, the first one's place on the canvas and what it
   * says under the pointer (the core's `reads::bits_in`) */
  bits?: { claim: number; line: string; bits: string; x: number | null; y: number; said: string | null }[];
  /** where the card of the channels chosen stands: where the plot begins, the top of the first one's lane and its
   * height, on the canvas (null: no card open, or its lane is not this view's) */
  card?: [number, number, number] | null;
}

export interface LanesMore {
  above: number;
  below: number;
  above_text: string;
  below_text: string;
  above_short: string;
  below_short: string;
  above_said: string;
  below_said: string;
  page: number;
  thumb: [number, number] | null;
}
