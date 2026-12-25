/** Tables seen from far away: which name fits in which block, and where the names go once none fits. Sizes are screen pixels. */

/** Below this zoom the rows are unreadable: the tables are sketched. */
export const LITE_ZOOM = 0.45;
/** Below this one the blocks are too small to hold text: names only, drawn over the blocks like on a map. */
export const FAR_ZOOM = 0.26;
const STEP = 1.18;
const LINE = 1.2;
const FAR_SIZE = 10.5;

export interface SketchItem { id: string; name: string; x: number; y: number; w: number; h: number }
export interface Sketch {
  lines: string[]; size: number;
  /** Room for the icon and for the number of columns. */
  tile: boolean; count: boolean;
  /** The name is wider than its block. */
  over: boolean;
  /** Vertical shift that avoids another name. */
  dy: number;
  /** It would cover the name of a bigger table: shown on hover only. */
  hidden: boolean;
}

/** The zoom the sketch is drawn for while a zoom gesture runs: wide steps, because each one redraws every table.
 * In between, names just grow or shrink a little with the diagram. */
export const zoomStep = (zoom: number): number | null =>
  zoom < LITE_ZOOM ? LITE_ZOOM / STEP ** Math.ceil(Math.log(LITE_ZOOM / zoom) / Math.log(STEP) - 1e-6) : null;

/** Breaks a name after its underscores, on as few lines as `max` allows; undefined when a word is wider than `max`. */
export function wrapName(name: string, max: number, width: (s: string) => number): string[] | undefined {
  const lines: string[] = [];
  for (const part of name.match(/[^_]*_+|[^_]+$/g) ?? [name]) {
    const last = lines.length - 1;
    if (last >= 0 && width(lines[last] + part) <= max) lines[last] += part;
    else lines.push(part);
  }
  return lines.every((l) => width(l) <= max) ? lines : undefined;
}

/** `width` gives the width of a text at font size 1. */
export function sketchAll(items: SketchItem[], zoom: number, width: (s: string) => number): Map<string, Sketch> {
  const out = new Map<string, Sketch>();
  const taken: { x: number; y: number; w: number; h: number }[] = [];
  const free = (b: { x: number; y: number; w: number; h: number }) => !taken.some((o) => b.x < o.x + o.w && o.x < b.x + b.w && b.y < o.y + o.h && o.y < b.y + b.h);
  const boxAt = (it: SketchItem, w: number, h: number, dy = 0) => ({ x: (it.x + it.w / 2) * zoom - w / 2, y: (it.y + it.h / 2) * zoom - h / 2 + dy, w, h });
  const widest = (lines: string[], size: number) => Math.max(...lines.map(width)) * size;
  const loose: SketchItem[] = [];

  for (const it of items) {
    const w = it.w * zoom - 9, h = it.h * zoom - 8;
    let done = false;
    for (const size of zoom < FAR_ZOOM ? [] : [13, 12, 11, 10, 9]) {
      const lines = wrapName(it.name, w / size, width);
      if (!lines || lines.length * size * LINE > h) continue;
      const left = h - lines.length * size * LINE;
      out.set(it.id, { lines, size, tile: left >= 44, count: left >= 17, over: false, dy: 0, hidden: false });
      taken.push(boxAt(it, widest(lines, size), lines.length * size * LINE));
      done = true;
      break;
    }
    if (!done) loose.push(it);
  }

  // The bigger tables choose first; a name that finds no room waits for the pointer.
  for (const it of loose.sort((a, b) => b.w * b.h - a.w * a.h)) {
    const w = it.w * zoom, h = it.h * zoom;
    const max = Math.max(w, ...(it.name.match(/[^_]*_+|[^_]+$/g) ?? [it.name]).map((p) => width(p) * FAR_SIZE));
    const wrapped = wrapName(it.name, max / FAR_SIZE + 1e-6, width)!; // `max` holds the widest part
    const options = wrapped.length > 1 ? [wrapped, [it.name]] : [wrapped];
    let found: Sketch | undefined;
    for (const dy of [0, -10, 10, -20, 20]) {
      for (const lines of options) {
        const bh = lines.length * FAR_SIZE * LINE;
        if (Math.abs(dy) > Math.max(0, (h - bh) / 2)) continue;
        const box = boxAt(it, widest(lines, FAR_SIZE) + 4, bh, dy);
        if (!free(box)) continue;
        taken.push(box);
        found = { lines, size: FAR_SIZE, tile: false, count: false, over: true, dy, hidden: false };
        break;
      }
      if (found) break;
    }
    out.set(it.id, found ?? { lines: [it.name], size: FAR_SIZE, tile: false, count: false, over: true, dy: 0, hidden: true });
  }
  return out;
}

const chars = new Map<string, number>();
let ctx: CanvasRenderingContext2D | null | undefined;
function charWidth(c: string): number {
  const known = chars.get(c);
  if (known !== undefined) return known;
  ctx ??= document.createElement('canvas').getContext('2d');
  if (!ctx) return 0.6;
  const font = "600 100px 'Geist Variable'";
  ctx.font = `${font}, system-ui, sans-serif`;
  const w = ctx.measureText(c).width / 100;
  if (document.fonts.check(font)) chars.set(c, w); // a width taken with the fallback font is not kept
  return w;
}
/** Width of a table name at font size 1, in the font the sketch uses: letter by letter, so that hundreds of names cost nothing during a zoom. */
export function nameWidth(s: string): number {
  let w = 0;
  for (const c of s) w += charWidth(c);
  return w;
}
