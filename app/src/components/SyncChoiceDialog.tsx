import { ArrowRight, Check, Database, FolderOpen } from 'lucide-react';
import { Dialog } from './ui';
import { tr } from '../lib/lang';

/** The single "Sincronizza" entry: which way to go, before choosing the objects. */
export function SyncChoiceDialog({ env, schemas, onChoose, onClose }: { env?: string; /** The database has schemas. */ schemas: boolean; onChoose: (way: 'sync' | 'apply') => void; onClose: () => void }) {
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
    <Dialog width={640} title={tr('Sincronizza', 'Synchronize')} sub={schemas ? tr('Scegli la direzione. Poi sceglierai gli oggetti, schema per schema.', 'Choose the direction. Then you choose the objects, schema by schema.') : tr('Scegli la direzione. Poi sceglierai gli oggetti.', 'Choose the direction. Then you choose the objects.')} onClose={onClose}
      footer={<>{env && <span className="muted env-note"><span className="dot" />{tr('Ambiente ', 'Environment ')}{env}</span>}<span className="spacer" /><button className="btn" onClick={onClose}>{tr('Annulla', 'Cancel')}</button></>}>
      <div className="dlg-body" style={{ display: 'grid', gap: 12 }}>
        {card('sync', tr('Più usata', 'Most used'), tr('Importa nel Progetto dal database', 'Import into the Project from the database'), tr('Porta nel Progetto le modifiche trovate nel database.', 'Brings the changes found in the database into the Project.'), 'db')}
        {card('apply', tr('Genera uno script DDL', 'Generates a DDL script'), tr('Importa nel database dal Progetto', 'Import into the database from the Project'), tr('Applica al database le modifiche del Progetto (script DDL).', 'Applies the Project\'s changes to the database (DDL script).'), 'project')}
        <div className="muted" style={{ display: 'flex', gap: 8, alignItems: 'center' }}><Check size={14} color="var(--green)" />{tr('Non cambia nulla finché non confermi l’ultimo passo.', 'Nothing changes until you confirm the last step.')}</div>
      </div>
    </Dialog>
  );
}
