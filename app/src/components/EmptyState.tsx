import { FileInput, FilePlus2, FolderOpen, History } from 'lucide-react';
import { Logo } from './Logo';

interface Props {
  onCreate: () => void;
  onOpen: () => void;
  onImportDbs: () => void;
  onClone?: () => void;
  recent?: string;
  onReopen?: () => void;
  error?: string;
}

export function EmptyState({ onCreate, onOpen, onImportDbs, onClone, recent, onReopen, error }: Props) {
  const card = { padding: 16, background: 'var(--panel)', textAlign: 'left', display: 'flex', flexDirection: 'column', gap: 8, alignItems: 'flex-start' } as const;
  return (
    <main className="canvas">
      <div className="empty">
        <div style={{ width: 760, textAlign: 'center' }}>
          <div style={{ width: 64, margin: '0 auto 18px' }}><Logo size={64} /></div>
          <h1 style={{ fontSize: 18, fontWeight: 600, margin: 0 }}>Nessun Progetto aperto</h1>
          <p className="muted" style={{ fontSize: 13, lineHeight: 1.6, margin: '8px auto 24px', maxWidth: 440 }}>
            Un Progetto è una cartella con lo Schema SQL (un file per tabella) e i Diagrammi, pronta per Git.
          </p>
          {error && <div className="field-err" role="alert" style={{ marginBottom: 16 }}>{error}</div>}
          <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr 1fr', gap: 12, textAlign: 'left' }}>
            <button className="box" style={card} onClick={onCreate}>
              <FilePlus2 size={18} color="var(--accent)" />
              <b style={{ fontSize: 13 }}>Nuovo Progetto</b>
              <span className="muted" style={{ fontSize: 12, lineHeight: 1.5 }}>Scegli una cartella: vengono creati <span className="mono">open-schema.yaml</span>, <span className="mono">schema/</span> e <span className="mono">diagrams/</span>.</span>
            </button>
            <button className="box" style={card} onClick={onOpen}>
              <FolderOpen size={18} color="var(--accent)" />
              <b style={{ fontSize: 13 }}>Apri Progetto</b>
              <span className="muted" style={{ fontSize: 12, lineHeight: 1.5 }}>Una cartella che contiene <span className="mono">open-schema.yaml</span>.</span>
            </button>
            <button className="box" style={card} onClick={onImportDbs}>
              <FileInput size={18} color="var(--accent)" />
              <b style={{ fontSize: 13 }}>Importa da DbSchema</b>
              <span className="muted" style={{ fontSize: 12, lineHeight: 1.5 }}>Un modello <span className="mono">.dbs</span> PostgreSQL diventa un nuovo Progetto in una cartella vuota.</span>
            </button>
          </div>
          {onClone && <button className="link" style={{ marginTop: 18, marginRight: 18 }} onClick={onClone}>Clona da Git…</button>}
          {recent && onReopen && (
            <button className="link" style={{ marginTop: 18 }} onClick={onReopen}><History size={13} />Riapri <span className="mono">{recent}</span></button>
          )}
        </div>
      </div>
    </main>
  );
}
