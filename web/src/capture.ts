// Whether this browser can reach a USB probe, and the browser's own list to give the page one. The probe is then opened
// and captured from in the core's worker (usb.ts) by the same Rust client as the desktop app's (wireskein-oep).

/** How a USB probe can be reached here: 'ok', or why not. `insecure`: the page came over plain HTTP; `no_usb`: the
 * browser has no WebUSB; `no_wait`: it has no JavaScript Promise Integration (the client waits by it). */
export type Reach = 'ok' | 'insecure' | 'no_usb' | 'no_wait';

interface Device {
  serialNumber?: string | null;
}
const usb = () => (navigator as unknown as { usb?: { requestDevice(o: object): Promise<Device> } }).usb;

export function usbReach(): Reach {
  if (!globalThis.isSecureContext) return 'insecure';
  if (!usb()) return 'no_usb';
  return 'promising' in WebAssembly && 'Suspending' in WebAssembly ? 'ok' : 'no_wait';
}

/** An OEP probe: the project's VID:PID, or any device with OEP's vendor interface. */
const FILTERS = [
  { vendorId: 0x1209, productId: 0x4f45 },
  { classCode: 0xff, subclassCode: 0x4f, protocolCode: 0x45 },
];

/** The browser's list of probes shown (on a press only): the source of the one chosen, null when none was. */
export async function chooseProbe(): Promise<string | null> {
  try {
    const d = await usb()!.requestDevice({ filters: FILTERS });
    return d.serialNumber ? `oep:oep://${d.serialNumber.toLowerCase()}` : null;
  } catch (e) {
    if ((e as Error).name === 'NotFoundError') return null;
    throw e;
  }
}
