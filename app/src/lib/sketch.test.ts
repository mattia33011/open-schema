import { afterEach, describe, expect, it, vi } from 'vitest';
import { FAR_ZOOM, LITE_ZOOM, nameWidth, sketchAll, wrapName, zoomStep, type SketchItem } from './sketch';

const width = (s: string) => s.length * 0.6;
const item = (id: string, x: number, y: number, w = 220, h = 200, name = id): SketchItem => ({ id, name, x, y, w, h });

describe('zoomStep', () => {
  it('is off at a readable zoom and never above the real zoom', () => {
    expect(zoomStep(LITE_ZOOM)).toBeNull();
    expect(zoomStep(1)).toBeNull();
    for (const z of [0.449, 0.35, 0.2, 0.1]) {
      expect(zoomStep(z)!).toBeLessThanOrEqual(z + 1e-6);
      expect(zoomStep(z)!).toBeGreaterThan(z / 1.19);
    }
  });
});

describe('wrapName', () => {
  it('breaks after underscores only when it has to, and loses nothing', () => {
    expect(wrapName('order_line', 10, width)).toEqual(['order_line']);
    expect(wrapName('order_line', 4, width)).toEqual(['order_', 'line']);
    expect(wrapName('_a__b_', 1.9, width)!.join('')).toBe('_a__b_');
    expect(wrapName('warehouse', 2, width)).toBeUndefined();
    expect(wrapName('', 2, width)).toEqual(['']);
  });
});

describe('sketchAll', () => {
  it('draws a table without a name', () => {
    expect(sketchAll([item('t', 0, 0, 220, 200, '')], 0.1, width).get('t')).toMatchObject({ lines: [''], over: true });
  });
  it('shows icon and count only where they fit', () => {
    const r = sketchAll([item('order', 0, 0, 220, 300), item('tag', 400, 0, 220, 59)], 0.4, width);
    expect(r.get('order')).toMatchObject({ size: 13, tile: true, count: true, over: false });
    expect(r.get('tag')).toMatchObject({ tile: false, count: false, over: false });
  });
  it('lets a name that fits nowhere run over its block', () => {
    expect(sketchAll([item('a', 0, 0, 200, 83, 'averyveryverylongname')], 0.3, width).get('a')).toMatchObject({ over: true, hidden: false });
  });
  it('from far away keeps the name of the bigger table when two collide', () => {
    const r = sketchAll([item('small', 0, 0, 200, 59, 'small_customer_name'), item('big', 60, 0, 200, 80, 'big_customer_name')], FAR_ZOOM / 2, width);
    expect(r.get('big')!.hidden).toBe(false);
    expect(r.get('small')!.hidden).toBe(true);
  });
});

describe('nameWidth', () => {
  afterEach(() => vi.unstubAllGlobals());
  it('adds up the letters, keeping a width only once the font is loaded', () => {
    let loaded = false;
    const measureText = vi.fn(() => ({ width: 50 }));
    vi.stubGlobal('document', { createElement: () => ({ getContext: () => null }), fonts: { check: () => loaded } });
    expect(nameWidth('ab')).toBeCloseTo(1.2);
    vi.stubGlobal('document', { createElement: () => ({ getContext: () => ({ measureText }) }), fonts: { check: () => loaded } });
    expect(nameWidth('aa')).toBe(1);
    expect(measureText).toHaveBeenCalledTimes(2);
    loaded = true;
    expect(nameWidth('aaa')).toBe(1.5);
    expect(measureText).toHaveBeenCalledTimes(3);
  });
});
