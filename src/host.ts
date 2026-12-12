import { createPluginClient, type PluginHostAdapter } from '@yrchat/plugin-sdk';
import {
  applyPreviewMove,
  describeStatus,
  findMoveByUci,
  legalViews,
  moveUci,
  pickAiMove,
  previewInCheck,
  PreviewGame,
  sideToColor,
  squareName,
  startPosition,
  toSanView,
} from './preview_engine';
import type { PreviewMove, PreviewPosition } from './preview_engine';
import type { ChessSnapshot, Difficulty, PieceView, Side } from './types';

const PLUGIN_ID = 'dev.yrchat.chess';

/** The piece a move removes from the board, resolved before it is applied. */
function capturedByMove(
  position: PreviewPosition,
  move: PreviewMove,
): { type: string; color: 'white' | 'black' } | null {
  const direct = position.squares[move.to];
  if (direct) {
    return { type: direct.type, color: direct.color === 'w' ? 'white' : 'black' };
  }
  if (move.enPassant) {
    const mover = position.squares[move.from];
    const pawn = position.squares[move.to + (mover?.color === 'w' ? -8 : 8)];
    if (pawn) {
      return { type: pawn.type, color: pawn.color === 'w' ? 'white' : 'black' };
    }
  }
  return null;
}

/** Builds the same `ChessSnapshot` shape the Rust core returns, from the
 * lightweight preview engine. Only used by `pnpm dev`. */
function snapshotFromGame(game: PreviewGame): ChessSnapshot {
  const { position } = game;
  const board: PieceView[] = [];
  for (let index = 0; index < 64; index += 1) {
    const piece = position.squares[index];
    if (piece) {
      board.push({
        square: squareName(index),
        piece: piece.type,
        color: piece.color === 'w' ? 'white' : 'black',
      });
    }
  }
  const { status, winner } = describeStatus(position, game.resigned);
  const turn = position.turn === 'w' ? 'white' : 'black';
  const userSide = game.userColor === 'w' ? 'white' : 'black';
  const userTurn = status === 'playing' && turn === userSide;
  const captured: { white: string[]; black: string[] } = { white: [], black: [] };
  for (const move of game.history) {
    if (move.captured) captured[move.captured.color].push(move.captured.type);
  }
  const message = (() => {
    if (status === 'resigned') {
      return game.resigned === game.userColor ? '你认输，对手获胜' : '对手认输，你获胜';
    }
    if (status === 'checkmate') return `${winner === userSide ? '你' : '对手'}将死获胜`;
    if (status === 'stalemate' || status === 'draw') return '和棋';
    return `轮到${userTurn ? '你' : '对手'}走棋`;
  })();
  return {
    board,
    turn,
    user_color: userSide,
    fen: '',
    legal_moves: userTurn ? legalViews(position) : [],
    last_move: game.lastMove,
    in_check: previewInCheck(position, position.turn),
    status,
    winner,
    moves: game.history.map((move, index) => ({
      san: move.san,
      uci: move.uci,
      ply: index + 1,
      by: move.by,
    })),
    captured,
    message,
    character_comment: game.characterComment,
    character_emotion: game.characterEmotion,
    reaction_intensity: game.reactionIntensity,
    difficulty: game.difficulty,
    ply: game.history.length,
    ai_to_move: status === 'playing' && !userTurn,
    can_undo: game.history.some((move) => move.by === 'you') || game.resigned !== null,
  };
}

let preview: PreviewGame | null = null;

function applyAiReply(game: PreviewGame) {
  const aiMove = pickAiMove(game);
  if (!aiMove) return;
  const san = toSanView(game.position, aiMove);
  const uci = moveUci(game.position, aiMove);
  const captured = capturedByMove(game.position, aiMove);
  game.position = applyPreviewMove(game.position, aiMove);
  game.history.push({ san, uci, by: 'ai', captured });
  game.lastMove = { from: squareName(aiMove.from), to: squareName(aiMove.to) };
  game.characterComment = '这一步，就当陪你练练。';
  game.characterEmotion = '正常';
  game.reactionIntensity = 'subtle';
}

