// A test run verified in the page, in a worker of its own (the same wasm as the core worker's, its `verify_run`): the
// run's files come once, as the browser holds them (each read when a check needs it), and the report goes back when
// every expected section is judged, how far it is told meanwhile.

import init, { verify_run } from './wasm-pkg/wireskein_view_wasm.js';
import { startWasm, takeWasm } from './wasm';

const post = (m: unknown) => (self as unknown as Worker).postMessage(m);
const ready = startWasm(init);

self.onmessage = async (e: MessageEvent) => {
  if (takeWasm(e.data)) return;
  const { dir, files, tables } = e.data as { dir: string; files: Map<string, File>; tables: string };
  try {
    await ready;
    const reader = new FileReaderSync();
    const read = (name: string) => {
      const f = files.get(name);
      if (!f) throw new Error(`${name}: no such file in the folder`);
      return new Uint8Array(reader.readAsArrayBuffer(f));
    };
    const step = (phase: string, done: number, total: number) => {
      post({ phase, done, total });
      return true;
    };
    post({ report: JSON.parse(verify_run(dir, { read, step }, tables)) });
  } catch (x) {
    post({ report: { error: String(x) } });
  }
};
