import type { Level, ReportItem } from '../api/bindings';

const ORDER: Record<Level, number> = { lost: 0, warning: 1, info: 2 };

export const LEVEL_LABEL: Record<Level, string> = { lost: 'Non convertito', warning: 'Approssimato', info: 'Informazione' };

/** Report lines, most serious first (stable within a level), with a count per level. */
export function summarize(report: ReportItem[]): { items: ReportItem[]; counts: Record<Level, number> } {
  const counts: Record<Level, number> = { lost: 0, warning: 0, info: 0 };
  report.forEach((r) => { counts[r.level] += 1; });
  const items = report.map((r, i) => [r, i] as const).sort((a, b) => ORDER[a[0].level] - ORDER[b[0].level] || a[1] - b[1]).map(([r]) => r);
  return { items, counts };
}
