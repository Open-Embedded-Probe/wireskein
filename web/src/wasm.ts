// The wasm in a worker: its maker (the page for a tab's core worker, the core worker for its engines and summary
// workers) compiles it once and sends the module first (`{t: 'wasm', module}`), so that each worker starts it at
// once instead of fetching and compiling the 6 MB again (a tab started 5 to 6 of them, each a request that could
// fail); a worker sent none (null) fetches it itself. Each try that fails is tried again a moment later, up to three
// times, and said in the console.

type Init<T> = (x?: { module_or_path: WebAssembly.Module }) => Promise<T>;

let give: (m: WebAssembly.Module | null) => void = () => {};
const given = new Promise<WebAssembly.Module | null>((r) => (give = r));

/** Whether message `m` is the module from this worker's maker (taken: not the worker's own message). */
export function takeWasm(m: unknown): boolean {
  if (!m || typeof m !== 'object' || (m as { t?: unknown }).t !== 'wasm') return false;
  give((m as { module?: WebAssembly.Module | null }).module ?? null);
  return true;
}

/** The module this worker was sent, once it is. */
export const wasmModule = (): Promise<WebAssembly.Module | null> => given;

/** The wasm started: from the module sent (else fetched here), up to three tries a moment apart. */
export async function startWasm<T>(init: Init<T>): Promise<T> {
  // (a browser without JavaScript Promise Integration: the module's imports that would suspend are given as they are;
  // nothing calls them there, `usbReach`)
  const w = WebAssembly as unknown as { Suspending?: unknown };
  w.Suspending ??= class {
    constructor(f: object) {
      return f;
    }
  };
  const m = await given;
  let last: unknown = null;
  for (let k = 0; k < 3; k++) {
    try {
      return await init(m && k === 0 ? { module_or_path: m } : undefined);
    } catch (e) {
      last = e;
      console.warn(`wasm: try ${k + 1} of 3 failed: ${e}`);
      await new Promise((r) => setTimeout(r, 300 * (k + 1)));
    }
  }
  console.error(`wasm: not started: ${last}`);
  throw last;
}

/** A worker just made sent the module first (its maker's, as it was sent; the worker made where it is, as
 * `new Worker(new URL(...), ...)`, for the bundler to find). */
export function sendWasm(w: Worker, module: WebAssembly.Module | null): Worker {
  w.postMessage({ t: 'wasm', module });
  return w;
}

/** On the page: the module compiled once for every tab's worker (fetched up to three times, a moment apart, when the
 * fetch fails); null when it cannot be (each worker then fetches it itself). */
export async function compileOnce(url: string): Promise<WebAssembly.Module | null> {
  for (let k = 0; k < 3; k++) {
    try {
      const r = await fetch(url);
      if (!r.ok) throw new Error(`${url}: ${r.status}`);
      return await WebAssembly.compile(await r.arrayBuffer());
    } catch (e) {
      console.warn(`wasm: fetch ${k + 1} of 3 failed: ${e}`);
      await new Promise((r) => setTimeout(r, 300 * (k + 1)));
    }
  }
  return null;
}
