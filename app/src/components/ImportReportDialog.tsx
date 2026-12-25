import type { DbsImport } from '../api/bindings';
import { LEVEL_LABEL, summarize } from '../lib/report';
import { Dialog } from './ui';
import { tr } from '../lib/lang';

const COLOR = { lost: 'var(--red)', warning: 'var(--yellow)', info: 'var(--muted)' } as const;

/** What a `.dbs` import converted, approximated or left out. */
export function ImportReportDialog({ result, onClose }: { result: DbsImport; onClose: () => void }) {
  const { items, counts } = summarize(result.report);
  const problems = result.issues.filter((i) => i.severity !== 'Info');
  return (
    <Dialog width={760} title={tr('Import completato', 'Import complete')} onClose={onClose}
      sub={<>{counts.lost}{tr(' non convertiti · ', ' not converted · ')}{counts.warning}{tr(' approssimati · ', ' approximated · ')}{counts.info}{tr(' informazioni', ' notes')}{problems.length > 0 && <> · {problems.length}{tr(' avvisi nel Progetto', ' warnings in the Project')}</>}</>}
      footer={<><span className="spacer" /><button className="btn primary" onClick={onClose}>{tr('Chiudi', 'Close')}</button></>}>
      <div style={{ maxHeight: '60vh', overflow: 'auto', padding: '8px 20px 16px' }}>
        {items.length === 0 && <p className="muted">{tr('Tutto il modello è stato convertito.', 'The whole model was converted.')}</p>}
        <ul aria-label={tr('Report di import', 'Import report')} style={{ listStyle: 'none', margin: 0, padding: 0, display: 'grid', gap: 6 }}>
          {items.map((r, i) => (
            <li key={i} style={{ display: 'grid', gridTemplateColumns: '120px 1fr', gap: 12, fontSize: 12.5 }}>
              <span style={{ color: COLOR[r.level], fontWeight: 600 }}>{LEVEL_LABEL()[r.level]}</span>
              <span><span className="mono">{r.object}</span>{r.object && ' — '}<span style={{ whiteSpace: 'pre-wrap' }}>{r.message}</span></span>
            </li>
          ))}
        </ul>
      </div>
    </Dialog>
  );
}
