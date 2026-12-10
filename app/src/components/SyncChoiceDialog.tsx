import { ArrowDownToLine, ArrowUpFromLine } from 'lucide-react';
import { Dialog } from './ui';

/** The single "Sincronizza" entry: which way to go, before choosing the objects. */
export function SyncChoiceDialog({ onChoose, onClose }: { onChoose: (way: 'sync' | 'apply') => void; onClose: () => void }) {
  return (
    <Dialog width={520} title="Sincronizza" sub="Scegli la direzione. Poi sceglierai gli oggetti, schema per schema." onClose={onClose}
      footer={<><span className="spacer" /><button className="btn" onClick={onClose}>Annulla</button></>}>
      <div className="dlg-body" style={{ display: 'grid', gap: 10 }}>
        <button className="btn" style={{ justifyContent: 'flex-start', padding: 14, height: 'auto', textAlign: 'left' }} onClick={() => onChoose('sync')}>
          <ArrowDownToLine size={18} /><span><b>Importa nel Progetto dal database</b><div className="muted">Porta nel Progetto le modifiche trovate nel database.</div></span>
        </button>
        <button className="btn" style={{ justifyContent: 'flex-start', padding: 14, height: 'auto', textAlign: 'left' }} onClick={() => onChoose('apply')}>
          <ArrowUpFromLine size={18} /><span><b>Importa nel database dal Progetto</b><div className="muted">Applica al database le modifiche del Progetto (script DDL).</div></span>
        </button>
      </div>
    </Dialog>
  );
}
