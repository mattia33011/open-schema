import type { ReactNode } from 'react';
import { ChevronDown, FileInput, FilePlus2, FolderOpen, GitBranch, Languages, Network, X } from 'lucide-react';
import { schemaColor } from '../lib/model';
import { LANGS, tr, type Lang } from '../lib/lang';
import { langItems } from './langItems';
import { Menu } from './ui';

interface Props {
  lang: Lang;
  onLang: (l: Lang) => void;
  onCreate: () => void;
  onOpen: () => void;
  onImportDbs: () => void;
  onClone?: () => void;
  recent?: { path: string; name: string }[];
  onReopen?: (path: string) => void;
  onForget?: (path: string) => void;
  error?: string;
}

export function EmptyState({ lang, onLang, onCreate, onOpen, onImportDbs, onClone, recent, onReopen, onForget, error }: Props) {
  const again = !!recent?.length && !!onReopen;
  const language = (
    <Menu align={again ? 'right' : 'left'} label={tr('Lingua', 'Language')} items={langItems(lang, onLang)}
      trigger={(open) => <button className="link" aria-label={`${tr('Lingua', 'Language')}: ${LANGS[lang]}`} aria-haspopup="menu" onClick={open}><Languages size={15} />{LANGS[lang]}<ChevronDown size={13} /></button>} />
  );
  const card = (kind: string, icon: ReactNode, title: string, text: ReactNode, onClick: () => void) => (
    <button className={`start-card ${kind}`} onClick={onClick}>
      <span className="start-ico">{icon}</span>
      <span className="start-card-t"><b>{title}</b>{text && <span>{text}</span>}</span>
    </button>
  );
  const side = again ? 'wide' : '';
  const actions = <>
    <div className="start-cards">
      {card(`primary ${side}`, <FilePlus2 size={20} />, tr('Nuovo Progetto', 'New Project'), <>{tr('Scegli una cartella: vengono creati ', 'Choose a folder: this creates ')}<span className="mono">open-schema.yaml</span>, <span className="mono">schema/</span>{tr(' e ', ' and ')}<span className="mono">diagrams/</span>.</>, onCreate)}
      {card(side, <FolderOpen size={20} />, tr('Apri Progetto', 'Open Project'), <>{tr('Una cartella che contiene ', 'A folder that contains ')}<span className="mono">open-schema.yaml</span>.</>, onOpen)}
    </div>
    {onClone && card('wide', <GitBranch size={18} />, tr('Clona da Git…', 'Clone from Git…'), undefined, onClone)}
    {card('wide', <FileInput size={18} />, tr('Importa da DbSchema', 'Import from DbSchema'), <>{tr('Un modello ', 'A PostgreSQL ')}<span className="mono">.dbs</span>{tr(' PostgreSQL diventa un nuovo Progetto in una cartella vuota.', ' model becomes a new Project in an empty folder.')}</>, onImportDbs)}
  </>;
  return (
    <main className="canvas">
      <div className="empty">
        <div className={again ? 'start again' : 'start'}>
          {again ? (
            <section className="start-recents">
              <div className="start-top"><h1>{tr('Progetti recenti', 'Recent Projects')}</h1>{language}</div>
              <div className="start-recent" role="list" aria-label={tr('Progetti recenti', 'Recent Projects')}>
                {recent.map((r, i) => (
                  <div key={r.path} role="listitem" className="start-rec" style={{ animationDelay: `${i * 50}ms` }}>
                    <button className="start-rec-open" onClick={() => onReopen(r.path)} title={r.path} aria-label={tr('Apri {0}', 'Open {0}', r.name)}>
                      <span className="start-rec-ico" style={{ color: schemaColor(r.name) }}><Network size={18} /></span>
                      <span className="start-rec-txt"><b>{r.name}</b><span className="mono">{r.path}</span></span>
                    </button>
                    {onForget && <button className="icon-btn start-rec-x" aria-label={tr('Togli {0} dall\'elenco', 'Remove {0} from the list', r.name)} title={tr('Togli dall\'elenco (non cancella nulla)', 'Remove from the list (deletes nothing)')} onClick={() => onForget(r.path)}><X size={14} /></button>}
                  </div>
                ))}
              </div>
            </section>
          ) : (
            <section className="start-intro">
              {language}
              <h1>{tr('Modella il tuo database.', 'Model your database.')}<br />{tr('Tienilo allineato.', 'Keep it aligned.')}</h1>
              <p>{tr('Un Progetto è una cartella con lo Schema SQL e i Diagrammi, pronta per Git. Disegni il modello, poi lo confronti e lo sincronizzi con il database.', 'A Project is a folder with the SQL Schema and the Diagrams, ready for Git. You draw the model, then compare it and synchronize it with the database.')}</p>
              <ol className="start-steps">
                {[tr('Crea o apri un Progetto', 'Create or open a Project'), tr('Disegna le tabelle in un diagramma', 'Draw the tables in a diagram'), tr('Collega un database e sincronizza', 'Connect a database and synchronize')].map((s, i) => <li key={s} style={{ animationDelay: `${120 + i * 70}ms` }}><span>{i + 1}</span>{s}</li>)}
              </ol>
            </section>
          )}
          <section className="start-main">
            {error && <div className="field-err" role="alert">{error}</div>}
            {actions}
          </section>
        </div>
      </div>
    </main>
  );
}
