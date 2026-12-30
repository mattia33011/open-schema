import { useState, type ReactNode } from 'react';
import { ChevronDown, ChevronLeft, ChevronRight, CircleAlert, FileText, Info, KeyRound, Link2, MoreHorizontal, Plus, Rows3, Trash2, TriangleAlert, X } from 'lucide-react';
import type { Annotation, Capabilities, Column, ColumnUpdate, Constraint, Entity, FkAction, ForeignKey, Issue, Op, QName, Table, Usage } from '../api/bindings';
import { column, fkColumns, freeName, nameError, pkColumns, qkey, refColumns, schemaColor, textType, tkey } from '../lib/model';
import { Field, Menu, Select } from './ui';
import { cardinality, cardinalityLock, cardinalityOps, type Cardinality } from '../lib/links';
import { TableDoc } from './Docs';
import { tr } from '../lib/lang';
import { shown } from '../lib/names';

const ACTIONS: [FkAction, string][] = [['NoAction', 'NO ACTION'], ['Restrict', 'RESTRICT'], ['Cascade', 'CASCADE'], ['SetNull', 'SET NULL'], ['SetDefault', 'SET DEFAULT']];
/** What a database adds of its own to a table, a column or a constraint: read here, edited in the files. */
const nativeOptions = (x: Table | Column | Constraint) => [...('collation' in x && x.collation ? [`COLLATE ${x.collation}`] : []), ...(x.native_options ?? [])];
const Native = ({ of }: { of: Table | Column | Constraint }) => nativeOptions(of).map((o) => (
  <span key={o} className="tag mono" title={tr('Opzione del database: si cambia nel file SQL', 'Option of the database: it is changed in the SQL file')}>{o}</span>
));

interface Props {
  table: Table;
  tables: Table[];
  schemas: string[];
  /** What the database of the Project can do. */
  caps: Capabilities;
  autoFocusName?: boolean;
  /** `key` groups consecutive edits of one field into one undo step. Resolves to an error message, if any. */
  onOps: (ops: Op[], key?: string) => Promise<string | undefined>;
  onDelete: () => void;
  onClose: () => void;
  /** A card over the diagram: the right side belongs to the agent. */
  floating?: boolean;
  /** Reads rows of this table from the database of the environment. */
  onReadData?: () => void;
  /** Renames or moves the table, after showing what has to be updated by hand, when anything does. */
  onRename: (to: QName) => Promise<string | undefined>;
  /** Issues of this table and its columns. */
  issues: Issue[];
  /** What uses this table (`undefined` while loading). */
  usages?: Usage[];
  /** The diagram on screen when it is not "Tutte le tabelle": membership and visible columns. */
  diagram?: { name: string; entity?: Entity; onAdd: () => void; onRemove: () => void; onColumns: (cols: string[] | null) => void };
  /** Selects another table (from the documentation's links). */
  onGo: (key: string) => void;
}

const SEVERITY = { Error: [CircleAlert, 'var(--red)'], Warning: [TriangleAlert, 'var(--yellow)'], Info: [Info, 'var(--muted)'] } as const;
const USAGE_LABEL = (): Record<string, string> => ({ 'fk-in': tr('Chiave esterna da', 'Foreign key from'), 'fk-out': tr('Chiave esterna verso', 'Foreign key to'), index: tr('Indice', 'Index'), check: tr('Vincolo', 'Constraint'), trigger: 'Trigger', view: tr('Vista', 'View'), function: tr('Funzione (possibile uso)', 'Function (possible use)'), diagram: tr('Diagramma', 'Diagram') });

/** Sections the user keeps open, remembered on this machine: the less used ones start as one line. */
const OPEN_KEY = 'inspectorOpen';
const loadOpen = (): string[] => { try { return JSON.parse(localStorage.getItem(OPEN_KEY) ?? '[]'); } catch { return []; } };
const saveOpen = (v: string[]) => { try { localStorage.setItem(OPEN_KEY, JSON.stringify(v)); } catch { /* storage unavailable */ } };

