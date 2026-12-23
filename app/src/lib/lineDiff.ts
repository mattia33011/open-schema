import { diffLines } from 'diff';

export interface DiffLine {
  kind: 'ctx' | 'add' | 'del' | 'gap';
  /** The line; for a `gap`, how many equal lines it hides. */
  text: string;
  /** Line numbers in the old / new text. */
  a?: number;
  b?: number;
}

const split = (v: string) => (v.endsWith('\n') ? v.slice(0, -1) : v).split('\n');

/** A unified line diff (the `diff` package, as `git diff` does it): changed lines with `context`
 * equal lines around them, longer equal runs folded into one `gap`. A missing side is empty. */
export function lineDiff(before: string | null, after: string | null, context = 3): DiffLine[] {
  const out: DiffLine[] = [];
  let a = 1, b = 1;
  for (const part of diffLines(before ?? '', after ?? '')) {
    const lines = split(part.value);
    if (part.added) for (const text of lines) out.push({ kind: 'add', text, b: b++ });
    else if (part.removed) for (const text of lines) out.push({ kind: 'del', text, a: a++ });
    else for (const text of lines) out.push({ kind: 'ctx', text, a: a++, b: b++ });
  }
  // Fold the equal runs far from any change.
  const keep = out.map((l) => l.kind !== 'ctx');
  const near = keep.map((_, i) => keep.slice(Math.max(0, i - context), i + context + 1).some(Boolean));
  const folded: DiffLine[] = [];
  out.forEach((l, i) => {
    if (near[i]) return void folded.push(l);
    const last = folded.at(-1);
    if (last?.kind === 'gap') last.text = String(Number(last.text) + 1);
    else folded.push({ kind: 'gap', text: '1' });
  });
  return folded;
}
