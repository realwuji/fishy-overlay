// Chess-notation helpers shared by the renderer and the demo board.
import { MOVE_CLASSES, type MoveClass } from '../shared/types';

/** Parsed square: file/rank 0..grid-1 (a1 = 0,0; ranks may have two digits on bigger boards). */
export function parseSquare(sq: string, out: { file: number; rank: number }, grid = 8): boolean {
  if (typeof sq !== 'string' || sq.length < 2 || sq.length > 3) return false;
  const f = sq.charCodeAt(0) - 97;
  const digits = sq.slice(1);
  if (!/^[0-9]{1,2}$/.test(digits)) return false;
  const r = Number(digits) - 1;
  if (f < 0 || f >= grid || r < 0 || r >= grid) return false;
  out.file = f;
  out.rank = r;
  return true;
}

/** Display column (0..grid-1, left to right) for a file. */
export const displayCol = (file: number, flipped: boolean, grid = 8): number => (flipped ? grid - 1 - file : file);
/** Display row (0..grid-1, top to bottom) for a rank. */
export const displayRow = (rank: number, flipped: boolean, grid = 8): number => (flipped ? rank : grid - 1 - rank);

/**
 * Piece on a square of a four-player position ("4pc:<turn>:<14 rows, top first, '/'-separated>"),
 * as a lowercase role letter (p n b r q k), or '' when the square is empty or not a piece.
 */
export function fourPlayerPieceAt(fen: string, file: number, rank: number): string {
  const rows = fen.split(':')[2]?.split('/');
  const row = rows?.[13 - rank];
  const ch = row?.[file];
  if (!ch) return '';
  const sets = ['PNBRQK', 'pnbrqk', '123456', 'stuvwx'];
  for (const set of sets) {
    const i = set.indexOf(ch);
    if (i >= 0) return 'pnbrqk'[i];
  }
  return '';
}

export const isKnightMove = (ff: number, fr: number, tf: number, tr: number): boolean => {
  const a = Math.abs(ff - tf);
  const b = Math.abs(fr - tr);
  return (a === 1 && b === 2) || (a === 2 && b === 1);
};

const CLASS_ORDER: Record<MoveClass, number> = MOVE_CLASSES.reduce(
  (acc, c, i) => ((acc[c] = i), acc),
  {} as Record<MoveClass, number>,
);
export const classIndex = (c: MoveClass): number => CLASS_ORDER[c] ?? MOVE_CLASSES.length;

/** "+0.3", "-1.20", "M3", "-M2" (white point of view). */
export function formatEval(cp: number | null, mate: number | null, decimals = 1): string {
  if (mate !== null && mate !== undefined) return mate < 0 ? `-M${-mate}` : `M${mate}`;
  if (cp === null || cp === undefined) return '0.0';
  const v = cp / 100;
  const s = Math.abs(v).toFixed(decimals);
  if (Number(s) === 0) return (0).toFixed(decimals);
  return (v > 0 ? '+' : '-') + s;
}

/** Evaluation in pawns clamped to a sane display range, or null when unknown. */
export const evalPawns = (cp: number | null): number => (cp === null ? 0 : Math.max(-30, Math.min(30, cp / 100)));

/** "1. e4 e5 2. Nf3" style PV from a FEN's side to move and fullmove number. */
export function formatPv(fen: string, sans: string[], maxPlies = 8): string {
  const parts = fen.split(' ');
  let black = parts[1] === 'b';
  let move = parseInt(parts[5] ?? '1', 10);
  if (!Number.isFinite(move) || move < 1) move = 1;
  let out = '';
  const n = Math.min(sans.length, maxPlies);
  for (let i = 0; i < n; i++) {
    if (!black) out += `${move}. `;
    else if (i === 0) out += `${move}… `;
    out += sans[i];
    if (i < n - 1) out += ' ';
    if (black) move++;
    black = !black;
  }
  return out;
}

/** Piece placement of a FEN into 64 chars indexed [rank*8 + file], ' ' for empty. */
export function fenBoard(fen: string): string[] {
  const out = new Array<string>(64).fill(' ');
  const rows = fen.split(' ')[0].split('/');
  for (let i = 0; i < 8 && i < rows.length; i++) {
    const rank = 7 - i;
    let file = 0;
    for (const ch of rows[i]) {
      const d = ch.charCodeAt(0) - 48;
      if (d >= 1 && d <= 8) file += d;
      else if (file < 8) out[rank * 8 + file++] = ch;
    }
  }
  return out;
}
