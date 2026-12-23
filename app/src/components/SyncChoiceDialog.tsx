import { ArrowRight, Check, Database, FolderOpen } from 'lucide-react';
import { Dialog } from './ui';

/** The single "Sincronizza" entry: which way to go, before choosing the objects. */
export function SyncChoiceDialog({ env, onChoose, onClose }: { env?: string; onChoose: (way: 'sync' | 'apply') => void; onClose: () => void }) {
  const card = (way: 'sync' | 'apply', tag: string, title: string, text: string, from: 'db' | 'project') => {
    const [A, B] = from === 'db' ? [Database, FolderOpen] : [FolderOpen, Database];
    return (
      <button className={`way${way === 'sync' ? ' main' : ''}`} onClick={() => onChoose(way)}>
        <span className="way-ico"><A size={20} /><ArrowRight size={16} className="way-arrow" /><B size={20} /></span>
        <span className="way-t"><b>{title}</b><span className="way-tag">{tag}</span><span className="muted">{text}</span></span>
      </button>
    );
  };
  return (
    <Dialog width={640} title="Sincronizza" sub="Scegli la direzione. Poi sceglierai gli oggetti, schema per schema." onClose={onClose}
      footer={<>{env && <span className="muted env-note"><span className="dot" />Ambiente {env}</span>}<span className="spacer" /><button className="btn" onClick={onClose}>Annulla</button></>}>
      <div className="dlg-body" style={{ display: 'grid', gap: 12 }}>
        {card('sync', 'Più usata', 'Importa nel Progetto dal database', 'Porta nel Progetto le modifiche trovate nel database.', 'db')}
        {card('apply', 'Genera uno script DDL', 'Importa nel database dal Progetto', 'Applica al database le modifiche del Progetto (script DDL).', 'project')}
        <div className="muted" style={{ display: 'flex', gap: 8, alignItems: 'center' }}><Check size={14} color="var(--green)" />Non cambia nulla finché non confermi l’ultimo passo.</div>
      </div>
    </Dialog>
  );
}
