import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import '../styles.css';
import type { ExportDoc } from '../api/bindings';
import { ExportPage } from './ExportPage';
import { knownLang, showLang, tr } from '../lib/lang';
import { showSchemas } from '../lib/names';

// The Rust export fills the empty script tag in export.html with the document as JSON.
const doc: ExportDoc | null = JSON.parse(document.getElementById('os-data')!.textContent || 'null');

// The page speaks the language chosen by who exported it.
showLang(knownLang(doc?.lang));
showSchemas(!doc?.plain_names);

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    {doc ? <div style={{ height: '100%', display: 'flex', flexDirection: 'column' }}><ExportPage doc={doc} /></div> : <p className="faint" style={{ padding: 16 }}>{tr('Nessun dato', 'No data')}</p>}
  </StrictMode>,
);
