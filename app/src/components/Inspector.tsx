import { useState } from 'react';
import { CircleAlert, Eye, Info, KeyRound, Link2, MoreHorizontal, Plus, Table2, Trash2, TriangleAlert, X } from 'lucide-react';
import type { Annotation, ColumnUpdate, Entity, FkAction, ForeignKey, Issue, Op, QName, Table, Usage } from '../api/bindings';
import { column, fkColumns, freeName, nameError, pkColumns, qkey, refColumns, tkey } from '../lib/model';
import { Field, Menu, Select } from './ui';
import { cardinality, cardinalityLock, cardinalityOps, type Cardinality } from '../lib/links';
import { TableDoc } from './Docs';

const ACTIONS: [FkAction, string][] = [['NoAction', 'NO ACTION'], ['Restrict', 'RESTRICT'], ['Cascade', 'CASCADE'], ['SetNull', 'SET NULL'], ['SetDefault', 'SET DEFAULT']];
const PG_TYPES = ['bigint', 'integer', 'smallint', 'numeric', 'real', 'double precision', 'varchar(255)', 'char(1)', 'text', 'boolean', 'date', 'time', 'timestamp', 'timestamptz', 'interval', 'uuid', 'jsonb', 'bytea', 'text[]'];

interface Props {
  table: Table;
  tables: Table[];
  schemas: string[];
  autoFocusName?: boolean;
  /** `key` groups consecutive edits of one field into one undo step. Resolves to an error message, if any. */
  onOps: (ops: Op[], key?: string) => Promise<string | undefined>;
  onDelete: () => void;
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
const USAGE_LABEL: Record<string, string> = { 'fk-in': 'Chiave esterna da', 'fk-out': 'Chiave esterna verso', index: 'Indice', check: 'Vincolo', trigger: 'Trigger', view: 'Vista', function: 'Funzione (possibile uso)', diagram: 'Diagramma' };

/** Annotation lines (`@key value`) of a table or a column: edit, add, remove. */
function Annotations({ list, onChange }: { list: Annotation[]; onChange: (next: Annotation[]) => Promise<string | undefined> }) {
  const [draft, setDraft] = useState('');
  const add = async () => { if (draft.trim() && !(await onChange([...list, { raw: draft.trim() }]))) setDraft(''); };
  return (
    <div className="box">
      {list.map((a, i) => (
        <div key={`${i}:${a.raw}`} className="list-row">
          <Field className="cell mono" label={`Annotazione ${a.raw}`} value={a.raw} style={{ flex: 1 }}
            validate={(v) => (v.trim().startsWith('@') ? undefined : 'Un\'annotazione inizia con @, es. @note testo')}
            onCommit={(v) => onChange(list.map((x, j) => (j === i ? { raw: v.trim() } : x)))} />
          <button className="icon-btn" style={{ width: 22, height: 22 }} aria-label={`Elimina annotazione ${a.raw}`} onClick={() => onChange(list.filter((_, j) => j !== i))}><X size={12} /></button>
        </div>
      ))}
      <div className="list-row">
        <input className="cell mono" style={{ flex: 1 }} aria-label="Nuova annotazione" placeholder="@note testo · @flag red · @lint-ignore regola" value={draft}
          onChange={(e) => setDraft(e.target.value)} onKeyDown={(e) => { if (e.key === 'Enter') { e.preventDefault(); void add(); } }} />
        <button className="link" disabled={!draft.trim().startsWith('@')} onClick={add}><Plus size={13} />Aggiungi</button>
      </div>
    </div>
  );
}

export function Inspector({ table: t, tables, schemas, autoFocusName, onOps, onDelete, onReadData, onRename, issues, usages, diagram, onGo }: Props) {
  const [annCol, setAnnCol] = useState('');
  const [tab, setTab] = useState<'props' | 'docs'>('props');
  const key = tkey(t);
  const q = t.name;
  const [err, setErr] = useState<string>();
  const [fkForm, setFkForm] = useState<{ col: string; ref: string } | null>(null);
  const [ixForm, setIxForm] = useState<{ cols: string[]; unique: boolean } | null>(null);
  const pk = new Set(pkColumns(t));
  const fkCols = new Set(fkColumns(t));
  const run = async (ops: Op[], k?: string) => setErr(await onOps(ops, k));
  const m = (op: Op) => [op];
  const alter = (col: string, update: Partial<ColumnUpdate>, field: string) =>
    onOps(m({ kind: 'Model', op: 'AlterColumn', table: q, column: col, update: { data_type: null, not_null: null, default: null, identity: null, comment: null, ...update } }), `${key}.${col}.${field}`);
  const targets = tables.filter((x) => pkColumns(x).length);
  const taken = (x: Table) => [...x.constraints.map((c) => c.name), ...x.foreign_keys.map((f) => f.name), ...x.indexes.map((i) => i.name)];
  const replaceFk = (fk: ForeignKey, patch: Partial<ForeignKey>) =>
    run([{ kind: 'Model', op: 'DropForeignKey', table: q, name: fk.name }, { kind: 'Model', op: 'AddForeignKey', table: q, foreign_key: { ...fk, ...patch } }]);

  return (
    <aside className="inspector" aria-label="Proprietà tabella">
      <div className="insp-h">
        <Table2 size={16} className="muted" style={{ marginTop: 3 }} />
        <div style={{ flex: 1, minWidth: 0 }}>
          <div className="sub-h" style={{ fontSize: 10 }}>Tabella</div>
          <div className="mono" style={{ fontWeight: 600, fontSize: 14, marginTop: 2, overflow: 'hidden', textOverflow: 'ellipsis' }}>{key}</div>
          {t.annotations.filter((a) => a.raw.startsWith('@prior ')).slice(0, 1).map((a) => (
            <div key={a.raw} className="faint" style={{ fontSize: 11, marginTop: 2 }}>nome precedente <span className="mono">{a.raw.slice(7)}</span></div>
          ))}
        </div>
        <span className="mono" style={{ fontSize: 11, padding: '3px 7px', border: '1px solid var(--border-strong)', borderRadius: 4 }}>PostgreSQL</span>
        <Menu align="right" trigger={(open) => <button className="icon-btn" aria-label="Altre azioni" onClick={open}><MoreHorizontal size={15} /></button>}
          items={[...(onReadData ? [{ label: 'Leggi dati…', onClick: onReadData }] : []), { label: <><Trash2 size={13} />Elimina tabella</>, danger: true, onClick: onDelete }]} />
      </div>
      <div className="seg" role="tablist" aria-label="Pannello" style={{ margin: '0 16px 4px', alignSelf: 'flex-start' }}>
        {([['props', 'Proprietà'], ['docs', 'Documentazione']] as const).map(([v, label]) => (
          <button key={v} role="tab" aria-selected={tab === v} className={tab === v ? 'on' : ''} onClick={() => setTab(v)}>{label}</button>
        ))}
      </div>
      {tab === 'docs' ? (
        <div className="insp-body">
          <TableDoc compact table={t} tables={tables} usages={usages} onGo={onGo}
            onComment={(table, column, comment) => onOps(m({ kind: 'Model', op: 'SetComment', table: table.name, column, comment: comment || null }), `${key}.doc.${column ?? ''}`)} />
        </div>
      ) : (
      <div className="insp-body">
        {err && <div className="field-err" role="alert">{err}</div>}
        <div style={{ display: 'grid', gridTemplateColumns: '1fr 120px', gap: 10 }}>
          <label><div className="field-l">Nome</div>
            <Field key={key} className="input mono" label="Nome tabella" value={q.name} autoFocus={autoFocusName}
              validate={(v) => nameError(v, tables.filter((x) => x.name.schema === q.schema && x !== t).map((x) => x.name.name))}
              revertOnError onCommit={(v) => onRename({ schema: q.schema, name: v })} />
          </label>
          <label><div className="field-l">Schema</div>
            <Select className="input mono" label="Schema" value={q.schema} options={schemas.map((s) => ({ value: s, label: s }))}
              onChange={async (v) => setErr(await onRename({ schema: v, name: q.name }))} />
          </label>
        </div>
        {issues.length > 0 && (
          <section aria-label="Problemi">
            <div className="sub-h" style={{ marginBottom: 8 }}>Problemi <span className="n">{issues.length}</span></div>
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
                        {fixType && <button className="btn" style={{ height: 24 }} onClick={() => alter(column!, { data_type: i.fix! }, 'type')}>Usa {i.fix}</button>}
                        {i.severity !== 'Error' && (
                          <button className="link" title={`Aggiunge @lint-ignore ${i.code}`} onClick={() => run(m({ kind: 'Model', op: 'SetAnnotations', table: q, column: column ?? null, annotations: [...target.annotations, { raw: `@lint-ignore ${i.code}` }] }))}>Ignora</button>
                        )}
                      </div>
                    </div>
                  </div>
                );
              })}
            </div>
          </section>
        )}
        <label><div className="field-l">Commento</div>
          <Field key={`${key}.comment.${t.comment ?? ''}`} className="input" label="Commento tabella" value={t.comment ?? ''}
            onCommit={(v) => onOps(m({ kind: 'Model', op: 'SetComment', table: q, column: null, comment: v || null }), `${key}.comment`)} />
        </label>

