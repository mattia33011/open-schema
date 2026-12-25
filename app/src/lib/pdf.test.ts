import { describe, expect, it } from 'vitest';
import { fromBase64, jpegPdf, jpegSize, toBase64 } from './pdf';

// A 3 × 2 JPEG header: SOI, APP0 (16 bytes), SOF0.
const JPEG = Uint8Array.from([0xff, 0xd8, 0xff, 0xe0, 0, 16, 0x4a, 0x46, 0x49, 0x46, 0, 1, 1, 0, 0, 1, 0, 1, 0, 0, 0xff, 0xc0, 0, 11, 8, 0, 2, 0, 3, 1, 1, 0x11, 0, 0xff, 0xd9]);

describe('pdf', () => {
  it('reads the pixel size of a jpeg', () => {
    expect(jpegSize(JPEG)).toEqual({ w: 3, h: 2 });
    expect(() => jpegSize(Uint8Array.from([1, 2, 3]))).toThrow();
    const padded = Uint8Array.from([0xff, 0xd8, 0, 0, ...JPEG.slice(2)]); // stray bytes between the markers
    expect(jpegSize(padded)).toEqual({ w: 3, h: 2 });
    expect(() => jpegSize(JPEG.slice(0, 20))).toThrow('JPEG senza dimensioni');
  });
  it('wraps a jpeg in a one-page pdf whose xref offsets are right', () => {
    const pdf = jpegPdf(JPEG, 300, 200);
    const text = new TextDecoder('latin1').decode(pdf);
    expect(text.startsWith('%PDF-1.4')).toBe(true);
    expect(text).toContain('/MediaBox [0 0 300 200]');
    expect(text).toContain('/Width 3 /Height 2');
    const start = Number(/startxref\n(\d+)/.exec(text)![1]);
    expect(text.slice(start, start + 4)).toBe('xref');
    for (const n of [1, 2, 3, 4, 5]) {
      const off = Number(new RegExp(`^(\\d{10}) 00000 n `, 'm').exec(text.slice(start).split('\n').slice(2 + n, 3 + n).join('\n'))![1]);
      expect(text.slice(off, off + `${n} 0 obj`.length)).toBe(`${n} 0 obj`);
    }
  });
  it('keeps the page inside the PDF limit and round trips base64', () => {
    expect(new TextDecoder('latin1').decode(jpegPdf(JPEG, 99999, 10))).toContain('/MediaBox [0 0 14400 10]');
    expect(fromBase64(toBase64(JPEG))).toEqual(JPEG);
  });
});
