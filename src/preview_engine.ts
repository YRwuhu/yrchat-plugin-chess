/**
 * Browser-preview chess engine — DEVELOPMENT ONLY.
 *
 * This exists solely so `pnpm dev` can serve a fully playable board without the
 * YRChat host. It is never loaded inside YRChat (the real host always answers
 * `invoke`), and it is deliberately not the source of truth for rules: the
 * sandboxed Rust core in `src-plugin/` is. Kept compact rather than exhaustive.
 */

import type { Difficulty, LegalMoveView, Side } from './types';

type PieceType = 'P' | 'N' | 'B' | 'R' | 'Q' | 'K';
type Color = 'w' | 'b';

interface Piece {
  type: PieceType;
  color: Color;
}

type Square = number; // 0 = a1, 63 = h8

const FILES = 'abcdefgh';

export function squareName(index: Square): string {
  return `${FILES[index % 8]}${Math.floor(index / 8) + 1}`;
}

function squareIndex(name: string): Square {
  const file = FILES.indexOf(name[0]);
  const rank = Number(name[1]) - 1;
  return rank * 8 + file;
}

function inside(file: number, rank: number): boolean {
  return file >= 0 && file < 8 && rank >= 0 && rank < 8;
}

export interface PreviewPosition {
  squares: (Piece | null)[];
  turn: Color;
  castling: { wK: boolean; wQ: boolean; bK: boolean; bQ: boolean };
  enPassant: Square | null;
  halfmove: number;
  fullmove: number;
}

export function startPosition(): PreviewPosition {
  const squares: (Piece | null)[] = Array(64).fill(null);
  const back: PieceType[] = ['R', 'N', 'B', 'Q', 'K', 'B', 'N', 'R'];
  for (let file = 0; file < 8; file += 1) {
    squares[squareIndex(`${FILES[file]}1`)] = { type: back[file], color: 'w' };
    squares[squareIndex(`${FILES[file]}2`)] = { type: 'P', color: 'w' };
    squares[squareIndex(`${FILES[file]}7`)] = { type: 'P', color: 'b' };
    squares[squareIndex(`${FILES[file]}8`)] = { type: back[file], color: 'b' };
  }
  return {
    squares,
    turn: 'w',
    castling: { wK: true, wQ: true, bK: true, bQ: true },
    enPassant: null,
    halfmove: 0,
    fullmove: 1,
  };
}

export function clonePosition(position: PreviewPosition): PreviewPosition {
  return {
    squares: position.squares.map((piece) => (piece ? { ...piece } : null)),
    turn: position.turn,
    castling: { ...position.castling },
    enPassant: position.enPassant,
    halfmove: position.halfmove,
    fullmove: position.fullmove,
  };
}

interface RawMove {
  from: Square;
  to: Square;
  promotion?: PieceType;
  castle?: 'K' | 'Q';
  enPassant?: boolean;
}

const OFF_DIRS = {
  N: [
    [1, 2], [2, 1], [2, -1], [1, -2], [-1, -2], [-2, -1], [-2, 1], [-1, 2],
  ],
  B: [[1, 1], [1, -1], [-1, -1], [-1, 1]],
  R: [[1, 0], [-1, 0], [0, 1], [0, -1]],
  Q: [[1, 0], [-1, 0], [0, 1], [0, -1], [1, 1], [1, -1], [-1, -1], [-1, 1]],
  K: [[1, 0], [-1, 0], [0, 1], [0, -1], [1, 1], [1, -1], [-1, -1], [-1, 1]],
} as const;

