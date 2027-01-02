import { h } from '../dom';
import type { Snapshot } from '../backend';

export interface BoardArea { x: number; y: number; size: number }

/**
 * Shows a picture of the screen and lets the user drag a square over the chess board.
 * Resolves with the area (fractions of the picture; size is of its width), or null if cancelled.
 */
export function markBoard(snap: Snapshot, current: BoardArea | null): Promise<BoardArea | null> {
  return new Promise((resolve) => {
    const app = document.getElementById('app');
    const prevFocus = document.activeElement as HTMLElement | null;
    const ratio = snap.height / snap.width; // picture height / width
    let area: BoardArea | null = current && current.size > 0.05 ? { ...current } : null;

    const img = h('img', { class: 'mark-img', src: snap.dataUrl, alt: 'Your screen', draggable: false });
    const box = h('div', { class: 'mark-box', hidden: true });
    for (let i = 1; i < 8; i++) {
      box.appendChild(h('span', { class: 'mark-line v', style: { left: `${(i / 8) * 100}%` } }));
      box.appendChild(h('span', { class: 'mark-line h', style: { top: `${(i / 8) * 100}%` } }));
    }
    const stage = h('div', { class: 'mark-stage' }, img, box);
    const hint = h('p', { class: 'modal-note' });
    const save = h('button', { type: 'button', class: 'btn primary', disabled: true, onclick: () => done(area) }, 'Use this board');
    const cancel = h('button', { type: 'button', class: 'btn', onclick: () => done(null) }, 'Cancel');

    const paint = () => {
      if (!area) { box.hidden = true; save.disabled = true; hint.textContent = 'Drag from one corner of the board to the opposite corner. The 8×8 grid should line up with the squares.'; return; }
      box.hidden = false;
      box.style.left = `${area.x * 100}%`;
      box.style.top = `${(area.y / ratio) * 100}%`;
      box.style.width = `${area.size * 100}%`;
      box.style.height = `${(area.size / ratio) * 100}%`;
      save.disabled = area.size < 0.05;
      hint.textContent = 'Adjust by dragging a new box. The grid lines should sit on the square edges.';
    };

    // Pointer positions as fractions of the picture: fx of the width, fy of the height.
    const at = (e: PointerEvent) => {
      const r = stage.getBoundingClientRect();
      return { fx: Math.min(1, Math.max(0, (e.clientX - r.left) / r.width)), fy: Math.min(1, Math.max(0, (e.clientY - r.top) / r.height)) };
    };
    let anchor: { fx: number; fy: number } | null = null;
    stage.addEventListener('pointerdown', (e) => { anchor = at(e); stage.setPointerCapture(e.pointerId); e.preventDefault(); });
    stage.addEventListener('pointermove', (e) => {
      if (!anchor) return;
      const p = at(e);
      // A square: the side is the larger drag, measured in picture pixels.
      const dx = p.fx - anchor.fx, dy = (p.fy - anchor.fy) * ratio;
      const side = Math.max(Math.abs(dx), Math.abs(dy));
      const x = dx < 0 ? anchor.fx - side : anchor.fx;
      const y = (dy < 0 ? anchor.fy * ratio - side : anchor.fy * ratio);
      const size = Math.min(side, 1 - Math.max(0, x), ratio - Math.max(0, y));
      area = { x: Math.max(0, x), y: Math.max(0, y), size: Math.max(0, size) };
      paint();
    });
    const end = () => { anchor = null; };
    stage.addEventListener('pointerup', end);
    stage.addEventListener('pointercancel', end);

    const dialog = h('div', { class: 'modal mark-modal', role: 'dialog', 'aria-modal': 'true', 'aria-label': 'Mark the chess board' },
      h('h2', null, 'Mark the chess board'),
      stage, hint,
      h('div', { class: 'modal-actions' }, cancel, save));
    const backdrop = h('div', { class: 'modal-backdrop' }, dialog);
    const onKey = (e: KeyboardEvent) => { if (e.key === 'Escape') { e.stopPropagation(); done(null); } };
    function done(v: BoardArea | null) {
      document.removeEventListener('keydown', onKey, true);
      backdrop.remove();
      app?.removeAttribute('inert');
      prevFocus?.focus?.();
      resolve(v);
    }
    document.addEventListener('keydown', onKey, true);
    document.body.appendChild(backdrop);
    app?.setAttribute('inert', '');
    paint();
    save.focus();
  });
}