function invokeMock<T>(operation: string, payload: Record<string, unknown>): T {
  if (operation === 'profile') {
    return {
      name: 'YRChat',
      prompt: '',
      prompt_style: '',
      default_emotion: '正常',
      emotions: ['正常'],
      avatar: null,
    } as T;
  }
  if (operation === 'start_game') {
    const userColor = sideToColor((payload.userColor as Side) || 'white');
    preview = {
      position: startPosition(),
      userColor,
      difficulty: (payload.difficulty as Difficulty) || 'club',
      history: [],
      lastMove: null,
      characterComment: '开一局吧，我执' + (userColor === 'w' ? '黑' : '白') + '。',
      characterEmotion: '正常',
      reactionIntensity: 'subtle',
      resigned: null,
    };
    return snapshotFromGame(preview) as T;
  }
  if (!preview) throw new Error('尚未开始棋局');
  if (operation === 'get_state') return snapshotFromGame(preview) as T;
  if (operation === 'play_move') {
    const move = findMoveByUci(preview.position, String(payload.uci));
    if (!move) throw new Error('非法走法');
    const san = toSanView(preview.position, move);
    const captured = capturedByMove(preview.position, move);
    preview.position = applyPreviewMove(preview.position, move);
    preview.history.push({ san, uci: String(payload.uci), by: 'you', captured });
    preview.lastMove = { from: squareName(move.from), to: squareName(move.to) };
    return snapshotFromGame(preview) as T;
  }
  if (operation === 'ai_move') {
    applyAiReply(preview);
    return snapshotFromGame(preview) as T;
  }
  if (operation === 'hint') {
    const moves = legalViews(preview.position);
    const pick = moves[0];
    if (!pick) throw new Error('没有可走的棋');
    return { uci: pick.uci, san: pick.san, why: '开发预览的示例建议。' } as T;
  }
  if (operation === 'undo') {
    // Mirror the Rust core: a take-back needs one of the human's own moves or
    // a resignation to lift, then it removes the trailing half-move and keeps
    // removing until it is the human's turn again.
    if (!preview.history.some((move) => move.by === 'you') && preview.resigned === null) {
      throw new Error('没有可以撤销的走法');
    }
    preview.history.pop();
    while (preview.history.length && preview.history.at(-1)?.by === 'ai') preview.history.pop();
    preview.position = startPosition();
    for (const move of preview.history) {
      const found = findMoveByUci(preview.position, move.uci);
      if (found) preview.position = applyPreviewMove(preview.position, found);
    }
    preview.resigned = null;
    return snapshotFromGame(preview) as T;
  }
  if (operation === 'resign') {
    preview.resigned = preview.userColor;
    return snapshotFromGame(preview) as T;
  }
  if (operation === 'comment') {
    preview.characterComment = '局势还在我的掌握之中。';
    return snapshotFromGame(preview) as T;
  }
  if (operation === 'reset_game') {
    preview = null;
    return null as T;
  }
  return snapshotFromGame(preview) as T;
}

const previewHost: PluginHostAdapter = {
  async invoke<T>(operation: string, payload: Record<string, unknown>): Promise<T> {
    return invokeMock<T>(operation, payload);
  },
  async close(): Promise<void> {},
};

const host = createPluginClient(PLUGIN_ID, { fallback: previewHost });

export async function invokePlugin<T>(
  operation: string,
  payload: Record<string, unknown> = {},
): Promise<T> {
  return host.invoke<T>(operation, payload);
}

export async function closePluginWindow(): Promise<void> {
  await host.close();
}

export async function publishDialogMessage(text: string, emotion = '正常'): Promise<void> {
  await host.publishMessage(text, emotion);
}
