import { describe, expect, it } from 'vitest';
import base from '../../src-tauri/tauri.conf.json';
import macos from '../../src-tauri/tauri.macos.conf.json';
import { isMac } from './platform';

describe('isMac', () => {
  it('knows the web view of macOS from those of Windows and Linux', () => {
    expect(isMac('Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko)')).toBe(true);
    expect(isMac('Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Edg/140.0')).toBe(false);
    expect(isMac('Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15 (KHTML, like Gecko)')).toBe(false);
  });
});

describe('the window on macOS', () => {
  // The platform file replaces the whole list of windows (JSON Merge Patch): what it does not repeat is lost.
  it('differs from the other platforms only in its title bar', () => {
    expect(macos.app.windows).toEqual(base.app.windows.map((w) => ({ ...w, decorations: true, titleBarStyle: 'Overlay', hiddenTitle: true, trafficLightPosition: { x: 26, y: 39 } })));
    expect(base.app.windows.every((w) => w.decorations === false)).toBe(true);
  });
});