/** A section folded to one line: name, count, arrow. */
function Fold({ name, label = name, count, open, onToggle, action, children }: { name: string; label?: string; count?: number | string; open: boolean; onToggle: () => void; action?: ReactNode; children: ReactNode }) {
  return (
    <section aria-label={name} className="fold">
      <div className="fold-h">
        <button className="fold-t" aria-expanded={open} onClick={onToggle}>{label}{count !== undefined && <span className="n">{count}</span>}<span className="spacer" />{!open && <ChevronRight size={14} />}</button>
        {open && action}
        {open && <button className="icon-btn sm" aria-label={tr('Chiudi {0}', 'Close {0}', name)} onClick={onToggle}><ChevronDown size={14} /></button>}
      </div>
      {open && children}
    </section>
  );
}

/** Annotation lines (`@key value`) of a table or a column: edit, add, remove. */
function Annotations({ list, onChange }: { list: Annotation[]; onChange: (next: Annotation[]) => Promise<string | undefined> }) {
  const [draft, setDraft] = useState('');
  const add = async () => { if (draft.trim() && !(await onChange([...list, { raw: draft.trim() }]))) setDraft(''); };
  return (
    <div className="box">
      {list.map((a, i) => (
        <div key={`${i}:${a.raw}`} className="list-row">
          <Field className="cell mono" label={tr('Annotazione {0}', 'Annotation {0}', a.raw)} value={a.raw} style={{ flex: 1 }}
            validate={(v) => (v.trim().startsWith('@') ? undefined : tr('Un\'annotazione inizia con @, es. @note testo', 'An annotation starts with @, e.g. @note text'))}
            onCommit={(v) => onChange(list.map((x, j) => (j === i ? { raw: v.trim() } : x)))} />
          <button className="icon-btn" style={{ width: 22, height: 22 }} aria-label={tr('Elimina annotazione {0}', 'Delete annotation {0}', a.raw)} onClick={() => onChange(list.filter((_, j) => j !== i))}><X size={12} /></button>
        </div>
      ))}
      <div className="list-row">
        <input className="cell mono" style={{ flex: 1 }} aria-label={tr('Nuova annotazione', 'New annotation')} placeholder={tr('@note testo · @flag red · @lint-ignore regola', '@note text · @flag red · @lint-ignore rule')} value={draft}
          onChange={(e) => setDraft(e.target.value)} onKeyDown={(e) => { if (e.key === 'Enter') { e.preventDefault(); void add(); } }} />
        <button className="link" disabled={!draft.trim().startsWith('@')} onClick={add}><Plus size={13} />{tr('Aggiungi', 'Add')}</button>
      </div>
    </div>
  );
}

