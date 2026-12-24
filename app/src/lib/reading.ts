/** Tables an agent is reading (`schema.name`), each until a moment in time (ms). */
export type Reading = Map<string, number>;

/** Adds what just arrived (milliseconds left per table) and drops what is over. The same map when nothing changes. */
export function mergeReading(old: Reading, now: number, more: Record<string, number> = {}): Reading {
  const out = new Map([...old].filter(([, end]) => end > now));
  for (const [k, left] of Object.entries(more)) if (left > 0) out.set(k, Math.max(now + left, out.get(k) ?? 0));
  return out.size === old.size && [...out].every(([k, end]) => old.get(k) === end) ? old : out;
}

/** Milliseconds until the first table is over, or undefined with none. */
export const nextEnd = (r: Reading, now: number): number | undefined => (r.size ? Math.max(0, Math.min(...r.values()) - now) : undefined);
