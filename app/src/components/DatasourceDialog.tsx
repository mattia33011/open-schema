import { useState, type ReactNode } from 'react';
import { ChevronRight, FilePlus2, FolderOpen, Plus } from 'lucide-react';
import type { Datasource, Dialect, DialectInfo } from '../api/bindings';
import { core, errorText, pickFile, type DatasourcesView, type TestReport } from '../api/core';
import { datasourceOf, envDot, formOf, placeOf, SSL_MODES, type Form } from '../lib/datasource';
import { ConfirmDialog, Dialog, Select } from './ui';
import { tr } from '../lib/lang';

const SSL_HELP = (): Record<string, string> => ({ disable: tr('nessuna cifratura', 'no encryption'), prefer: tr('cifra se il server lo permette', 'encrypt if the server allows it'), require: tr('cifra sempre, senza verificare il certificato', 'always encrypt, without verifying the certificate'), 'verify-ca': tr('verifica il certificato, non il nome', 'verify the certificate, not the name'), 'verify-full': tr('verifica certificato e nome', 'verify certificate and name') });

/** Fields few need: closed, with their value beside the title, unless they already hold something. */
function More({ title, value, open: initial, children }: { title: string; value: string; open: boolean; children: ReactNode }) {
  const [open, setOpen] = useState(initial);
  return (
    <section className="ds-more">
      <button type="button" className="ds-more-h" aria-expanded={open} onClick={() => setOpen(!open)}><ChevronRight size={14} className="faint" aria-hidden />{title}<span className="muted">{value}</span></button>
      {open && <div className="ds-more-b">{children}</div>}
    </section>
  );
}

