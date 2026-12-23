import { ArrowRight, FileInput, FilePlus2, FolderOpen, GitBranch, History, Network, X } from 'lucide-react';
import { schemaColor } from '../lib/model';

interface Props {
  onCreate: () => void;
  onOpen: () => void;
  onImportDbs: () => void;
  onClone?: () => void;
  recent?: { path: string; name: string }[];
  onReopen?: (path: string) => void;
  onForget?: (path: string) => void;
  error?: string;
}

export function EmptyState({ onCreate, onOpen, onImportDbs, onClone, recent, onReopen, onForget, error }: Props) {
  return (
    <main className="canvas">
      <div className="empty">
        <div className="start">
          <section className="start-intro">
            <div className="start-kicker">Benvenuto</div>
            <h1>Modella il tuo database.<br />Tienilo allineato.</h1>
            <p>Un Progetto è una cartella con lo Schema SQL e i Diagrammi, pronta per Git. Disegni il modello, poi lo confronti e lo sincronizzi con il database.</p>
            <ol className="start-steps">
              {['Crea o apri un Progetto', 'Disegna le tabelle in un diagramma', 'Collega un database e sincronizza'].map((s, i) => <li key={s} style={{ animationDelay: `${120 + i * 70}ms` }}><span>{i + 1}</span>{s}</li>)}
            </ol>
            {onClone && <button className="link" onClick={onClone}><GitBranch size={15} />Clona da Git…</button>}
          </section>
          <section className="start-main">
            {error && <div className="field-err" role="alert">{error}</div>}
            <div className="start-cards">
              <button className="start-card primary" onClick={onCreate}>
                <span className="start-ico"><FilePlus2 size={20} /></span>
                <b>Nuovo Progetto</b>
                <span>Scegli una cartella: vengono creati <span className="mono">open-schema.yaml</span>, <span className="mono">schema/</span> e <span className="mono">diagrams/</span>.</span>
              </button>
              <button className="start-card" onClick={onOpen}>
                <span className="start-ico"><FolderOpen size={20} /></span>
                <b>Apri Progetto</b>
                <span>Una cartella che contiene <span className="mono">open-schema.yaml</span>.</span>
              </button>
            </div>
            <button className="start-card wide" onClick={onImportDbs}>
              <span className="start-ico"><FileInput size={18} /></span>
              <span style={{ flex: 1 }}><b>Importa da DbSchema</b><br /><span>Un modello <span className="mono">.dbs</span> PostgreSQL diventa un nuovo Progetto in una cartella vuota.</span></span>
              <ArrowRight size={16} />
            </button>
            {recent && recent.length > 0 && onReopen && (
              <div className="start-recent" role="list" aria-label="Progetti recenti">
                <div className="group-h"><History size={13} /> Progetti recenti</div>
                {recent.map((r, i) => (
                  <div key={r.path} role="listitem" className="start-rec" style={{ animationDelay: `${300 + i * 60}ms` }}>
                    <button className="start-rec-open" onClick={() => onReopen(r.path)} title={r.path} aria-label={`Apri ${r.name}`}>
                      <span className="start-rec-ico" style={{ color: schemaColor(r.name) }}><Network size={16} /></span>
                      <span className="start-rec-txt"><b>{r.name}</b><span className="mono">{r.path}</span></span>
                    </button>
                    {onForget && <button className="icon-btn start-rec-x" aria-label={`Togli ${r.name} dall'elenco`} title="Togli dall'elenco (non cancella nulla)" onClick={() => onForget(r.path)}><X size={14} /></button>}
                  </div>
                ))}
              </div>
            )}
          </section>
        </div>
      </div>
    </main>
  );
}