        <div>
          <div className="grp-h" style={{ display: 'flex', alignItems: 'center', marginBottom: 8 }}>
            <span className="sub-h">Colonne <span className="n">{t.columns.length}</span></span>
            <button className="link hover-act" style={{ marginLeft: 'auto' }}
              onClick={() => run(m({ kind: 'Model', op: 'AddColumn', table: q, column: column(freeName('colonna', t.columns.map((c) => c.name)), 'text'), position: null }))}>
              <Plus size={13} />Aggiungi
            </button>
          </div>
          <div className="box">
            <div className="cols-grid head"><span>PK</span><span>Nome</span><span>Tipo</span><span>NN</span><span>Default</span><span>ID</span><span /></div>
            {t.columns.map((c) => (
              <div key={c.name} className="cols-grid row">
                <span className="muted">{pk.has(c.name) ? <KeyRound size={12} /> : fkCols.has(c.name) ? <Link2 size={12} /> : null}</span>
                <Field key={`${key}.${c.name}.name`} className="cell" label={`Nome colonna ${c.name}`} onError={setErr} value={c.name}
                  validate={(v) => nameError(v, t.columns.filter((x) => x !== c).map((x) => x.name))}
                  onCommit={(v) => onOps(m({ kind: 'Model', op: 'RenameColumn', table: q, column: c.name, new_name: v }))} />
                <Field key={`${key}.${c.name}.type.${c.data_type}`} className={`cell ty${issues.some((i) => i.object === `${key}.${c.name}` && i.code === 'unknown-type') ? ' bad' : ''}`} label={`Tipo ${c.name}`} onError={setErr} value={c.data_type} list="pg-types"
                  validate={(v) => (v.trim() ? undefined : 'Il tipo è obbligatorio.')} onCommit={(v) => alter(c.name, { data_type: v }, 'type')} />
                <input type="checkbox" className="check" aria-label={`Not null ${c.name}`} checked={c.not_null}
                  onChange={(e) => run(m({ kind: 'Model', op: 'AlterColumn', table: q, column: c.name, update: { data_type: null, not_null: e.target.checked, default: null, identity: null, comment: null } }))} />
                <Field key={`${key}.${c.name}.default.${c.default ?? ''}`} className="cell" label={`Default ${c.name}`} onError={setErr} value={c.default ?? ''} placeholder="—" style={{ color: 'var(--str)' }}
                  onCommit={(v) => alter(c.name, { default: v.trim() ? { kind: 'Set', value: v } : { kind: 'Clear' } }, 'default')} />
                <input type="checkbox" className="check" aria-label={`Identity ${c.name}`} title="GENERATED BY DEFAULT AS IDENTITY" checked={c.identity != null}
                  onChange={(e) => run(m({ kind: 'Model', op: 'AlterColumn', table: q, column: c.name, update: { data_type: null, not_null: null, default: null, identity: e.target.checked ? { kind: 'Set', value: 'ByDefault' } : { kind: 'Clear' }, comment: null } }))} />
                <button className="icon-btn row-del" style={{ width: 20, height: 20 }} aria-label={`Elimina colonna ${c.name}`} title="Elimina colonna"
                  onClick={() => run(m({ kind: 'Model', op: 'DropColumn', table: q, column: c.name }))}><Trash2 size={12} /></button>
              </div>
            ))}
          </div>
          <datalist id="pg-types">{PG_TYPES.map((x) => <option key={x} value={x} />)}</datalist>
        </div>

