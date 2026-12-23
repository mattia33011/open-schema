/** Recently opened Projects (most recent first), kept in the browser storage of the app. */
export const MAX_RECENT = 8;

export function parseRecent(raw: string | undefined, legacy?: string): string[] {
  try {
    const v: unknown = JSON.parse(raw ?? '[]');
    const list = Array.isArray(v) ? v.filter((p): p is string => typeof p === 'string') : [];
    return list.length || !legacy ? list : [legacy];
  } catch { return legacy ? [legacy] : []; }
}

export const pushRecent = (list: string[], root: string): string[] => [root, ...list.filter((p) => p !== root)].slice(0, MAX_RECENT);
