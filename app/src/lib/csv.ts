/** RFC 4180 CSV: quotes around a cell with a comma, a quote or a line break; NULL stays empty. */
export const csv = (cols: string[], rows: (string | null)[][]) =>
  [cols, ...rows.map((r) => r.map((v) => v ?? ''))]
    .map((r) => r.map((v) => (/[",\n\r]/.test(v) ? `"${v.replace(/"/g, '""')}"` : v)).join(','))
    .join('\n');
