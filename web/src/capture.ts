// Capture from a device: native only for now (the desktop app and the CLI talk to the probe). The web's hook for
// later: a device reached over WebUSB would feed the same capture form the core builds from a device's
// capabilities (`ext::CaptureForm::from_caps`, wireskein-capture's `Caps`), and its recording would come to the core
// as bytes like a file. Nothing here talks to a device yet.

export interface CaptureSource {
  /** whether this browser could reach a device this way */
  available(): boolean;
  /** asks the user for a device (a browser's chooser); null when none was given */
  request(): Promise<unknown | null>;
}

const usb = (navigator as unknown as { usb?: { requestDevice(o: object): Promise<unknown> } }).usb;

export const capture: CaptureSource = {
  available: () => !!usb,
  // not wired yet: the probe's USB protocol runs in the native crates (wireskein-oep); a WebUSB port of it is later
  request: async () => null,
};
