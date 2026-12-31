// An OEP probe by the page's WebUSB, in the core's worker: what crates/wireskein-view-wasm/src/usb.rs calls
// (`globalThis.wskUsb`), the rest of the client being the Rust one (wireskein-oep). The user gives the page a probe in
// the window (`capture.ts`: the browser's own list opens only there, on a press); the worker then finds it among the
// page's devices, opens its vendor bulk interface (class 0xFF, subclass 0x4F, protocol 0x45) and keeps many IN
// transfers queued, so a stream is taken while the core draws.
//
// The Rust client is written as if it waited; a call of it that waits on a promise here is suspended whole (JavaScript
// Promise Integration, `WebAssembly.Suspending`), so this needs a browser with both (`usbReach`).

import { usb_came, usb_ended, usb_room } from './wasm-pkg/wireskein_view_wasm.js';

interface Endpoint {
  endpointNumber: number;
  direction: 'in' | 'out';
  type: string;
  packetSize: number;
}
interface Alternate {
  alternateSetting: number;
  interfaceClass: number;
  interfaceSubclass: number;
  interfaceProtocol: number;
  endpoints: Endpoint[];
}
interface UsbDevice {
  vendorId: number;
  productId: number;
  serialNumber?: string | null;
  productName?: string | null;
  opened: boolean;
  configuration: { interfaces: { interfaceNumber: number; alternates: Alternate[] }[] } | null;
  configurations: { configurationValue: number; interfaces: { interfaceNumber: number; alternates: Alternate[] }[] }[];
  open(): Promise<void>;
  close(): Promise<void>;
  selectConfiguration(n: number): Promise<void>;
  claimInterface(n: number): Promise<void>;
  releaseInterface(n: number): Promise<void>;
  selectAlternateInterface(n: number, a: number): Promise<void>;
  clearHalt(d: 'in' | 'out', n: number): Promise<void>;
  transferIn(n: number, len: number): Promise<{ status: string; data?: DataView }>;
  transferOut(n: number, b: Uint8Array): Promise<{ status: string }>;
}
interface Usb extends EventTarget {
  getDevices(): Promise<UsbDevice[]>;
}
const usb = () => (navigator as unknown as { usb?: Usb }).usb;

const VENDOR = [0xff, 0x4f, 0x45];

/** The device's OEP vendor interface with its bulk pair, null when it has none. */
function vendor(d: UsbDevice) {
  for (const c of d.configuration ? [d.configuration] : d.configurations)
    for (const i of c.interfaces)
      for (const a of i.alternates) {
        if (a.interfaceClass !== VENDOR[0] || a.interfaceSubclass !== VENDOR[1] || a.interfaceProtocol !== VENDOR[2]) continue;
        const bulk = a.endpoints.filter((e) => e.type === 'bulk');
        const inp = bulk.find((e) => e.direction === 'in');
        const out = bulk.find((e) => e.direction === 'out');
        if (inp && out) return { n: i.interfaceNumber, alt: a.alternateSetting, inp, out };
      }
  return null;
}

/** An IN transfer's size and how many are kept queued, by the endpoint's packet (its device's speed). A High Speed
 * probe ends each frame with a short packet, a SuperSpeed one fills its transfers (crates/wireskein-oep, transport.rs):
 * 8 MiB queued is a fifth of a second of 40 MB/s, half of what Linux gives every program's USB together. */
function shapeOf(packet: number) {
  if (packet >= 1024) return { packet, transfer: 256 << 10, depth: 32 };
  if (packet >= 512) return { packet, transfer: 32 << 10, depth: 256 };
  return { packet, transfer: 16 << 10, depth: 16 };
}

interface Link {
  id: number;
  dev: UsbDevice;
  n: number;
  out: number;
  closing: boolean;
  /** the wait of the client, woken when something comes in */
  wake: (() => void) | null;
}
let link: Link | null = null;
/** The last probe let go: opened again only once it is closed. */
let closed: Promise<unknown> = Promise.resolve();

const pause = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));
const words = (e: unknown) => String((e as Error)?.message ?? e);

/** The IN side: its transfers' results taken in the order they were asked for, each asked for again at once, unless the
 * core's backlog is full (then it waits: the probe drops what it cannot hold, and the recording says so). */
