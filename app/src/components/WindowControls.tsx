import { useEffect, useState } from 'react';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { Copy, Minus, Square, X } from 'lucide-react';
import { tr } from '../lib/lang';

/** In Tauri; in the browser tests only when a test asks for them (`windowControls`), to measure the top bar with them. */
const inTauri = () => '__TAURI_INTERNALS__' in window && (!('__OPEN_SCHEMA_E2E__' in window) || !!(window as unknown as { __OPEN_SCHEMA_E2E__: { windowControls?: boolean } }).__OPEN_SCHEMA_E2E__.windowControls);

/** Minimize / maximize / close for the undecorated Tauri window. Renders nothing in a plain browser. */
export function WindowControls() {
  const [maximized, setMaximized] = useState(false);

  useEffect(() => {
    if (!inTauri()) return;
    const win = getCurrentWindow();
    win.isMaximized().then(setMaximized);
    const off = win.onResized(() => win.isMaximized().then(setMaximized));
    return () => { off.then((f) => f()); };
  }, []);

  if (!inTauri()) return null;
  const win = getCurrentWindow();
  return (
    <div className="win-controls">
      <button className="win-btn" aria-label={tr('Riduci a icona', 'Minimize')} onClick={() => win.minimize()}><Minus size={15} /></button>
      <button className="win-btn" aria-label={maximized ? tr('Ripristina', 'Restore') : tr('Massimizza', 'Maximize')} onClick={() => win.toggleMaximize()}>
        {maximized ? <Copy size={12} style={{ transform: 'scaleX(-1)' }} /> : <Square size={12} />}
      </button>
      <button className="win-btn close" aria-label={tr('Chiudi', 'Close')} onClick={() => win.close()}><X size={16} /></button>
    </div>
  );
}