/** Datasource configuration (SPEC §5.1): the list, the form, the password, "Test connessione" and the link with the Project environments. */
export function DatasourceDialog({ view, dialects, project, onChange, onEnvironments, onClose }: { view: DatasourcesView; dialects: DialectInfo[]; /** The dialect of the Project. */ project: Dialect; onChange: (v: DatasourcesView) => void; onEnvironments: () => void; onClose: () => void }) {
  const [sel, setSel] = useState<string | null>(view.datasources[0]?.id ?? null); // null = new
  const [form, setForm] = useState<Form>(() => formOf(view.datasources[0], project));
  const [password, setPassword] = useState('');
  const [savePw, setSavePw] = useState(!!view.datasources[0]?.keyring);
  const envOf = (id?: string | null) => (id && view.environments.find((e) => e.datasource === id)?.name) || '';
  const [envName, setEnvName] = useState(() => envOf(view.datasources[0]?.id));
  const [error, setError] = useState<string>();
  const [report, setReport] = useState<TestReport | { error: string }>();
  const [busy, setBusy] = useState(false);
  const [asking, setAsking] = useState(false);
  const saved = view.datasources.find((d) => d.id === sel);
  const kind = dialects.find((d) => d.id === form.dialect);
  const server = kind?.capabilities.source !== 'file', roles = kind?.capabilities.roles ?? true, schemas = kind?.capabilities.schemas ?? true;

  const filtered = form.ignore_owner || form.ignore_grants || [form.roles, form.include, form.exclude].some((v) => !!v.trim());

  const pick = (d?: Datasource) => { setSel(d?.id ?? null); setForm(formOf(d, project)); setPassword(''); setSavePw(!!d?.keyring); setEnvName(envOf(d?.id)); setError(undefined); setReport(undefined); };
  const set = <K extends keyof Form>(k: K, v: Form[K]) => setForm({ ...form, [k]: v });
  const run = async (f: () => Promise<void>) => {
    setBusy(true);
    setError(undefined);
    try { await f(); } catch (e) { setError(errorText(e)); } finally { setBusy(false); }
  };
  const built = () => { const d = datasourceOf(form, saved, server); if (typeof d === 'string') throw d; return d; };

  const save = () => run(async () => {
    const d = built();
    const v = await core.dsSave(d, sel);
    onChange(v);
    setSel(d.id);
    if (envName !== envOf(sel)) onChange(await core.targetSet(envName || envOf(sel), envName ? d.id : null));
    // "Salva password": a typed password goes to the keyring; unticked, a stored one is removed.
    if (savePw && password) { onChange(await core.dsPassword(d.id, password)); setPassword(''); }
    else if (!savePw && saved?.keyring) onChange(await core.dsPassword(d.id, null));
  });
  const remove = () => run(async () => { onChange(await core.dsDelete(sel!)); pick(view.datasources.find((d) => d.id !== sel)); });
  const test = () => run(async () => {
    setReport(undefined);
    try { setReport(await core.dsTest(built(), password || null)); } catch (e) { setReport({ error: errorText(e) }); }
  });

  const file = (choose: () => Promise<string | null>) => run(async () => {
    const path = await choose();
    if (path) { setForm((f) => ({ ...f, path })); setReport(undefined); }
  });

  const text = (k: keyof Form, label: string, extra: { placeholder?: string; mono?: boolean } = {}) => (
    <label><div className="field-l">{label}</div>
      <input className={`input${extra.mono ? ' mono' : ''}`} aria-label={label} placeholder={extra.placeholder} spellCheck={false} value={form[k] as string} onChange={(e) => set(k, e.target.value as never)} /></label>
  );
  const flag = (k: keyof Form, label: string, hint?: string) => (
    <div>
      <label className="row"><input type="checkbox" className="check" checked={form[k] as boolean} onChange={(e) => set(k, e.target.checked as never)} />{label}</label>
      {hint && <div className="hint" style={{ marginLeft: 23 }}>{hint}</div>}
    </div>
  );
  const area = (k: keyof Form, label: string, placeholder: string) => (
    <label><div className="field-l">{label}</div>
      <textarea className="input mono" aria-label={label} placeholder={placeholder} spellCheck={false} value={form[k] as string} onChange={(e) => set(k, e.target.value as never)} /></label>
  );

  return (
    <Dialog width={940} title="Datasource" onClose={onClose}
      sub={tr('Le connessioni a {0}. Il Progetto sceglie quale usare per ogni ambiente; la configurazione resta sul tuo computer, fuori dal Progetto.', 'The connections to {0}. The Project chooses which one each environment uses; the configuration stays on your computer, outside the Project.', dialects.map((d) => d.label).join(', '))}
      footer={<>
        <span className="faint mono" style={{ fontSize: 11, flex: 1, minWidth: 0, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }} title={view.path}>{view.path}</span>
        {error && <span className="field-err" role="alert" style={{ margin: 0 }}>{error}</span>}
        {/* The actions stay in the footer, always on screen, however long the form is. */}
        {saved && <button className="btn danger" disabled={busy} onClick={() => setAsking(true)}>{tr('Elimina…', 'Delete…')}</button>}
        <button className="btn" disabled={busy} onClick={test}>{server ? tr('Test connessione', 'Test connection') : tr('Controlla file', 'Check file')}</button>
        <button className="btn primary" disabled={busy} onClick={save}>{tr('Salva', 'Save')}</button>
        <span className="vsep" aria-hidden />
        <button className="btn" onClick={onClose}>{tr('Chiudi', 'Close')}</button>
      </>}>
      <div className="ds-grid">
        <div className="ds-list" role="list" aria-label="Datasource">
          {view.datasources.map((d) => (
            <button key={d.id} role="listitem" className={`btn ds-row${d.id === sel ? ' on' : ''}`} aria-current={d.id === sel} onClick={() => pick(d)}>
              <span className="ds-name">{d.name || d.id}</span>
              <span className="ds-where">{view.environments.filter((e) => e.datasource === d.id).map((e) => <span key={e.name} className="dot" style={{ background: envDot(e) }} title={e.name} />)}{placeOf(d)}</span>
            </button>
          ))}
          <button className="btn" onClick={() => pick()}><Plus size={13} />{tr('Aggiungi', 'Add')}</button>
        </div>
        <div className="ds-form">
          <div className="group-h">{tr('Connessione', 'Connection')}</div>
          <div className="two">{text('id', 'Id', { mono: true, placeholder: 'shop-dev' })}{text('name', tr('Nome', 'Name'), { placeholder: tr('Shop (sviluppo)', 'Shop (development)') })}</div>
          {dialects.length > 1 && (
            <label><div className="field-l">{tr('Tipo di database', 'Kind of database')}</div>
              {saved ? <div>{kind?.label ?? form.dialect}</div>
                : <Select label={tr('Tipo di database', 'Kind of database')} value={form.dialect} options={dialects.map((d) => ({ value: d.id, label: d.label }))} onChange={(v) => set('dialect', v)} className="input" style={{ width: '100%' }} />}</label>
          )}
          {!server && <div>
            {text('path', tr('File del database', 'Database file'), { mono: true, placeholder: '~/data/shop.db' })}
            <div style={{ display: 'flex', gap: 8, marginTop: 8 }}>
              <button className="btn" disabled={busy} onClick={() => file(() => pickFile(tr('File del database', 'Database file')))}><FolderOpen size={13} />{tr('Scegli file…', 'Choose file…')}</button>
              <button className="btn" disabled={busy} onClick={() => file(core.dsCreateFile)}><FilePlus2 size={13} />{tr('Crea nuovo…', 'Create new…')}</button>
            </div>
          </div>}
          {server && <>
          <div className="two">{text('host', 'Host', { mono: true })}{text('port', tr('Porta', 'Port'), { mono: true })}</div>
          <div className="two">{text('database', 'Database', { mono: true })}{text('user', tr('Utente', 'User'), { mono: true })}</div>
          <div className="two">
            <label><div className="field-l">Password</div>
              <input className="input" type="password" autoComplete="new-password" aria-label="Password" placeholder={saved?.keyring ? tr('Salvata', 'Saved') : ''} value={password} onChange={(e) => setPassword(e.target.value)} /></label>
            <label className="row" style={{ alignSelf: 'end', paddingBottom: 6 }}><input type="checkbox" className="check" checked={savePw} onChange={(e) => setSavePw(e.target.checked)} />{tr('Salva password', 'Save password')}</label>
          </div>
          <div className="hint" style={{ marginTop: -6 }}>{tr('Non viene mai mostrata né scritta nel Progetto. In alternativa funzionano ', 'It is never shown nor written in the Project. These work too: ')}<span className="mono">~/.pgpass</span>{tr(' e la variabile ', ' and the variable ')}<span className="mono">OPEN_SCHEMA_PASSWORD_{(form.id || 'ID').toUpperCase().replace(/-/g, '_')}</span>{tr('. «Test connessione» usa la password digitata senza salvarla.', '. “Test connection” uses the typed password without saving it.')}</div>
          </>}
          {report && (
            <div className="report" ref={(el) => el?.scrollIntoView({ block: 'nearest' })} role="status" aria-label={tr('Esito del test', 'Test result')}>
              {'error' in report ? <span className="field-err" style={{ margin: 0 }}>{report.error}</span> : <>
                <b style={{ color: 'var(--green)' }}>{server ? tr('Connessione riuscita.', 'Connection successful.') : tr('Il file si apre.', 'The file opens.')}</b> {kind?.label} {report.version} · {report.latency_ms}{server ? <>{tr(' ms · utente ', ' ms · user ')}<span className="mono">{report.user}</span>
                {report.superuser ? ' (superuser)' : ''} · {report.can_create ? tr('può creare schemi', 'can create schemas') : tr('non può creare schemi', 'cannot create schemas')} · {report.read_only ? tr('sessione in sola lettura', 'read-only session') : tr('sessione in scrittura', 'read-write session')} · {report.ssl ? tr('SSL attivo', 'SSL on') : tr('senza SSL', 'without SSL')}</> : ' ms'}
                {report.warnings?.map((w) => <div key={w} style={{ color: 'var(--yellow)', marginTop: 6 }}>{w}</div>)}
              </>}
            </div>
          )}
          {/* An environment uses only datasources of the Project's kind of database. */}
          {(form.dialect === project || envOf(sel)) && <section>
            <div className="group-h">{tr('Ambiente', 'Environment')}</div>
            <div className="ds-env">
              <Select label={tr('Ambiente', 'Environment')} className="input" value={envName} options={[{ value: '', label: tr('(nessuno)', '(none)') }, ...view.environments.map((e) => {
                const now = e.datasource && e.datasource !== sel ? view.datasources.find((d) => d.id === e.datasource) : undefined;
                return { value: e.name, label: now ? tr('{0} (ora usa {1})', '{0} (now uses {1})', e.name, now.name || now.id) : e.name };
              })]} onChange={setEnvName} style={{ width: '100%' }} />
              <button className="btn" onClick={onEnvironments}>{tr('Gestisci ambienti…', 'Manage environments…')}</button>
            </div>
          </section>}
          <section>
            <div className="group-h">{tr('Uso', 'Use')}</div>
            <div className="ds-flags">
              {flag('read_only', tr('Sola lettura', 'Read only'), tr('Sincronizza e Confronta funzionano; Applica è disabilitato per questo datasource.', 'Synchronize and Compare work; Apply is disabled for this datasource.'))}
              {flag('ai_access', tr('Accesso agli agent AI', 'Access for AI agents'), tr('Spento di default: se acceso, i coding agent collegati possono chiedere confronto e piano di questo database (mai eseguirli). Lo schema resta leggibile da loro.', 'Off by default: when on, connected coding agents can ask for the comparison and the plan of this database (never run them). They can read its schema.'))}
            </div>
          </section>
          {server && <More key={`ssl:${sel}`} title={tr('SSL e tunnel SSH', 'SSL and SSH tunnel')} value={[`SSL ${form.ssl}`, ...(form.ssh ? [tr('tunnel SSH', 'SSH tunnel')] : [])].join(' · ')} open={form.ssl !== 'prefer' || form.ssh || !!form.ssl_root_cert}>
          <div className="two">
            <div><div className="field-l">SSL</div>
              <Select label="SSL" value={form.ssl} options={SSL_MODES.map((m) => ({ value: m, label: m }))} onChange={(v) => set('ssl', v)} className="input" style={{ width: '100%' }} />
              <div className="hint">{SSL_HELP()[form.ssl]}</div></div>
            {text('ssl_root_cert', tr('Certificato radice (opzionale)', 'Root certificate (optional)'), { mono: true, placeholder: tr('/percorso/root.crt', '/path/root.crt') })}
          </div>
          {flag('ssh', tr('Connetti tramite tunnel SSH', 'Connect through an SSH tunnel'))}
          {form.ssh && <div className="two" style={{ gridTemplateColumns: '2fr 1fr 1fr' }}>{text('ssh_host', tr('Host SSH', 'SSH host'), { mono: true })}{text('ssh_user', tr('Utente SSH', 'SSH user'), { mono: true })}{text('ssh_port', tr('Porta SSH', 'SSH port'), { mono: true })}</div>}
          </More>}
          <More key={`filters:${sel}`} title={roles ? tr('Ruoli e filtri', 'Roles and filters') : tr('Filtri', 'Filters')} value={filtered ? '' : tr('nessuno', 'none')} open={filtered}>
          {roles && <>
          {area('roles', tr('Mappa dei ruoli (logico = reale)', 'Role map (logical = actual)'), 'app_owner = shop_dev_owner')}
          <div className="two">{flag('ignore_owner', tr('Ignora i proprietari', 'Ignore owners'))}{flag('ignore_grants', tr('Ignora i permessi (GRANT)', 'Ignore permissions (GRANT)'))}</div>
          </>}
          <div className="two">{area('include', tr('Includi (un glob per riga)', 'Include (one glob per line)'), schemas ? 'public.*' : 'shop_*')}{area('exclude', tr('Escludi (un glob per riga)', 'Exclude (one glob per line)'), schemas ? 'public.tmp_*' : 'tmp_*')}</div>
          </More>
        </div>
      </div>
      {asking && <ConfirmDialog title={tr('Eliminare il datasource {0}?', 'Delete the datasource {0}?', sel ?? '')} confirmLabel={tr('Elimina', 'Delete')} danger body={tr('Viene tolto anche dal portachiavi e dagli ambienti che lo usano. Il database non viene toccato.', 'It is also removed from the keychain and from the environments that use it. The database is not touched.')} onConfirm={() => void remove()} onClose={() => setAsking(false)} />}
    </Dialog>
  );
}
