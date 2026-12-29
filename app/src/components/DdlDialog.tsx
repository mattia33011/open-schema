import { useState } from 'react';
import { Copy } from 'lucide-react';
import { Dialog, Sql } from './ui';
import { tr } from '../lib/lang';

/** The whole Schema SQL as one dependency-ordered script, ready to copy. */
export function DdlDialog({ script, database, onClose }: { script: string; database: string; onClose: () => void }) {
  const [copied, setCopied] = useState(false);
  const copy = async () => {
    await navigator.clipboard.writeText(script);
    setCopied(true);
  };
  return (
    <Dialog width={880} title={tr('DDL completo', 'Full DDL')} sub={tr('Ordinato per dipendenze: si applica così com\'è a un database {0} vuoto.', 'Sorted by dependency: it applies as is to an empty {0} database.', database)} onClose={onClose}
      footer={<><span className="spacer" /><button className="btn" onClick={copy}><Copy size={14} />{copied ? tr('Copiato', 'Copied') : tr('Copia', 'Copy')}</button><button className="btn primary" onClick={onClose}>{tr('Chiudi', 'Close')}</button></>}>
      <pre className="code" style={{ margin: 0, padding: '14px 20px', maxHeight: '62vh', overflow: 'auto' }}>
        {script.split('\n').map((l, i) => <div key={i}><Sql text={l} /></div>)}
      </pre>
    </Dialog>
  );
}
