import type { Conversion, NameStyle, Resolution, SourceDialect } from '../api/bindings';
import { altId, counts, DIALECTS, LEVEL_COLOR } from '../lib/importing';
import { LEVEL_LABEL } from '../lib/report';
import { Select } from './ui';

const RESOLUTIONS: { id: Resolution; label: string }[] = [
  { id: 'rename', label: 'Importa con un altro nome' }, { id: 'replace', label: 'Sostituisci' }, { id: 'merge', label: 'Unisci (solo colonne mancanti)' }, { id: 'skip', label: 'Salta' },
];


export interface ReviewState {
  conversion: Conversion;
  accepted: Set<string>;
  chosen: Record<string, Resolution>;
}

/** Counts, conflicts and alternatives of a conversion: shared by the canvas panel and the dialog. */
export function ImportReview({ state, conflicts, onChange, onDialect, style, onStyle, only }: {
  state: ReviewState;
  conflicts: string[];
  onChange: (s: ReviewState) => void;
  onDialect: (d: SourceDialect) => void;
  style: NameStyle;
  onStyle: (s: NameStyle) => void;
  /** Statement index to show alone (the dialog's selection); all problems when absent. */
  only?: number;
}) {
  const { conversion: c } = state;
  const n = counts(c.statements);
  const shown = c.statements.map((s, i) => [s, i] as const).filter(([s, i]) => (only === undefined ? s.level !== 'info' || s.alternatives.length > 0 : i === only));
  return (
    <div style={{ display: 'grid', gap: 14 }}>
      <label className="field-row" style={{ display: 'flex', alignItems: 'center', gap: 8, fontSize: 12.5 }}>
        Dialetto
        <Select label="Dialetto" value={c.dialect} options={DIALECTS.map((d) => ({ value: d.id as SourceDialect, label: d.label }))} onChange={onDialect} />
      </label>
      <div style={{ display: 'flex', gap: 16, fontSize: 12.5, flexWrap: 'wrap' }}>
        <label style={{ display: 'flex', gap: 6, alignItems: 'center' }}>
          <input type="checkbox" checked={style.lowercase} onChange={(e) => onStyle({ ...style, lowercase: e.target.checked })} />Nomi in minuscolo
        </label>
        <label style={{ display: 'flex', gap: 6, alignItems: 'center' }} title="ProductId → product_id">
          <input type="checkbox" checked={style.snake_case} onChange={(e) => onStyle({ ...style, snake_case: e.target.checked })} />snake_case
        </label>
      </div>
      <div aria-label="Riepilogo conversione" style={{ display: 'flex', gap: 14, fontSize: 12.5 }}>
        <span style={{ color: LEVEL_COLOR.info }}>{n.info} ok</span>
        <span style={{ color: LEVEL_COLOR.warning }}>{n.warning} approssimati</span>
        <span style={{ color: LEVEL_COLOR.lost }}>{n.lost} non convertibili</span>
      </div>
      {conflicts.length > 0 && (
        <section aria-label="Conflitti">
          <h3 style={{ fontSize: 12.5, margin: '0 0 6px' }}>Già nel Progetto</h3>
          {conflicts.map((k) => (
            <label key={k} style={{ display: 'grid', gridTemplateColumns: '1fr auto', gap: 8, alignItems: 'center', fontSize: 12.5, marginBottom: 4 }}>
              <span className="mono" style={{ color: 'var(--yellow)' }}>{k}</span>
              <Select label={`Conflitto ${k}`} value={state.chosen[k] ?? 'rename'} options={RESOLUTIONS.map((r) => ({ value: r.id as Resolution, label: r.label }))}
                onChange={(v) => onChange({ ...state, chosen: { ...state.chosen, [k]: v } })} />
            </label>
          ))}
        </section>
      )}
      <ul aria-label="Dettaglio conversione" style={{ listStyle: 'none', margin: 0, padding: 0, display: 'grid', gap: 10 }}>
        {shown.map(([s, i]) => (
          <li key={i} style={{ borderLeft: `3px solid ${LEVEL_COLOR[s.level]}`, paddingLeft: 10, fontSize: 12.5 }}>
            <div className="faint">righe {s.line}–{s.end_line} · {s.level === 'info' ? 'ok' : LEVEL_LABEL[s.level]}</div>
            {s.notes.map((n, j) => <div key={j} style={{ color: n.level === 'info' ? 'var(--muted)' : undefined }}>{n.message}</div>)}
            {s.alternatives.map((a, j) => (
              <label key={j} style={{ display: 'flex', gap: 6, alignItems: 'baseline', marginTop: 4 }}>
                <input type="checkbox" checked={state.accepted.has(altId(i, j))} onChange={(e) => {
                  const next = new Set(state.accepted);
                  if (e.target.checked) next.add(altId(i, j)); else next.delete(altId(i, j));
                  onChange({ ...state, accepted: next });
                }} />
                <span>Alternativa: {a.message}</span>
              </label>
            ))}
          </li>
        ))}
      </ul>
    </div>
  );
}
