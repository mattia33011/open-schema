import { useEffect, useState } from 'react';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { isMac } from '../lib/platform';

/** In Tauri; in the browser tests only when a test asks for them (`windowControls`), to measure the top bar with them. */
export const inTauri = () => '__TAURI_INTERNALS__' in window && (!('__OPEN_SCHEMA_E2E__' in window) || !!(window as unknown as { __OPEN_SCHEMA_E2E__: { windowControls?: boolean } }).__OPEN_SCHEMA_E2E__.windowControls);

/** On macOS the window has the system buttons over the top bar (tauri.macos.conf.json). */
export const hasSystemButtons = () => inTauri() && isMac(navigator.userAgent);

/** True while the system buttons are on the top bar, which must leave them room: in full screen they are gone. */
export function useSystemButtons() {
  const system = hasSystemButtons();
  const [fullscreen, setFullscreen] = useState(false);

  useEffect(() => {
    if (!system) return;
    const win = getCurrentWindow();
    const read = () => void win.isFullscreen().then(setFullscreen);
    read();
    const off = win.onResized(read); // entering and leaving full screen resizes the window
    return () => { off.then((f) => f()); };
  }, [system]);

  return system && !fullscreen;
}
