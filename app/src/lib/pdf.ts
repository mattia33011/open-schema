import { tr } from './lang';
/** Pixel size of a baseline/progressive JPEG, read from its start-of-frame marker. */
export function jpegSize(b: Uint8Array): { w: number; h: number } {
  if (b[0] !== 0xff || b[1] !== 0xd8) throw new Error(tr('Non è un JPEG', 'Not a JPEG'));
  for (let i = 2; i + 9 < b.length;) {
    if (b[i] !== 0xff) { i++; continue; }
    const m = b[i + 1];
    if (m >= 0xc0 && m <= 0xcf && m !== 0xc4 && m !== 0xc8 && m !== 0xcc) return { h: (b[i + 5] << 8) | b[i + 6], w: (b[i + 7] << 8) | b[i + 8] };
    i += 2 + ((b[i + 2] << 8) | b[i + 3]);
  }
  throw new Error(tr('JPEG senza dimensioni', 'JPEG without dimensions'));
}

/** A one-page PDF showing `jpeg` over a page of `w` × `h` points (the picture's own pixels are kept). */
export function jpegPdf(jpeg: Uint8Array, w: number, h: number): Uint8Array {
  const px = jpegSize(jpeg);
  const enc = new TextEncoder();
  const parts: Uint8Array[] = [];
  const offsets: number[] = [];
  let len = 0;
  const put = (x: string | Uint8Array) => { const u = typeof x === 'string' ? enc.encode(x) : x; parts.push(u); len += u.length; };
  const obj = (n: number, body: string | (() => void)) => { offsets[n] = len; put(`${n} 0 obj\n`); if (typeof body === 'string') put(body); else body(); put('\nendobj\n'); };
  const pw = Math.min(14400, Math.max(1, Math.round(w))), ph = Math.min(14400, Math.max(1, Math.round(h))); // PDF page limit
  const content = `q ${pw} 0 0 ${ph} 0 0 cm /Im0 Do Q`;
  put('%PDF-1.4\n');
  obj(1, '<< /Type /Catalog /Pages 2 0 R >>');
  obj(2, '<< /Type /Pages /Kids [3 0 R] /Count 1 >>');
  obj(3, `<< /Type /Page /Parent 2 0 R /MediaBox [0 0 ${pw} ${ph}] /Resources << /XObject << /Im0 4 0 R >> >> /Contents 5 0 R >>`);
  obj(4, () => { put(`<< /Type /XObject /Subtype /Image /Width ${px.w} /Height ${px.h} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode /Length ${jpeg.length} >>\nstream\n`); put(jpeg); put('\nendstream'); });
  obj(5, `<< /Length ${content.length} >>\nstream\n${content}\nendstream`);
  const xref = len;
  put(`xref\n0 6\n0000000000 65535 f \n${[1, 2, 3, 4, 5].map((n) => `${String(offsets[n]).padStart(10, '0')} 00000 n \n`).join('')}`);
  put(`trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`);
  const out = new Uint8Array(len);
  let at = 0;
  for (const p of parts) { out.set(p, at); at += p.length; }
  return out;
}

export const toBase64 = (b: Uint8Array) => { let s = ''; for (let i = 0; i < b.length; i += 0x8000) s += String.fromCharCode(...b.subarray(i, i + 0x8000)); return btoa(s); };
export const fromBase64 = (s: string) => Uint8Array.from(atob(s), (c) => c.charCodeAt(0));
