import type { DialectInfo } from '../api/bindings';
import { bySchema, bySide, clock, seconds } from '../lib/datasource';
import { ChangeRow } from './ChangeRow';
import { SchemaSection } from './SchemaSection';
import { useCompare } from './useCompare';
import { Dialog } from './ui';
import { tr } from '../lib/lang';

/** Confronta reads every schema. A constant: `useCompare` re-reads when its `schemas` change. */
const ALL: string[] = [];

/** Diff (SPEC §5.6, screen 05): everything that differs between the Project and the database, read-only. */
export function DiffDialog({ id, dialect, onClose }: { id: string; dialect: DialectInfo; onClose: () => void }) {
  const { cv, error, at } = useCompare(id, ALL, () => {});
  return (
    <Dialog width={960} title={tr('Confronta con il database', 'Compare with the database')} onClose={onClose}
      sub={cv && <>{tr('Progetto e database ', 'Project and database ')}<b>{cv.database}</b> ({dialect.label} {cv.version}{tr(') · letto alle ', ') · read at ')}{clock(at)} · {seconds(cv.ms)}</>}
      footer={<><span className="spacer" /><button className="btn primary" onClick={onClose}>{tr('Chiudi', 'Close')}</button></>}>
      {!cv && !error && <div className="dlg-body muted" role="status">{tr('Leggo il database…', 'Reading the database…')}</div>}
      {error && <div className="banner red" role="alert">{error}</div>}
      {cv && (
        <div className="dlg-body">
          {!cv.changes.length && <div className="muted">{tr('Nessuna differenza.', 'No differences.')}</div>}
          {bySchema(cv.changes).map((sc) => (
            <SchemaSection key={sc.schema} plain={!dialect.capabilities.schemas} schema={sc.schema} total={sc.changes.length}>
              {bySide(sc.changes).map((g) => (
                <section key={g.side} aria-label={g.title}>
                  <div className="group-h">{g.title} · {g.changes.length}</div>
                  {g.changes.map((c) => <ChangeRow key={c.id} c={c} s={g.side === 'Db' ? 'db' : 'project'} />)}
                </section>
              ))}
            </SchemaSection>
          ))}
        </div>
      )}
    </Dialog>
  );
}
