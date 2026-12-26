import { useEffect, useState } from 'react';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { Copy, Minus, Square, X } from 'lucide-react';
import { tr } from '../lib/lang';
import { hasSystemButtons, inTauri } from './windowChrome';

/** Minimize / maximize / close for the undecorated Tauri window. Renders nothing in a plain browser, nor on macOS. */
export function WindowControls() {
  const own = inTauri() && !hasSystemButtons();
  const [maximized, setMaximized] = useState(false);

  useEffect(() => {
    if (!own) return;
    const win = getCurrentWindow();
    win.isMaximized().then(setMaximized);
    const off = win.onResized(() => win.isMaximized().then(setMaximized));
    return () => { off.then((f) => f()); };
  }, [own]);

  if (!own) return null;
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