        <div>
          <div className="sub-h" style={{ marginBottom: 8 }}>Vincoli <span className="n">{t.constraints.length}</span></div>
          <div className="box">
            {t.constraints.length === 0 && <div className="list-row faint" style={{ fontFamily: 'var(--sans)' }}>Nessun vincolo</div>}
            {t.constraints.map((c) => {
              const [kind, detail] = 'PrimaryKey' in c.kind ? ['PRIMARY KEY', c.kind.PrimaryKey.columns.join(', ')]
                : 'Unique' in c.kind ? ['UNIQUE', c.kind.Unique.columns.join(', ')] : ['CHECK', c.kind.Check.expr];
              return (
                <div key={c.name} className="list-row">
                  <span>{c.name} <span className="muted">({detail})</span></span>
                  <span className="k" style={{ marginLeft: 'auto', fontSize: 10.5 }}>{kind}</span>
                  <button className="icon-btn" style={{ width: 22, height: 22 }} aria-label={`Elimina vincolo ${c.name}`}
                    onClick={() => run(m({ kind: 'Model', op: 'DropConstraint', table: q, name: c.name }))}><Trash2 size={12} /></button>
                </div>
              );
            })}
          </div>
        </div>

        <div>
          <div className="grp-h" style={{ display: 'flex', alignItems: 'center', marginBottom: 8 }}>
            <span className="sub-h">Indici <span className="n">{t.indexes.length}</span></span>
            <button className="link hover-act" style={{ marginLeft: 'auto' }} onClick={() => setIxForm({ cols: [], unique: false })}><Plus size={13} />Aggiungi</button>
          </div>
          <div className="box">
            {t.indexes.length === 0 && !ixForm && <div className="list-row faint" style={{ fontFamily: 'var(--sans)' }}>Nessun indice</div>}
            {t.indexes.map((ix) => (
              <div key={ix.name} className="list-row" title={ix.definition}>
                <span>{ix.name} <span className="muted">({ix.columns.length ? ix.columns.join(', ') : 'espressione'})</span></span>
                <span className="faint" style={{ marginLeft: 'auto', fontSize: 10.5 }}>{ix.unique ? 'UNIQUE' : ''}</span>
                <button className="icon-btn" style={{ width: 22, height: 22 }} aria-label={`Elimina indice ${ix.name}`}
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
                <label style={{ display: 'flex', alignItems: 'center', gap: 4, marginLeft: 'auto' }}><input type="checkbox" className="check" checked={ixForm.unique} onChange={(e) => setIxForm({ ...ixForm, unique: e.target.checked })} />Unico</label>
                <button className="btn" style={{ height: 26 }} onClick={() => setIxForm(null)}>Annulla</button>
                <button className="btn primary" style={{ height: 26 }} disabled={!ixForm.cols.length} onClick={async () => {
                  const name = freeName(`${q.name}_${ixForm.cols.join('_')}_${ixForm.unique ? 'key' : 'idx'}`, taken(t));
                  await run(m({ kind: 'Model', op: 'AddIndex', table: q, name, columns: ixForm.cols, unique: ixForm.unique }));
                  setIxForm(null);
                }}>Aggiungi indice</button>
              </div>
            )}
          </div>
        </div>

        <div>
          <div className="grp-h" style={{ display: 'flex', alignItems: 'center', marginBottom: 8 }}>
            <span className="sub-h">Chiavi esterne <span className="n">{t.foreign_keys.length}</span></span>
            <button className="link hover-act" style={{ marginLeft: 'auto' }} disabled={!targets.length || !t.columns.length}
              onClick={() => setFkForm({ col: t.columns.find((c) => !pk.has(c.name))?.name ?? t.columns[0].name, ref: tkey(targets.find((x) => x !== t) ?? targets[0]) })}>
              <Plus size={13} />Aggiungi
            </button>
          </div>
          <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
            {t.foreign_keys.length === 0 && !fkForm && <div className="box list-row faint">Nessuna chiave esterna</div>}
            {t.foreign_keys.map((fk) => (
              <div key={fk.name} className="box" style={{ padding: '10px 10px' }}>
                <div className="mono" style={{ fontSize: 11.5, display: 'flex', alignItems: 'center' }}>
                  <span>{fk.columns.join(', ')} <span className="faint">→</span> {qkey(fk.ref_table)}({refColumns(fk.ref_columns, tables.find((x) => qkey(x.name) === qkey(fk.ref_table))).join(', ')})</span>
                  <button className="icon-btn" style={{ width: 22, height: 22, marginLeft: 'auto' }} aria-label={`Elimina chiave ${fk.name}`}
                    onClick={() => run(m({ kind: 'Model', op: 'DropForeignKey', table: q, name: fk.name }))}><Trash2 size={12} /></button>
                </div>
                <div style={{ display: 'flex', alignItems: 'center', gap: 8, marginTop: 8, fontSize: 11.5 }} className="muted">
                  {(['on_delete', 'on_update'] as const).map((k) => (
                    <label key={k} style={{ display: 'flex', alignItems: 'center', gap: 6, whiteSpace: 'nowrap' }}>
                      {k === 'on_delete' ? 'ON DELETE' : 'ON UPDATE'}
                      <Select label={`${k === 'on_delete' ? 'ON DELETE' : 'ON UPDATE'} di ${fk.name}`} value={fk[k]} options={ACTIONS.map(([value, label]) => ({ value, label }))}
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
                      Cardinalità
                      <div className="seg" role="radiogroup" aria-label={`Cardinalità di ${fk.name}`} title={lock}>
                        {(['1:1', 'N:1'] as const).map((c) => (
                          <button key={c} role="radio" aria-checked={card === c} className={card === c ? 'on' : ''} disabled={!!lock && c !== card} onClick={() => set(c)}>{c}</button>
                        ))}
                      </div>
                    </div>
                  );
                })()}
              </div>
            ))}
            {fkForm && (
              <div className="box inline-form" style={{ borderTop: '1px solid var(--border)' }}>
                <Select label="Colonna" value={fkForm.col} options={t.columns.map((c) => ({ value: c.name, label: c.name }))} onChange={(col) => setFkForm({ ...fkForm, col })} />
                <span className="faint">→</span>
                <Select label="Tabella riferita" value={fkForm.ref} options={targets.map((x) => ({ value: tkey(x), label: `${tkey(x)}.${pkColumns(x)[0]}` }))} onChange={(ref) => setFkForm({ ...fkForm, ref })} />
                <span className="spacer" />
                <button className="btn" style={{ height: 26 }} onClick={() => setFkForm(null)}>Annulla</button>
                <button className="btn primary" style={{ height: 26 }} onClick={async () => {
                  const target = targets.find((x) => tkey(x) === fkForm.ref)!;
                  const refCols = pkColumns(target).slice(0, 1);
                  await run(m({ kind: 'Model', op: 'AddForeignKey', table: q, foreign_key: {
                    name: freeName(`${q.name}_${fkForm.col}_fkey`, taken(t)), columns: [fkForm.col], ref_table: target.name, ref_columns: refCols,
                    on_delete: 'NoAction', on_update: 'NoAction', match_full: false, deferrable: false, initially_deferred: false, not_valid: false, annotations: [],
                  } }));
                  setFkForm(null);
                }}>Aggiungi</button>
              </div>
            )}
          </div>
        </div>

