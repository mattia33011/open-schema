import type { Check, CompareChange, Plan } from '../api/bindings';
import { itemLabel, type TableNotes } from '../lib/datasource';
import { count, tr } from '../lib/lang';

/** What Apply says under a table: why it is made again, the comments that go, the rows to correct first. */
export function PlanNotes({ notes, plan, changes, dialect, onRows, onAgain }: { notes: TableNotes; plan: Plan; changes: CompareChange[]; dialect: string; onRows: (c: Check) => void; onAgain: () => void }) {
  const r = notes.rebuild;
  const inset = { margin: '4px 0 8px' };
  // A check that could not run has its reason on the step.
  const text = (c: Check) => (c.rows === null ? plan.steps.find((s) => s.sql === c.step)?.note ?? c.filter : c.message);
  return (
    <>
      {r && (
        <div className="banner" role="note" style={inset}>
          <div>
            <b>{tr('Tabella da ricostruire', 'Table to rebuild')}</b>
            <div>{tr('{0} non può cambiare in una tabella che esiste già: {1}. La tabella viene creata di nuovo con le sue righe.', '{0} cannot change in a table that already exists: {1}. The table is created again with its rows.', dialect, r.because.map((i) => itemLabel(i, changes, false)).join(', '))}</div>
            {r.rows !== null && <div>{tr('Righe da copiare: {0}', 'Rows to copy: {0}', count(r.rows))}</div>}
            {r.comments > 0 && <div>{plan.backup
              ? tr('Commenti -- che spariscono dal database e restano nel backup: {0}', '-- comments that disappear from the database and stay in the backup: {0}', r.comments)
              : tr('Commenti -- che spariscono dal database: {0}', '-- comments that disappear from the database: {0}', r.comments)}</div>}
          </div>
        </div>
      )}
      {notes.checks.map((c) => (
        <div key={c.item + c.filter} className="banner red" role="alert" style={inset}>
          <div>
            <b>{tr('Righe da correggere prima di applicare', 'Rows to correct before applying')}</b>
            <div>{text(c)}</div>
            <button className="link" onClick={() => onRows(c)}>{tr('Mostra le righe', 'Show the rows')}</button>{' · '}
            <button className="link" onClick={onAgain}>{tr('Controlla di nuovo', 'Check again')}</button>
          </div>
        </div>
      ))}
    </>
  );
}
