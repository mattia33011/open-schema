import { useState } from 'react';
import { Copy } from 'lucide-react';
import { Dialog, Sql } from './ui';

/** The whole Schema SQL as one dependency-ordered script, ready to copy. */
export function DdlDialog({ script, onClose }: { script: string; onClose: () => void }) {
  const [copied, setCopied] = useState(false);
  const copy = async () => {
    await navigator.clipboard.writeText(script);
    setCopied(true);
  };
  return (
    <Dialog width={880} title="DDL completo" sub="Ordinato per dipendenze: si applica così com'è a un database PostgreSQL vuoto." onClose={onClose}
      footer={<><span className="spacer" /><button className="btn" onClick={copy}><Copy size={14} />{copied ? 'Copiato' : 'Copia'}</button><button className="btn primary" onClick={onClose}>Chiudi</button></>}>
      <pre className="code" style={{ margin: 0, padding: '14px 20px', maxHeight: '62vh', overflow: 'auto' }}>
        {script.split('\n').map((l, i) => <div key={i}><Sql text={l} /></div>)}
      </pre>
    </Dialog>
  );
}
