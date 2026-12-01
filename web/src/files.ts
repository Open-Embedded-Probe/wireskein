// Files in and out without paths: a recording chosen (the file picker), dropped on the window or fetched by URL
// (`?file=`) goes to the core as bytes (`Document::from_bytes`); an export comes back as a download (a list as CSV
// or JSON, the selected range as a .wireskein, a view as PNG).

import { openBytes, openReference, rangeBytes, setLastError, t } from './core';

export function download(name: string, data: BlobPart, mime: string) {
  const url = URL.createObjectURL(new Blob([data], { type: mime }));
  const a = document.createElement('a');
  a.href = url;
  a.download = name;
  document.body.appendChild(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 10_000);
}

export function savePng(c: HTMLCanvasElement, name: string) {
  c.toBlob((b) => b && download(name, b, 'image/png'), 'image/png');
}

export async function openFile(f: File) {
  const bytes = await f.arrayBuffer();
  return openBytes(f.name, bytes);
}

export function pickFile() {
  const i = document.createElement('input');
  i.type = 'file';
  i.accept = '.wireskein,.sr,.vcd,application/zip';
  i.onchange = () => {
    const f = i.files?.[0];
    if (f) openFile(f);
  };
  i.click();
}

/** A recording chosen to compare: opened beside the one open, aligned in time. */
export function pickReference() {
  const i = document.createElement('input');
  i.type = 'file';
  i.accept = '.wireskein,.sr,.vcd,application/zip';
  i.onchange = async () => {
    const f = i.files?.[0];
    if (f) openReference(f.name, await f.arrayBuffer());
  };
  i.click();
}

export async function openUrl(url: string, part = 0) {
  const r = await fetch(url);
  if (!r.ok) {
    setLastError(`${url}: ${r.status}`);
    return;
  }
  const name = decodeURIComponent(url.split('/').pop() ?? 'recording');
  return openBytes(name, await r.arrayBuffer(), part);
}

/** Files dropped anywhere on the window are opened (the first recording of them). */
export function acceptDrops(onOver: (on: boolean) => void) {
  window.addEventListener('dragover', (e) => {
    if (e.dataTransfer?.types.includes('Files')) {
      e.preventDefault();
      onOver(true);
    }
  });
  window.addEventListener('dragleave', (e) => {
    if (!e.relatedTarget) onOver(false);
  });
  window.addEventListener('drop', (e) => {
    onOver(false);
    const f = e.dataTransfer?.files?.[0];
    if (!f) return;
    e.preventDefault();
    openFile(f);
  });
}

/** The selected range as a .wireskein download (a new capture id from the browser's randomness). */
export async function exportRange() {
  const id = Array.from(crypto.getRandomValues(new Uint8Array(16)), (b) => b.toString(16).padStart(2, '0')).join('');
  const r = await rangeBytes(id);
  if (r.ok && r.bytes) download(r.name ?? 'range.wireskein', r.bytes, 'application/zip');
  else setLastError(r.error ?? t('msg.no_range'));
}
