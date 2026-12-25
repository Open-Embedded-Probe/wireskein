// The engine worker: analyze and decode of the recording open (the same wasm as the core worker's, its `WebEngine`),
// apart from the session so the frames go on while they run. It gets the recording's bytes once and each job's
// request; it answers with the job's document (JSON), which the core worker reads into the session.

import init, { WebEngine } from './wasm-pkg/wireskein_view_wasm.js';
import { startWasm, takeWasm } from './wasm';

const post = (m: unknown) => (self as unknown as Worker).postMessage(m);
let memory: WebAssembly.Memory | null = null;
// (from the module the core worker sends first)
const ready = startWasm(init).then((w) => {
  memory = w.memory;
  // (the core worker sends the jobs from now on)
  post({ up: true });
  return new WebEngine();
});

self.onmessage = async (e: MessageEvent) => {
  if (takeWasm(e.data)) return;
  const eng = await ready;
  const m = e.data as { t: 'bytes'; name: string; bytes: ArrayBuffer } | { t: 'run'; id: number; part: number; request: string };
  if (m.t === 'bytes') eng.set_bytes(m.name, new Uint8Array(m.bytes));
  else {
    const t0 = performance.now();
    const result = eng.run(m.part, m.request);
    post({ id: m.id, result, ms: performance.now() - t0, mem: memory?.buffer.byteLength ?? 0 });
  }
};