        <section aria-label="Annotazioni">
          <div style={{ display: 'flex', alignItems: 'center', marginBottom: 8, gap: 8 }}>
            <span className="sub-h">Annotazioni</span>
            <Select label="Annotazioni di" style={{ marginLeft: 'auto' }} value={annCol} onChange={setAnnCol}
              options={[{ value: '', label: 'tabella' }, ...t.columns.map((c) => ({ value: c.name, label: `colonna ${c.name}` }))]} />
          </div>
          {(() => {
            const col = t.columns.find((c) => c.name === annCol);
            return <Annotations key={`${key}:${annCol}`} list={col ? col.annotations : t.annotations}
              onChange={(next) => onOps(m({ kind: 'Model', op: 'SetAnnotations', table: q, column: col ? col.name : null, annotations: next }))} />;
          })()}
        </section>

        {diagram && (
          <section aria-label="Nel diagramma">
            <div className="sub-h" style={{ marginBottom: 8 }}>Diagramma {diagram.name}</div>
            {diagram.entity ? (
              <div className="box" style={{ padding: 10, display: 'grid', gap: 8 }}>
                <div style={{ display: 'flex', alignItems: 'center', gap: 8, fontSize: 12 }}>
                  <Eye size={13} className="muted" />Colonne visibili
                  {diagram.entity.columns && <button className="link" style={{ marginLeft: 'auto' }} onClick={() => diagram.onColumns(null)}>Tutte</button>}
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
                <button className="btn" style={{ justifySelf: 'start' }} onClick={diagram.onRemove}>Togli dal diagramma</button>
              </div>
            ) : <button className="btn" onClick={diagram.onAdd}><Plus size={14} />Aggiungi al diagramma</button>}
          </section>
        )}

        <section aria-label="Usato da">
          <div className="sub-h" style={{ marginBottom: 8 }}>Usato da {usages && <span className="n">{usages.length}</span>}</div>
          <div className="box">
            {!usages && <div className="list-row faint">…</div>}
            {usages?.length === 0 && <div className="list-row faint" style={{ fontFamily: 'var(--sans)' }}>Nessun uso</div>}
            {usages?.map((u, i) => (
              <div key={i} className="list-row" title={u.detail}>
                <span className="muted" style={{ fontFamily: 'var(--sans)', minWidth: 120 }}>{USAGE_LABEL[u.kind] ?? u.kind}</span>
                <span className="mono" style={{ overflow: 'hidden', textOverflow: 'ellipsis' }}>{u.object}{u.detail && u.kind !== 'trigger' ? <span className="faint"> · {u.detail}</span> : null}</span>
              </div>
            ))}
          </div>
        </section>
      </div>
      )}
    </aside>
  );
}