function pseudoMoves(position: PreviewPosition, from: Square): RawMove[] {
  const piece = position.squares[from];
  if (!piece) return [];
  const file = from % 8;
  const rank = Math.floor(from / 8);
  const moves: RawMove[] = [];
  const forward = piece.color === 'w' ? 1 : -1;

  const push = (to: Square, extra: Partial<RawMove> = {}) => {
    const target = position.squares[to];
    if (target && target.color === piece.color) return;
    moves.push({ from, to, ...extra });
  };

  if (piece.type === 'P') {
    const oneAhead = rank + forward;
    if (inside(file, oneAhead) && !position.squares[oneAhead * 8 + file]) {
      const promotionRank = piece.color === 'w' ? 7 : 0;
      if (oneAhead === promotionRank) {
        for (const promotion of ['Q', 'R', 'B', 'N'] as PieceType[]) {
          moves.push({ from, to: oneAhead * 8 + file, promotion });
        }
      } else {
        moves.push({ from, to: oneAhead * 8 + file });
        const startRank = piece.color === 'w' ? 1 : 6;
        const twoAhead = rank + forward * 2;
        if (rank === startRank && !position.squares[twoAhead * 8 + file]) {
          moves.push({ from, to: twoAhead * 8 + file });
        }
      }
    }
    for (const df of [-1, 1]) {
      const captureFile = file + df;
      if (!inside(captureFile, oneAhead)) continue;
      const to = oneAhead * 8 + captureFile;
      const target = position.squares[to];
      if (target && target.color !== piece.color) {
        const promotionRank = piece.color === 'w' ? 7 : 0;
        if (oneAhead === promotionRank) {
          for (const promotion of ['Q', 'R', 'B', 'N'] as PieceType[]) {
            moves.push({ from, to, promotion });
          }
        } else {
          moves.push({ from, to });
        }
      } else if (position.enPassant === to) {
        moves.push({ from, to, enPassant: true });
      }
    }
    return moves;
  }

  if (piece.type === 'N' || piece.type === 'K') {
    for (const [df, dr] of OFF_DIRS[piece.type]) {
      const nf = file + df;
      const nr = rank + dr;
      if (inside(nf, nr)) push(nr * 8 + nf);
    }
    if (piece.type === 'K') {
      const rights = position.castling;
      const homeRank = piece.color === 'w' ? 0 : 7;
      const kingHome = homeRank * 8 + 4;
      if (from === kingHome) {
        const shortRight = piece.color === 'w' ? rights.wK : rights.bK;
        const longRight = piece.color === 'w' ? rights.wQ : rights.bQ;
        if (shortRight && !position.squares[homeRank * 8 + 5] && !position.squares[homeRank * 8 + 6]) {
          moves.push({ from, to: homeRank * 8 + 6, castle: 'K' });
        }
        if (
          longRight
          && !position.squares[homeRank * 8 + 3]
          && !position.squares[homeRank * 8 + 2]
          && !position.squares[homeRank * 8 + 1]
        ) {
          moves.push({ from, to: homeRank * 8 + 2, castle: 'Q' });
        }
      }
    }
    return moves;
  }

  for (const [df, dr] of OFF_DIRS[piece.type]) {
    let nf = file + df;
    let nr = rank + dr;
    while (inside(nf, nr)) {
      const to = nr * 8 + nf;
      const target = position.squares[to];
      if (target) {
        if (target.color !== piece.color) moves.push({ from, to });
        break;
      }
      moves.push({ from, to });
      nf += df;
      nr += dr;
    }
  }
  return moves;
}

function findKing(position: PreviewPosition, color: Color): Square {
  for (let index = 0; index < 64; index += 1) {
    const piece = position.squares[index];
    if (piece && piece.color === color && piece.type === 'K') return index;
  }
  return -1;
}

function attacked(position: PreviewPosition, square: Square, by: Color): boolean {
  const king = position.squares[square];
  // Temporarily treat the target as an enemy piece so pawn pushes are ignored
  // and captures onto it are considered.
  const saved = king;
  for (let index = 0; index < 64; index += 1) {
    const piece = position.squares[index];
    if (!piece || piece.color !== by) continue;
    if (piece.type === 'P') {
      const forward = by === 'w' ? 1 : -1;
      const file = index % 8;
      const rank = Math.floor(index / 8);
      for (const df of [-1, 1]) {
        if (rank + forward === Math.floor(square / 8) && file + df === square % 8) return true;
      }
      continue;
    }
    for (const move of pseudoMoves(position, index)) {
      if (move.to === square && !move.castle) return true;
    }
  }
  position.squares[square] = saved;
  return false;
}

function inCheck(position: PreviewPosition, color: Color): boolean {
  const king = findKing(position, color);
  return king >= 0 && attacked(position, king, color === 'w' ? 'b' : 'w');
}

export function applyMove(position: PreviewPosition, move: RawMove): PreviewPosition {
  const next = clonePosition(position);
  const piece = next.squares[move.from];
  if (!piece) return next;
  next.squares[move.from] = null;

  if (move.enPassant) {
    const capturedRank = piece.color === 'w' ? move.to - 8 : move.to + 8;
    next.squares[capturedRank] = null;
  }

  next.squares[move.to] = move.promotion ? { type: move.promotion, color: piece.color } : piece;

  if (move.castle) {
    const homeRank = piece.color === 'w' ? 0 : 7;
    if (move.castle === 'K') {
      next.squares[homeRank * 8 + 5] = next.squares[homeRank * 8 + 7];
      next.squares[homeRank * 8 + 7] = null;
    } else {
      next.squares[homeRank * 8 + 3] = next.squares[homeRank * 8 + 0];
      next.squares[homeRank * 8 + 0] = null;
    }
  }

  // Update castling rights when a king or rook moves, or a rook is captured.
  if (piece.type === 'K') {
    if (piece.color === 'w') {
      next.castling.wK = false;
      next.castling.wQ = false;
    } else {
      next.castling.bK = false;
      next.castling.bQ = false;
    }
  }
  if (piece.type === 'R') {
    if (move.from === squareIndex('a1')) next.castling.wQ = false;
    if (move.from === squareIndex('h1')) next.castling.wK = false;
    if (move.from === squareIndex('a8')) next.castling.bQ = false;
    if (move.from === squareIndex('h8')) next.castling.bK = false;
  }
  if (move.to === squareIndex('a1')) next.castling.wQ = false;
  if (move.to === squareIndex('h1')) next.castling.wK = false;
  if (move.to === squareIndex('a8')) next.castling.bQ = false;
  if (move.to === squareIndex('h8')) next.castling.bK = false;

  next.enPassant = null;
  if (piece.type === 'P' && Math.abs(move.to - move.from) === 16) {
    next.enPassant = (move.from + move.to) / 2;
  }

  next.halfmove = piece.type === 'P' || position.squares[move.to] || move.enPassant ? 0 : position.halfmove + 1;
  if (position.turn === 'b') next.fullmove += 1;
  next.turn = position.turn === 'w' ? 'b' : 'w';
  return next;
}