async function reads(l: Link, ep: number, s: { transfer: number; depth: number }) {
  const q: Promise<{ status: string; data?: DataView }>[] = [];
  const ask = () => q.push(l.dev.transferIn(ep, s.transfer));
  try {
    for (let k = 0; k < s.depth; k++) ask();
    while (!l.closing) {
      const r = await q.shift()!;
      if (l.closing) break;
      if (r.status === 'stall') await l.dev.clearHalt('in', ep);
      else if (r.status !== 'ok') throw new Error(`USB read: ${r.status}`);
      else if (r.data && r.data.byteLength) {
        const room = usb_came(l.id, new Uint8Array(r.data.buffer, r.data.byteOffset, r.data.byteLength), q.length);
        l.wake?.();
        if (!room) while (!l.closing && !usb_room(l.id)) await pause(4);
      }
      if (!l.closing) ask();
    }
  } catch (e) {
    if (!l.closing) {
      usb_ended(l.id, words(e));
      l.wake?.();
    }
  }
  // (what is still queued fails as the device closes)
  for (const p of q) p.catch(() => {});
}

/** The sessions' ids by probe, as the window keeps them (`Keeps`). */
let kept: Record<string, string> = {};
export const setKept = (all: Record<string, string>) => void (kept = all);

/** The probe held let go, by a task that stopped without letting it go (a fault in it): else it is out of reach until the
 * page is loaded again. */
export function dropLink() {
  const l = link;
  if (l) (globalThis as unknown as { wskUsb: { close(id: number): void } }).wskUsb.close(l.id);
}

/** What the Rust side calls. `tell`: the window told of a session's id to keep. */
export function giveUsb(tell: (unit: string, text: string) => void) {
  (globalThis as unknown as { wskUsb: object }).wskUsb = {
    async list() {
      const all = (await usb()?.getDevices()) ?? [];
      return JSON.stringify(
        all.filter((d) => vendor(d)).map((d) => ({ serial: d.serialNumber ?? '', product: d.productName ?? '', vid: d.vendorId, pid: d.productId })),
      );
    },
    async open(id: number, serial: string) {
      await closed;
      const dev = ((await usb()?.getDevices()) ?? []).find((d) => d.serialNumber === serial && vendor(d));
      if (!dev) throw new Error('the probe is not plugged in');
      try {
        if (!dev.opened) await dev.open();
        if (!dev.configuration) await dev.selectConfiguration(dev.configurations[0]?.configurationValue ?? 1);
        const v = vendor(dev);
        if (!v) throw new Error('no OEP vendor interface');
        await dev.claimInterface(v.n);
        if (v.alt !== 0) await dev.selectAlternateInterface(v.n, v.alt);
        const s = shapeOf(v.inp.packetSize);
        link = { id, dev, n: v.n, out: v.out.endpointNumber, closing: false, wake: null };
        void reads(link, v.inp.endpointNumber, s);
        return JSON.stringify(s);
      } catch (e) {
        closed = dev.close().catch(() => {});
        throw e;
      }
    },
    async send(id: number, data: Uint8Array) {
      if (link?.id !== id) throw new Error('the probe was let go');
      const r = await link.dev.transferOut(link.out, data);
      if (r.status !== 'ok') throw new Error(r.status);
    },
    /** back when something came in, or after `ms` */
    wait(id: number, ms: number) {
      const l = link;
      if (!l || l.id !== id) return pause(Math.min(ms, 20));
      return new Promise<void>((done) => {
        const t = setTimeout(() => l.wake?.(), ms);
        l.wake = () => {
          clearTimeout(t);
          l.wake = null;
          done();
        };
      });
    },
    sleep: pause,
    close(id: number) {
      const l = link;
      if (!l || l.id !== id) return;
      link = null;
      l.closing = true;
      closed = (async () => {
        await l.dev.releaseInterface(l.n).catch(() => {});
        await l.dev.close().catch(() => {});
      })();
    },
    kept: (unit: string) => kept[unit],
    keep(unit: string, text: string) {
      kept = { ...kept, [unit]: text };
      tell(unit, text);
    },
  };
}

/** `f` called when a probe of the page's is plugged in or out. */
export function onPlug(f: () => void) {
  usb()?.addEventListener('connect', f);
  usb()?.addEventListener('disconnect', f);
}
