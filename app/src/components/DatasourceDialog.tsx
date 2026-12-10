import { useState } from 'react';
import { Plus } from 'lucide-react';
import type { Datasource } from '../api/bindings';
import { core, errorText, type DatasourcesView, type TestReport } from '../api/core';
import { datasourceOf, envDot, formOf, SSL_MODES, type Form } from '../lib/datasource';
import { ConfirmDialog, Dialog, Select } from './ui';

const SSL_HELP: Record<string, string> = { disable: 'nessuna cifratura', prefer: 'cifra se il server lo permette', require: 'cifra sempre, senza verificare il certificato', 'verify-ca': 'verifica il certificato, non il nome', 'verify-full': 'verifica certificato e nome' };

/** Datasource configuration (SPEC §5.1): the list, the form, the password, "Test connessione" and the link with the Project environments. */
export function DatasourceDialog({ view, onChange, onClose }: { view: DatasourcesView; onChange: (v: DatasourcesView) => void; onClose: () => void }) {
  const [sel, setSel] = useState<string | null>(view.datasources[0]?.id ?? null); // null = new
  const [form, setForm] = useState<Form>(() => formOf(view.datasources[0]));
  const [password, setPassword] = useState('');
  const [savePw, setSavePw] = useState(!!view.datasources[0]?.keyring);
  const [error, setError] = useState<string>();
  const [report, setReport] = useState<TestReport | { error: string }>();
  const [busy, setBusy] = useState(false);
  const [asking, setAsking] = useState(false);
  const saved = view.datasources.find((d) => d.id === sel);

  const pick = (d?: Datasource) => { setSel(d?.id ?? null); setForm(formOf(d)); setPassword(''); setSavePw(!!d?.keyring); setError(undefined); setReport(undefined); };
  const set = <K extends keyof Form>(k: K, v: Form[K]) => setForm({ ...form, [k]: v });
  const run = async (f: () => Promise<void>) => {
    setBusy(true);
    setError(undefined);
    try { await f(); } catch (e) { setError(errorText(e)); } finally { setBusy(false); }
  };
  const built = () => { const d = datasourceOf(form, saved); if (typeof d === 'string') throw d; return d; };

  const save = () => run(async () => {
    const d = built();
    const v = await core.dsSave(d, sel);
    onChange(v);
    setSel(d.id);
    // "Salva password": a typed password goes to the keyring; unticked, a stored one is removed.
    if (savePw && password) { onChange(await core.dsPassword(d.id, password)); setPassword(''); }
    else if (!savePw && saved?.keyring) onChange(await core.dsPassword(d.id, null));
  });
  const remove = () => run(async () => { onChange(await core.dsDelete(sel!)); pick(view.datasources.find((d) => d.id !== sel)); });
  const test = () => run(async () => {
    setReport(undefined);
    try { setReport(await core.dsTest(built(), password || null)); } catch (e) { setReport({ error: errorText(e) }); }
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
      sub="Le connessioni a PostgreSQL. Il Progetto sceglie quale usare per ogni ambiente; la configurazione resta sul tuo computer, fuori dal Progetto."
      footer={<>
        <span className="faint mono" style={{ fontSize: 11, flex: 1, minWidth: 0, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }} title={view.path}>{view.path}</span>
        {error && <span className="field-err" role="alert" style={{ margin: 0 }}>{error}</span>}
        {/* The actions stay in the footer, always on screen, however long the form is. */}
        {saved && <button className="btn danger" disabled={busy} onClick={() => setAsking(true)}>Elimina…</button>}
        <button className="btn" disabled={busy} onClick={test}>Test connessione</button>
        <button className="btn primary" disabled={busy} onClick={save}>Salva</button>
        <span className="vsep" aria-hidden />
        <button className="btn" onClick={onClose}>Chiudi</button>
      </>}>
      <div className="ds-grid">
        <div className="ds-list" role="list" aria-label="Datasource">
          {view.datasources.map((d) => (
            <button key={d.id} role="listitem" className={`btn ds-row${d.id === sel ? ' on' : ''}`} aria-current={d.id === sel} onClick={() => pick(d)}>
              <span className={`conn${d.keyring ? ' on' : ''}`} aria-hidden />{d.name || d.id}
            </button>
          ))}
          <button className="btn" onClick={() => pick()}><Plus size={13} />Aggiungi</button>
        </div>
        <div className="ds-form">
          <div className="two">{text('id', 'Id', { mono: true, placeholder: 'shop-dev' })}{text('name', 'Nome', { placeholder: 'Shop (sviluppo)' })}</div>
          <div className="two">{text('host', 'Host', { mono: true })}{text('port', 'Porta', { mono: true })}</div>
          <div className="two">{text('database', 'Database', { mono: true })}{text('user', 'Utente', { mono: true })}</div>
          <div className="two">
            <label><div className="field-l">Password</div>
              <input className="input" type="password" autoComplete="new-password" aria-label="Password" placeholder={saved?.keyring ? 'Salvata' : ''} value={password} onChange={(e) => setPassword(e.target.value)} /></label>
            <label className="row" style={{ alignSelf: 'end', paddingBottom: 6 }}><input type="checkbox" className="check" checked={savePw} onChange={(e) => setSavePw(e.target.checked)} />Salva password</label>
          </div>
          <div className="hint" style={{ marginTop: -6 }}>Non viene mai mostrata né scritta nel Progetto. In alternativa funzionano <span className="mono">~/.pgpass</span> e la variabile <span className="mono">OPEN_SCHEMA_PASSWORD_{(form.id || 'ID').toUpperCase().replace(/-/g, '_')}</span>. «Test connessione» usa la password digitata senza salvarla.</div>
          <div className="two">
            <div><div className="field-l">SSL</div>
              <Select label="SSL" value={form.ssl} options={SSL_MODES.map((m) => ({ value: m, label: m }))} onChange={(v) => set('ssl', v)} className="input" style={{ width: '100%' }} />
              <div className="hint">{SSL_HELP[form.ssl]}</div></div>
            {text('ssl_root_cert', 'Certificato radice (opzionale)', { mono: true, placeholder: '/percorso/root.crt' })}
          </div>
          {flag('ssh', 'Connetti tramite tunnel SSH')}
          {form.ssh && <div className="two" style={{ gridTemplateColumns: '2fr 1fr 1fr' }}>{text('ssh_host', 'Host SSH', { mono: true })}{text('ssh_user', 'Utente SSH', { mono: true })}{text('ssh_port', 'Porta SSH', { mono: true })}</div>}
          {flag('read_only', 'Sola lettura', 'Sincronizza e Confronta funzionano; Applica è disabilitato per questo datasource.')}
          {flag('ai_access', 'Accesso agli agent AI', 'Spento di default: se acceso, i coding agent collegati possono chiedere confronto e piano di questo database (mai eseguirli). Lo schema resta leggibile da loro.')}
          {area('roles', 'Mappa dei ruoli (logico = reale)', 'app_owner = shop_dev_owner')}
          <div className="two">{flag('ignore_owner', 'Ignora i proprietari')}{flag('ignore_grants', 'Ignora i permessi (GRANT)')}</div>
          <div className="two">{area('include', 'Includi (un glob per riga)', 'public.*')}{area('exclude', 'Escludi (un glob per riga)', 'public.tmp_*')}</div>
          {report && (
            <div className="report" ref={(el) => el?.scrollIntoView({ block: 'nearest' })} role="status" aria-label="Esito del test">
              {'error' in report ? <span className="field-err" style={{ margin: 0 }}>{report.error}</span> : <>
                <b style={{ color: 'var(--green)' }}>Connessione riuscita.</b> PostgreSQL {report.version} · {report.latency_ms} ms · utente <span className="mono">{report.user}</span>
                {report.superuser ? ' (superuser)' : ''} · {report.can_create ? 'può creare schemi' : 'non può creare schemi'} · {report.read_only ? 'sessione in sola lettura' : 'sessione in scrittura'} · {report.ssl ? 'SSL attivo' : 'senza SSL'}
              </>}
            </div>
          )}
          <div>
            <div className="group-h" style={{ margin: '4px 0 6px' }}>Ambienti del Progetto</div>
            {!view.environments.length && <div className="hint">Il Progetto non definisce ambienti.</div>}
            {view.environments.map((e) => (
              <div key={e.name} className="sync-row">
                <span className="dot" style={{ background: envDot(e) }} aria-hidden /><span>{e.name}</span>{e.protected && <span className="tag red">protetto</span>}
                <span className="spacer" />
                <Select label={`Datasource per ${e.name}`} value={e.datasource ?? ''} options={[{ value: '', label: '(nessuno)' }, ...view.datasources.map((d) => ({ value: d.id, label: d.name || d.id }))]}
                  onChange={(v) => void run(async () => onChange(await core.targetSet(e.name, v || null)))} style={{ minWidth: 180 }} />
              </div>
            ))}
          </div>
        </div>
      </div>
      {asking && <ConfirmDialog title={`Eliminare il datasource ${sel}?`} confirmLabel="Elimina" danger body="Viene tolto anche dal portachiavi e dagli ambienti che lo usano. Il database non viene toccato." onConfirm={() => void remove()} onClose={() => setAsking(false)} />}
    </Dialog>
  );
}
