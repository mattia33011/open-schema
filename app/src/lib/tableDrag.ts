/** Pointer based drag of a list row (HTML drag and drop is unreliable inside the desktop webview). */
export const DROP_TABLE = 'os-drop-table';
export type DropTable = { key: string; x: number; y: number };

/** Drags `label` after a 5 px move; the element under the pointer matching `zone` is highlighted (`drop-on`) and passed to `onDrop` (null when released elsewhere). */
export function startDrag(down: { button: number; clientX: number; clientY: number }, label: string, zone: string, onDrop: (zone: Element | null, e: PointerEvent) => void) {
  if (down.button !== 0) return;
  let ghost: HTMLDivElement | undefined;
  let lit: Element | null = null;
  const light = (el: Element | null) => { if (el !== lit) { lit?.classList.remove('drop-on'); el?.classList.add('drop-on'); lit = el; } };
  const under = (e: PointerEvent) => document.elementFromPoint(e.clientX, e.clientY)?.closest(zone) ?? null;
  const move = (e: PointerEvent) => {
    if (!ghost) {
      if (Math.hypot(e.clientX - down.clientX, e.clientY - down.clientY) < 5) return;
      ghost = document.createElement('div');
      ghost.className = 'drag-ghost';
      ghost.textContent = label;
      document.body.append(ghost);
      document.body.style.userSelect = 'none';
    }
    ghost.style.transform = `translate(${e.clientX + 12}px, ${e.clientY + 8}px)`;
    light(under(e));
  };
  const end = () => {
    window.removeEventListener('pointermove', move);
    window.removeEventListener('pointerup', up);
    window.removeEventListener('keydown', esc);
    light(null);
    ghost?.remove();
    document.body.style.userSelect = '';
  };
  const up = (e: PointerEvent) => {
    const dragged = !!ghost;
    const target = under(e);
    end();
    if (!dragged) return;
    // The click that follows a drag must not select the row.
    // Dropped elsewhere than where it was picked there is no click at all: the guard must not outlive this gesture.
    const stop = (c: Event) => c.stopPropagation();
    window.addEventListener('click', stop, { capture: true, once: true });
    const free = () => { window.removeEventListener('click', stop, { capture: true }); window.removeEventListener('pointerdown', free, { capture: true }); };
    setTimeout(free, 50);
    window.addEventListener('pointerdown', free, { capture: true }); // a new press is a click of its own
    onDrop(target, e);
  };
  const esc = (e: KeyboardEvent) => { if (e.key === 'Escape') end(); };
  window.addEventListener('pointermove', move);
  window.addEventListener('pointerup', up);
  window.addEventListener('keydown', esc);
}

/** Drags a table of the sidebar onto the canvas. */
export const startTableDrag = (down: { button: number; clientX: number; clientY: number }, key: string, label: string) =>
  startDrag(down, label, '.canvas', (zone, e) => { if (zone) window.dispatchEvent(new CustomEvent<DropTable>(DROP_TABLE, { detail: { key, x: e.clientX, y: e.clientY } })); });