export function Inspector({ table: t, tables, schemas, caps, autoFocusName, onOps, onDelete, onClose, floating, onReadData, onRename, issues, usages, diagram, onGo }: Props) {
  const [annCol, setAnnCol] = useState('');
  const [tab, setTab] = useState<'props' | 'docs'>('props');
  const [openSecs, setOpenSecs] = useState(loadOpen);
  const [openCol, setOpenCol] = useState<string>(); // the column whose default, identity and delete are shown
  const [openFk, setOpenFk] = useState<string>();
  // The Italian name is also the key remembered on this machine.
  const fold = (key: string, name: string) => ({
    name, open: openSecs.includes(key),
    onToggle: () => setOpenSecs((o) => { const n = o.includes(key) ? o.filter((x) => x !== key) : [...o, key]; saveOpen(n); return n; }),
  });
  const key = tkey(t);
  const q = t.name;
  const [err, setErr] = useState<string>();
  const [fkForm, setFkForm] = useState<{ cols: string[]; ref: string } | null>(null);
  const [ixForm, setIxForm] = useState<{ cols: string[]; unique: boolean } | null>(null);
  const pk = new Set(pkColumns(t));
  const fkCols = new Set(fkColumns(t));
  const run = async (ops: Op[], k?: string) => setErr(await onOps(ops, k));
  const m = (op: Op) => [op];
  const alter = (col: string, update: Partial<ColumnUpdate>, field: string) =>
    onOps(m({ kind: 'Model', op: 'AlterColumn', table: q, column: col, update: { data_type: null, not_null: null, default: null, identity: null, comment: null, ...update } }), `${key}.${col}.${field}`);
  const targets = tables.filter((x) => pkColumns(x).length);
  const taken = (x: Table) => [...x.constraints.map((c) => c.name), ...x.foreign_keys.map((f) => f.name), ...x.indexes.map((i) => i.name)];
  // The new relationship takes one column for each column of the referenced primary key ('' = to choose).
  const fkTo = (ref: string, col = t.columns.find((c) => !pk.has(c.name))?.name ?? t.columns[0].name) => {
    const key = pkColumns(targets.find((x) => tkey(x) === ref)!);
    // With a composite key only a column with the same name is proposed.
    return { ref, cols: key.length === 1 ? [col] : key.map((k) => (ref !== tkey(t) && t.columns.some((c) => c.name === k) ? k : '')) };
  };
  const fkKey = fkForm ? pkColumns(targets.find((x) => tkey(x) === fkForm.ref)!) : [];
  const fkReady = !!fkForm && fkForm.cols.every((c) => c) && new Set(fkForm.cols).size === fkForm.cols.length;
  const replaceFk = (fk: ForeignKey, patch: Partial<ForeignKey>) =>
    run([{ kind: 'Model', op: 'DropForeignKey', table: q, name: fk.name }, { kind: 'Model', op: 'AddForeignKey', table: q, foreign_key: { ...fk, ...patch } }]);

  return (
    <aside className={`inspector${floating ? ' float' : ''}`} aria-label={tr('Proprietà tabella', 'Table properties')}>
      <div className="insp-h">
        <div className="insp-t">
          <div className="insp-name">
            <Field key={key} className="cell" label={tr('Nome tabella', 'Table name')} value={q.name} autoFocus={autoFocusName}
              validate={(v) => nameError(v, tables.filter((x) => x.name.schema === q.schema && x !== t).map((x) => x.name.name), caps.max_name)}
              revertOnError onCommit={(v) => onRename({ schema: q.schema, name: v })} />
          </div>
          {caps.schemas && <Select className="schema-pill" label="Schema" value={q.schema} options={schemas.map((s) => ({ value: s, label: <><span className="schema-dot" style={{ background: schemaColor(s) }} aria-hidden />{s}</> }))}
            onChange={async (v) => setErr(await onRename({ schema: v, name: q.name }))} />}
          <Menu align="right" trigger={(open) => <button className="icon-btn sm" aria-label={tr('Altre azioni', 'More actions')} title={tr('Altre azioni', 'More actions')} aria-haspopup="menu" onClick={open}><MoreHorizontal size={15} /></button>}
            items={[
              ...(tab === 'props' ? [{ label: <><FileText size={13} />{tr('Documentazione', 'Documentation')}</>, onClick: () => setTab('docs') }] : []),
              ...(onReadData ? [{ label: <><Rows3 size={13} />{tr('Leggi dati…', 'Read data…')}</>, onClick: onReadData }] : []),
              'sep', { label: <><Trash2 size={13} />{tr('Elimina tabella', 'Delete table')}</>, danger: true, onClick: onDelete }]} />
          <button className="icon-btn sm" aria-label={tr('Chiudi pannello', 'Close panel')} title={tr('Chiudi (Esc)', 'Close (Esc)')} onClick={onClose}><X size={15} /></button>
        </div>
        <Field key={`${key}.comment.${t.comment ?? ''}`} className="cell insp-comment" label={tr('Commento tabella', 'Table comment')} placeholder={tr('Aggiungi un commento', 'Add a comment')} value={t.comment ?? ''}
          onCommit={(v) => onOps(m({ kind: 'Model', op: 'SetComment', table: q, column: null, comment: v || null }), `${key}.comment`)} />
        {caps.native_options && nativeOptions(t).length > 0 && <div style={{ display: 'flex', flexWrap: 'wrap', gap: 4, padding: '4px 5px 0' }} role="group" aria-label={tr('Opzioni della tabella', 'Options of the table')}><Native of={t} /></div>}
        {t.annotations.filter((a) => a.raw.startsWith('@prior ')).slice(0, 1).map((a) => (
          <div key={a.raw} className="faint" style={{ fontSize: 11, padding: '2px 5px 0' }}>{tr('nome precedente ', 'previous name ')}<span className="mono">{a.raw.slice(7)}</span></div>
        ))}
      </div>
      {tab === 'docs' ? (
        <div className="insp-body">
          <button className="link" style={{ alignSelf: 'flex-start' }} onClick={() => setTab('props')}><ChevronLeft size={14} />{tr('Torna alle colonne', 'Back to the columns')}</button>
          <TableDoc compact table={t} tables={tables} usages={usages} onGo={onGo}
            onComment={(table, column, comment) => onOps(m({ kind: 'Model', op: 'SetComment', table: table.name, column, comment: comment || null }), `${key}.doc.${column ?? ''}`)} />
        </div>
      ) : (
      <div className="insp-body">
        {err && <div className="field-err" role="alert">{err}</div>}
        {issues.length > 0 && (
          <section aria-label={tr('Problemi', 'Problems')}>
            <div className="sub-h" style={{ marginBottom: 8 }}>{tr('Problemi ', 'Problems ')}<span className="n">{issues.length}</span></div>
            <div style={{ display: 'grid', gap: 6 }}>
              {issues.map((i) => {
                const [Icon, color] = SEVERITY[i.severity];
                const col = i.object && i.object.startsWith(`${key}.`) ? i.object.slice(key.length + 1) : undefined;
                const column = col && t.columns.some((c) => c.name === col) ? col : undefined;
                const target = column ? t.columns.find((c) => c.name === column)! : t;
                const fixType = i.fix && column && (i.code === 'unknown-type' || i.code === 'fk-type-mismatch');
                return (
                  <div key={`${i.code}:${i.object}:${i.message}`} className="issue" style={{ borderColor: color }}>
                    <Icon size={13} color={color} style={{ flex: 'none', marginTop: 2 }} />
                    <div style={{ flex: 1 }}>
                      <div>{i.message}</div>
                      <div style={{ display: 'flex', gap: 8, marginTop: 6 }}>
                        {fixType && <button className="btn" style={{ height: 24 }} onClick={() => alter(column!, { data_type: i.fix! }, 'type')}>{tr('Usa ', 'Use ')}{i.fix}</button>}
                        {i.severity !== 'Error' && (
                          <button className="link" title={tr('Aggiunge @lint-ignore {0}', 'Adds @lint-ignore {0}', i.code)} onClick={() => run(m({ kind: 'Model', op: 'SetAnnotations', table: q, column: column ?? null, annotations: [...target.annotations, { raw: `@lint-ignore ${i.code}` }] }))}>{tr('Ignora', 'Ignore')}</button>
                        )}
                      </div>
                    </div>
                  </div>
                );
              })}
            </div>
          </section>
        )}
        <section aria-label={tr('Colonne', 'Columns')}>
          <div className="insp-sec"><span className="sub-h">{tr('Colonne ', 'Columns ')}<span className="n">{t.columns.length}</span></span>
            <button className="icon-btn sm" aria-label={tr('Aggiungi colonna', 'Add column')} title={tr('Aggiungi colonna', 'Add column')}
              onClick={() => run(m({ kind: 'Model', op: 'AddColumn', table: q, column: column(freeName(tr('colonna', 'column'), t.columns.map((c) => c.name)), textType(caps)), position: null }))}><Plus size={15} /></button>
          </div>
          {t.columns.map((c) => (
            <div key={c.name} className={`col${openCol === c.name ? ' open' : ''}`}>
              <div className="cols-grid row">
                <span className="muted">{pk.has(c.name) ? <KeyRound size={12} aria-label={tr('Chiave primaria', 'Primary key')} /> : fkCols.has(c.name) ? <Link2 size={12} aria-label={tr('Chiave esterna', 'Foreign key')} /> : null}</span>
                <Field key={`${key}.${c.name}.name`} className="cell" label={tr('Nome colonna {0}', 'Column name {0}', c.name)} onError={setErr} value={c.name}
                  validate={(v) => nameError(v, t.columns.filter((x) => x !== c).map((x) => x.name), caps.max_name)}
                  onCommit={(v) => onOps(m({ kind: 'Model', op: 'RenameColumn', table: q, column: c.name, new_name: v }))} />
                <Field key={`${key}.${c.name}.type.${c.data_type}`} className={`cell ty${issues.some((i) => i.object === `${key}.${c.name}` && i.code === 'unknown-type') ? ' bad' : ''}`} label={tr('Tipo {0}', 'Type {0}', c.name)} onError={setErr} value={c.data_type} list="pg-types"
                  validate={(v) => (v.trim() || caps.types.includes('') ? undefined : tr('Il tipo è obbligatorio.', 'The type is required.'))} onCommit={(v) => alter(c.name, { data_type: v }, 'type')} />
                <button className={`nn${c.not_null ? ' on' : ''}`} role="checkbox" aria-checked={c.not_null} aria-label={`Not null ${c.name}`} title={c.not_null ? tr('Obbligatoria (NOT NULL): clic per renderla facoltativa', 'Required (NOT NULL): click to make it optional') : tr('Facoltativa: clic per renderla obbligatoria (NOT NULL)', 'Optional: click to make it required (NOT NULL)')}
                  onClick={() => run(m({ kind: 'Model', op: 'AlterColumn', table: q, column: c.name, update: { data_type: null, not_null: !c.not_null, default: null, identity: null, comment: null } }))}>NN</button>
                <button className={`nn more${c.identity != null || c.default ? ' on' : ''}`} aria-expanded={openCol === c.name} aria-label={tr('Altro su {0}', 'More about {0}', c.name)}
                  title={c.identity != null ? tr('Numerata in automatico (identity)', 'Numbered automatically (identity)') : c.default ? tr('Valore predefinito: {0}', 'Default value: {0}', c.default) : caps.identity ? tr('Valore predefinito, numerazione automatica, elimina', 'Default value, automatic numbering, delete') : tr('Valore predefinito, elimina', 'Default value, delete')}
                  onClick={() => setOpenCol(openCol === c.name ? undefined : c.name)}>{c.identity != null ? 'ID' : c.default ? 'DF' : <MoreHorizontal size={13} />}</button>
              </div>
              {openCol === c.name && (
                <div className="col-more">
                  <label>{tr('Valore predefinito', 'Default value')}
                    <Field key={`${key}.${c.name}.default.${c.default ?? ''}`} className="input mono" label={`Default ${c.name}`} onError={setErr} value={c.default ?? ''} placeholder={tr('nessuno', 'none')}
                      onCommit={(v) => alter(c.name, { default: v.trim() ? { kind: 'Set', value: v } : { kind: 'Clear' } }, 'default')} /></label>
                  {caps.native_options && nativeOptions(c).length > 0 && <div style={{ display: 'flex', flexWrap: 'wrap', gap: 4 }} role="group" aria-label={tr('Opzioni di {0}', 'Options of {0}', c.name)}><Native of={c} /></div>}
                  <div className="col-more-r">
                    {caps.identity && <label title="GENERATED BY DEFAULT AS IDENTITY"><input type="checkbox" className="check" aria-label={`Identity ${c.name}`} checked={c.identity != null}
                      onChange={(e) => run(m({ kind: 'Model', op: 'AlterColumn', table: q, column: c.name, update: { data_type: null, not_null: null, default: null, identity: e.target.checked ? { kind: 'Set', value: 'ByDefault' } : { kind: 'Clear' }, comment: null } }))} />{tr('Numerazione automatica', 'Automatic numbering')}</label>}
                    <button className="link danger" aria-label={tr('Elimina colonna {0}', 'Delete column {0}', c.name)} onClick={() => run(m({ kind: 'Model', op: 'DropColumn', table: q, column: c.name }))}><Trash2 size={12} />{tr('Elimina colonna', 'Delete column')}</button>
                  </div>
                </div>
              )}
            </div>
          ))}
          <datalist id="pg-types">{caps.types.filter(Boolean).map((x) => <option key={x} value={x} />)}</datalist>
        </section>

        <section aria-label={tr('Relazioni', 'Relationships')}>
          <div className="insp-sec"><span className="sub-h">{tr('Relazioni ', 'Relationships ')}<span className="n">{t.foreign_keys.length}</span></span>
            <button className="icon-btn sm" aria-label={tr('Aggiungi relazione', 'Add relationship')} title={tr('Aggiungi relazione (chiave esterna)', 'Add relationship (foreign key)')} disabled={!targets.length || !t.columns.length}
              onClick={() => setFkForm(fkTo(tkey(targets.find((x) => x !== t) ?? targets[0])))}><Plus size={15} /></button>
          </div>
          <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
            
            {t.foreign_keys.map((fk) => (
              <div key={fk.name} className="rel">
                <button className="rel-t" aria-expanded={openFk === fk.name} aria-label={tr('Relazione {0}', 'Relationship {0}', fk.name)} onClick={() => setOpenFk(openFk === fk.name ? undefined : fk.name)}>
                  <span className="mono">{fk.columns.join(', ')} <span className="faint">→</span> {shown(qkey(fk.ref_table))}</span>
                  <span className="muted">{cardinality(t, fk) === '1:1' ? tr('Uno a uno', 'One to one') : tr('Molti a uno', 'Many to one')}{tr(' · alla cancellazione: ', ' · on delete: ')}{ACTIONS.find(([a]) => a === fk.on_delete)![1]}</span>
                </button>
                {openFk === fk.name && <div className="rel-more">
                <div className="mono faint" style={{ fontSize: 11 }}>{fk.name} · ({refColumns(fk.ref_columns, tables.find((x) => qkey(x.name) === qkey(fk.ref_table))).join(', ')})</div>
                <div style={{ display: 'flex', flexWrap: 'wrap', alignItems: 'center', gap: 8, marginTop: 8, fontSize: 11.5 }} className="muted">
                  {(['on_delete', 'on_update'] as const).map((k) => (
                    <label key={k} style={{ display: 'flex', alignItems: 'center', gap: 6, whiteSpace: 'nowrap' }}>
                      {k === 'on_delete' ? 'ON DELETE' : 'ON UPDATE'}
                      <Select label={tr('{0} di {1}', '{0} of {1}', k === 'on_delete' ? 'ON DELETE' : 'ON UPDATE', fk.name)} value={fk[k]} options={ACTIONS.map(([value, label]) => ({ value, label }))}
                        onChange={(v) => replaceFk(fk, { [k]: v })} />
                    </label>
                  ))}
                </div>
                {(() => {
                  const card = cardinality(t, fk), lock = cardinalityLock(t, fk);
                  const set = (want: Cardinality) => {
                    const r = cardinalityOps(tables, t, fk, want);
                    if ('error' in r) setErr(r.error);
                    else if (r.ops.length) void run(r.ops);
                  };
                  return (
                    <div style={{ display: 'flex', alignItems: 'center', gap: 8, marginTop: 8, fontSize: 11.5 }} className="muted">
                      {tr('Cardinalità', 'Cardinality')}
                      <div className="seg" role="radiogroup" aria-label={tr('Cardinalità di {0}', 'Cardinality of {0}', fk.name)} title={lock}>
                        {(['1:1', 'N:1'] as const).map((c) => (
                          <button key={c} role="radio" aria-checked={card === c} className={card === c ? 'on' : ''} disabled={!!lock && c !== card} onClick={() => set(c)}>{c}</button>
                        ))}
                      </div>
                    </div>
                  );
                })()}
                <button className="link danger" style={{ marginTop: 10 }} aria-label={tr('Elimina chiave {0}', 'Delete key {0}', fk.name)}
                  onClick={() => run(m({ kind: 'Model', op: 'DropForeignKey', table: q, name: fk.name }))}><Trash2 size={12} />{tr('Elimina relazione', 'Delete relationship')}</button>
                </div>}
              </div>
            ))}
            {fkForm && (
              <div className="box inline-form" style={{ borderTop: '1px solid var(--border)' }}>
                {fkForm.cols.map((col, i) => (
                  <Select key={fkKey[i]} label={fkKey.length === 1 ? tr('Colonna', 'Column') : tr('Colonna per {0}', 'Column for {0}', fkKey[i])} value={col}
                    options={[...(col ? [] : [{ value: '', label: '—' }]), ...t.columns.map((c) => ({ value: c.name, label: c.name }))]}
                    onChange={(v) => setFkForm({ ...fkForm, cols: fkForm.cols.map((c, j) => (j === i ? v : c)) })} />
                ))}
                <span className="faint">→</span>
                <Select label={tr('Tabella riferita', 'Referenced table')} value={fkForm.ref}
                  options={targets.map((x) => ({ value: tkey(x), label: `${shown(tkey(x))}.${pkColumns(x).length === 1 ? pkColumns(x)[0] : `(${pkColumns(x).join(', ')})`}` }))}
                  onChange={(ref) => setFkForm(fkTo(ref, fkForm.cols[0] || undefined))} />
                {!fkReady && <div className="faint" style={{ flexBasis: '100%' }}>{tr('Scegli una colonna diversa per ogni colonna della chiave.', 'Choose a different column for each column of the key.')}</div>}
                <span className="spacer" />
                <button className="btn" style={{ height: 26 }} onClick={() => setFkForm(null)}>{tr('Annulla', 'Cancel')}</button>
                <button className="btn primary" style={{ height: 26 }} disabled={!fkReady} onClick={async () => {
                  const target = targets.find((x) => tkey(x) === fkForm.ref)!;
                  await run(m({ kind: 'Model', op: 'AddForeignKey', table: q, foreign_key: {
                    name: freeName(`${q.name}_${fkForm.cols.join('_')}_fkey`, taken(t)), columns: fkForm.cols, ref_table: target.name, ref_columns: fkKey,
                    on_delete: 'NoAction', on_update: 'NoAction', match_full: false, deferrable: false, initially_deferred: false, not_valid: false, annotations: [],
                  } }));
                  setFkForm(null);
                }}>{tr('Aggiungi', 'Add')}</button>
              </div>
            )}
          </div>
        </section>

        <div className="folds">
        <Fold {...fold('Vincoli', tr('Vincoli', 'Constraints'))} count={t.constraints.length}>
          <div className="box">
            {t.constraints.length === 0 && <div className="list-row faint" style={{ fontFamily: 'var(--sans)' }}>{tr('Nessun vincolo', 'No constraints')}</div>}
            {t.constraints.map((c) => {
              const [kind, detail] = 'PrimaryKey' in c.kind ? ['PRIMARY KEY', c.kind.PrimaryKey.columns.join(', ')]
                : 'Unique' in c.kind ? ['UNIQUE', c.kind.Unique.columns.join(', ')] : ['CHECK', c.kind.Check.expr];
              return (
                <div key={c.name} className="list-row">
                  <span>{c.name} <span className="muted">({detail})</span>{caps.native_options && <> <Native of={c} /></>}</span>
                  <span className="k" style={{ marginLeft: 'auto', fontSize: 10.5 }}>{kind}</span>
                  <button className="icon-btn" style={{ width: 22, height: 22 }} aria-label={tr('Elimina vincolo {0}', 'Delete constraint {0}', c.name)}
                    onClick={() => run(m({ kind: 'Model', op: 'DropConstraint', table: q, name: c.name }))}><Trash2 size={12} /></button>
                </div>
              );
            })}
          </div>
        </Fold>

        <Fold {...fold('Indici', tr('Indici', 'Indexes'))} count={t.indexes.length}
          action={!ixForm && <button className="icon-btn sm" aria-label={tr('Nuovo indice', 'New index')} title={tr('Nuovo indice', 'New index')} onClick={() => setIxForm({ cols: [], unique: false })}><Plus size={15} /></button>}>
          <div className="box">
            {t.indexes.length === 0 && !ixForm && <div className="list-row faint" style={{ fontFamily: 'var(--sans)' }}>{tr('Nessun indice', 'No indexes')}</div>}
            {t.indexes.map((ix) => (
              <div key={ix.name} className="list-row" title={ix.definition}>
                <span>{ix.name} <span className="muted">({ix.columns.length ? ix.columns.join(', ') : tr('espressione', 'expression')})</span></span>
                <span className="faint" style={{ marginLeft: 'auto', fontSize: 10.5 }}>{ix.unique ? 'UNIQUE' : ''}</span>
                <button className="icon-btn" style={{ width: 22, height: 22 }} aria-label={tr('Elimina indice {0}', 'Delete index {0}', ix.name)}
                  onClick={() => run(m({ kind: 'Model', op: 'DropIndex', table: q, name: ix.name }))}><Trash2 size={12} /></button>
              </div>
            ))}
            {ixForm && (
              <div className="inline-form">
                {t.columns.map((c) => (
                  <label key={c.name} className="mono" style={{ display: 'flex', alignItems: 'center', gap: 4 }}>
                    <input type="checkbox" className="check" checked={ixForm.cols.includes(c.name)}
                      onChange={(e) => setIxForm({ ...ixForm, cols: e.target.checked ? [...ixForm.cols, c.name] : ixForm.cols.filter((x) => x !== c.name) })} />{c.name}
                  </label>
                ))}
                <label style={{ display: 'flex', alignItems: 'center', gap: 4, marginLeft: 'auto' }}><input type="checkbox" className="check" checked={ixForm.unique} onChange={(e) => setIxForm({ ...ixForm, unique: e.target.checked })} />{tr('Unico', 'Unique')}</label>
                <button className="btn" style={{ height: 26 }} onClick={() => setIxForm(null)}>{tr('Annulla', 'Cancel')}</button>
                <button className="btn primary" style={{ height: 26 }} disabled={!ixForm.cols.length} onClick={async () => {
                  const name = freeName(`${q.name}_${ixForm.cols.join('_')}_${ixForm.unique ? 'key' : 'idx'}`, taken(t));
                  await run(m({ kind: 'Model', op: 'AddIndex', table: q, name, columns: ixForm.cols, unique: ixForm.unique }));
                  setIxForm(null);
                }}>{tr('Aggiungi indice', 'Add index')}</button>
              </div>
            )}
          </div>
        </Fold>

        <Fold {...fold('Annotazioni', tr('Annotazioni', 'Annotations'))} count={t.annotations.length + t.columns.reduce((n, c) => n + c.annotations.length, 0)}
          action={<Select label={tr('Annotazioni di', 'Annotations of')} value={annCol} onChange={setAnnCol}
            options={[{ value: '', label: tr('tabella', 'table') }, ...t.columns.map((c) => ({ value: c.name, label: tr('colonna {0}', 'column {0}', c.name) }))]} />}>
          {(() => {
            const col = t.columns.find((c) => c.name === annCol);
            return <Annotations key={`${key}:${annCol}`} list={col ? col.annotations : t.annotations}
              onChange={(next) => onOps(m({ kind: 'Model', op: 'SetAnnotations', table: q, column: col ? col.name : null, annotations: next }))} />;
          })()}
        </Fold>

        {diagram && (diagram.entity ? (
          <Fold {...fold('Nel diagramma', tr('Nel diagramma', 'In the diagram'))} label={tr('Nel diagramma {0}', 'In the diagram {0}', diagram.name)} count={diagram.entity.columns ? tr('{0} di {1} colonne', '{0} of {1} columns', diagram.entity.columns.length, t.columns.length) : undefined}>
              <div className="box" style={{ padding: 10, display: 'grid', gap: 8 }}>
                <div style={{ display: 'flex', alignItems: 'center', gap: 8, fontSize: 12 }}>
                  {tr('Colonne visibili', 'Visible columns')}
                  {diagram.entity.columns && <button className="link" style={{ marginLeft: 'auto' }} onClick={() => diagram.onColumns(null)}>{tr('Tutte', 'All')}</button>}
                </div>
                <div style={{ display: 'flex', flexWrap: 'wrap', gap: '4px 12px' }}>
                  {t.columns.map((c) => {
                    const shown = !diagram.entity!.columns || diagram.entity!.columns.includes(c.name);
                    return (
                      <label key={c.name} className="mono" style={{ display: 'flex', alignItems: 'center', gap: 4, fontSize: 11.5 }}>
                        <input type="checkbox" className="check" checked={shown} onChange={(e) => {
                          const cur = diagram.entity!.columns ?? t.columns.map((x) => x.name);
                          const next = e.target.checked ? t.columns.map((x) => x.name).filter((n) => n === c.name || cur.includes(n)) : cur.filter((n) => n !== c.name);
                          diagram.onColumns(next.length === t.columns.length ? null : next);
                        }} />{c.name}
                      </label>
                    );
                  })}
                </div>
                <button className="btn" style={{ justifySelf: 'start' }} onClick={diagram.onRemove}>{tr('Togli dal diagramma', 'Remove from the diagram')}</button>
              </div>
          </Fold>
        ) : <section aria-label={tr('Nel diagramma', 'In the diagram')} className="fold" style={{ padding: '10px 0' }}><button className="btn" onClick={diagram.onAdd}><Plus size={14} />{tr('Aggiungi al diagramma ', 'Add to the diagram ')}{diagram.name}</button></section>)}

        <Fold {...fold('Usato da', tr('Usato da', 'Used by'))} count={usages?.length}>
          <div className="box">
            {!usages && <div className="list-row faint">…</div>}
            {usages?.length === 0 && <div className="list-row faint" style={{ fontFamily: 'var(--sans)' }}>{tr('Nessun uso', 'Not used')}</div>}
            {usages?.map((u, i) => (
              <div key={i} className="list-row" title={u.detail}>
                <span className="muted" style={{ fontFamily: 'var(--sans)', minWidth: 120 }}>{USAGE_LABEL()[u.kind] ?? u.kind}</span>
                <span className="mono" style={{ overflow: 'hidden', textOverflow: 'ellipsis' }}>{shown(u.object)}{u.detail && u.kind !== 'trigger' ? <span className="faint"> · {u.detail}</span> : null}</span>
              </div>
            ))}
          </div>
        </Fold>
        </div>
      </div>
      )}
    </aside>
  );
}