function legalMoves(position: PreviewPosition): RawMove[] {
  const moves: RawMove[] = [];
  for (let index = 0; index < 64; index += 1) {
    const piece = position.squares[index];
    if (!piece || piece.color !== position.turn) continue;
    for (const move of pseudoMoves(position, index)) {
      const next = applyMove(position, move);
      if (!inCheck(next, position.turn)) {
        // Castling may not pass through an attacked square.
        if (move.castle) {
          const homeRank = position.turn === 'w' ? 0 : 7;
          const mid = homeRank * 8 + (move.castle === 'K' ? 5 : 3);
          if (inCheck(position, position.turn)) continue;
          const midPos = clonePosition(position);
          midPos.squares[mid] = midPos.squares[move.from];
          midPos.squares[move.from] = null;
          if (attacked(midPos, mid, position.turn === 'w' ? 'b' : 'w')) continue;
        }
        moves.push(move);
      }
    }
  }
  return moves;
}

const PIECE_NAMES: Record<PieceType, string> = {
  P: '', N: 'N', B: 'B', R: 'R', Q: 'Q', K: 'K',
};

function toSan(position: PreviewPosition, move: RawMove): string {
  const piece = position.squares[move.from];
  if (!piece) return '';
  if (move.castle === 'K') return 'O-O';
  if (move.castle === 'Q') return 'O-O-O';
  const capture = Boolean(position.squares[move.to]) || move.enPassant;
  const target = squareName(move.to);
  let san = `${PIECE_NAMES[piece.type]}${capture ? 'x' : ''}${target}`;
  if (move.promotion) san += `=${move.promotion}`;
  const next = applyMove(position, move);
  if (inCheck(next, next.turn)) {
    san += legalMoves(next).length === 0 ? '#' : '+';
  }
  return san;
}

export function toSanView(position: PreviewPosition, move: RawMove): string {
  return toSan(position, move);
}

export interface PreviewGame {
  position: PreviewPosition;
  userColor: Color;
  difficulty: Difficulty;
  history: {
    san: string;
    uci: string;
    by: 'you' | 'ai';
    captured?: { type: string; color: 'white' | 'black' } | null;
  }[];
  lastMove: { from: string; to: string } | null;
  characterComment: string | null;
  characterEmotion: string;
  reactionIntensity: 'subtle' | 'medium' | 'strong';
  resigned: Color | null;
}

export function sideToColor(side: Side): Color {
  return side === 'white' ? 'w' : 'b';
}

export function legalViews(position: PreviewPosition): LegalMoveView[] {
  return legalMoves(position).map((move) => {
    const uci = `${squareName(move.from)}${squareName(move.to)}${move.promotion ? move.promotion.toLowerCase() : ''}`;
    return {
      uci,
      san: toSan(position, move),
      from: squareName(move.from),
      to: squareName(move.to),
      promotion: move.promotion ? move.promotion.toLowerCase() : null,
    };
  });
}

export function findMoveByUci(position: PreviewPosition, uci: string): RawMove | null {
  for (const move of legalMoves(position)) {
    const candidate = `${squareName(move.from)}${squareName(move.to)}${move.promotion ? move.promotion.toLowerCase() : ''}`;
    if (candidate === uci) return move;
  }
  return null;
}

export function pickAiMove(game: PreviewGame): RawMove | null {
  const moves = legalMoves(game.position);
  if (moves.length === 0) return null;
  const captures = moves.filter((move) => game.position.squares[move.to] || move.enPassant);
  const pool = game.difficulty === 'casual' ? moves : captures.length ? captures : moves;
  return pool[Math.floor(Math.random() * pool.length)];
}

export function moveUci(position: PreviewPosition, move: RawMove): string {
  return `${squareName(move.from)}${squareName(move.to)}${move.promotion ? move.promotion.toLowerCase() : ''}`;
}

export function describeStatus(position: PreviewPosition, resigned: Color | null): {
  status: 'playing' | 'checkmate' | 'stalemate' | 'draw' | 'resigned';
  winner: Side | null;
} {
  if (resigned) {
    return { status: 'resigned', winner: resigned === 'w' ? 'black' : 'white' };
  }
  const hasMove = legalMoves(position).length > 0;
  if (hasMove) {
    return { status: 'playing', winner: null };
  }
  if (inCheck(position, position.turn)) {
    return { status: 'checkmate', winner: position.turn === 'w' ? 'black' : 'white' };
  }
  return { status: 'stalemate', winner: null };
}

export { applyMove as applyPreviewMove, inCheck as previewInCheck, findKing };
export type { Color as PreviewColor, RawMove as PreviewMove };
