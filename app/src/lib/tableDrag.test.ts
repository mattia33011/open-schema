import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { DROP_TABLE, startDrag, startTableDrag, type DropTable } from './tableDrag';

// The few pieces of a page that a drag touches.
const el = () => {
  const on = new Set<string>();
  const e = { classList: { add: (c: string) => on.add(c), remove: (c: string) => on.delete(c) }, on, style: {} as Record<string, string>, className: '', textContent: '', remove: vi.fn(), closest: (): unknown => e };
  return e;
};
let zone: ReturnType<typeof el>;
let ghost: ReturnType<typeof el>;
let over: { closest: () => unknown } | null;
const body = { append: vi.fn(), style: {} as Record<string, string> };
const down = { button: 0, clientX: 10, clientY: 10 };
const fire = (type: string, extra: object = {}) => window.dispatchEvent(Object.assign(new Event(type, { cancelable: true }), extra));
const move = (x: number, y: number) => fire('pointermove', { clientX: x, clientY: y });
const up = (x = 0, y = 0) => fire('pointerup', { clientX: x, clientY: y });
/** Whether a click reaches what is under it. */
const clickPasses = () => { const e = new Event('click'); const stop = vi.spyOn(e, 'stopPropagation'); window.dispatchEvent(e); return !stop.mock.calls.length; };

beforeEach(() => {
  vi.useFakeTimers();
  zone = el(); ghost = el(); over = zone;
  body.append.mockClear(); body.style = {};
  vi.stubGlobal('window', new EventTarget());
  vi.stubGlobal('document', { createElement: () => ghost, elementFromPoint: () => over, body });
});
afterEach(() => { vi.useRealTimers(); vi.unstubAllGlobals(); });

describe('drag of a row', () => {
  it('starts after 5 px, follows the pointer, lights the zone and drops on it', () => {
    const drop = vi.fn();
    startDrag(down, 'orders', '.zone', drop);
    move(12, 12);
    expect(body.append).not.toHaveBeenCalled();
    move(30, 40);
    expect(ghost).toMatchObject({ textContent: 'orders', className: 'drag-ghost', style: { transform: 'translate(42px, 48px)' } });
    expect([zone.on.has('drop-on'), body.style.userSelect]).toEqual([true, 'none']);
    move(31, 41);
    expect(body.append).toHaveBeenCalledTimes(1);
    up(31, 41);
    expect(drop).toHaveBeenCalledWith(zone, expect.objectContaining({ clientX: 31 }));
    expect([zone.on.size, body.style.userSelect, ghost.remove.mock.calls.length]).toEqual([0, '', 1]);
    move(90, 90); // it is over
    expect(ghost.style.transform).toBe('translate(43px, 49px)');
  });
  it('is nothing with another button, or without a movement', () => {
    const drop = vi.fn();
    startDrag({ ...down, button: 2 }, 'x', '.zone', drop);
    move(50, 50); up();
    startDrag(down, 'x', '.zone', drop);
    up();
    expect(drop).not.toHaveBeenCalled();
    expect(clickPasses()).toBe(true);
  });
  it('stops with Escape only', () => {
    const drop = vi.fn();
    startDrag(down, 'x', '.zone', drop);
    move(50, 50);
    fire('keydown', { key: 'a' });
    expect(ghost.remove).not.toHaveBeenCalled();
    fire('keydown', { key: 'Escape' });
    up();
    expect(ghost.remove).toHaveBeenCalledTimes(1);
    expect(drop).not.toHaveBeenCalled();
  });
  it('swallows the click that ends it, never a later one', () => {
    const drag = () => { startDrag(down, 'x', '.zone', () => {}); move(50, 50); up(); };
    drag();
    expect([clickPasses(), clickPasses()]).toEqual([false, true]);
    drag();
    fire('pointerdown');
    expect(clickPasses()).toBe(true);
    drag();
    vi.advanceTimersByTime(60);
    expect(clickPasses()).toBe(true);
  });
});

describe('drag of a table', () => {
  it('tells the canvas what was dropped and where, and nothing when released elsewhere', () => {
    const got: DropTable[] = [];
    window.addEventListener(DROP_TABLE, (e) => got.push((e as CustomEvent<DropTable>).detail));
    startTableDrag(down, 'store.orders', 'orders');
    move(50, 60); up(50, 60);
    over = null;
    startTableDrag(down, 'store.orders', 'orders');
    move(5, 60); up(5, 60);
    expect(got).toEqual([{ key: 'store.orders', x: 50, y: 60 }]);
  });
});
