import { StrictMode, useCallback, useEffect, useMemo, useRef, useState } from 'react';
import ReactDOM from 'react-dom/client';
import {
  Crown, Flag, HelpCircle, LogOut, Play, RotateCcw, Sparkles, Undo2,
} from 'lucide-react';
import { closePluginWindow, invokePlugin, publishDialogMessage } from './host';
import type {
  CharacterProfile, ChessSnapshot, Difficulty, HintResult, LegalMoveView, Side,
} from './types';
import './styles.css';

// Cburnett chess pieces (CC BY-SA 3.0). Vite inlines these small SVGs.
import wK from './assets/Chess_klt45.svg';
import wQ from './assets/Chess_qlt45.svg';
import wR from './assets/Chess_rlt45.svg';
import wB from './assets/Chess_blt45.svg';
import wN from './assets/Chess_nlt45.svg';
import wP from './assets/Chess_plt45.svg';
import bK from './assets/Chess_kdt45.svg';
import bQ from './assets/Chess_qdt45.svg';
import bR from './assets/Chess_rdt45.svg';
import bB from './assets/Chess_bdt45.svg';
import bN from './assets/Chess_ndt45.svg';
import bP from './assets/Chess_pdt45.svg';

const PIECE_IMAGES: Record<string, string> = {
  white_K: wK, white_Q: wQ, white_R: wR, white_B: wB, white_N: wN, white_P: wP,
  black_K: bK, black_Q: bQ, black_R: bR, black_B: bB, black_N: bN, black_P: bP,
};

const FILES = ['a', 'b', 'c', 'd', 'e', 'f', 'g', 'h'];
const RANK_LABELS = ['8', '7', '6', '5', '4', '3', '2', '1'];

const DIFFICULTY_LABELS: Record<Difficulty, string> = {
  casual: '休闲',
  club: '俱乐部',
  master: '高手',
};

const PIECE_GLYPH: Record<string, string> = {
  P: '♟', N: '♞', B: '♝', R: '♜', Q: '♛', K: '♚',
};

type Pending = 'starting' | 'moving' | 'ai' | 'hinting' | 'undoing' | 'resigning' | null;

interface PromotionChoice {
  from: string;
  to: string;
  options: LegalMoveView[];
}

function hasCharacterContext(reason: unknown): boolean {
  return String(reason).includes('尚未开始棋局');
}

function friendlyError(reason: unknown): string {
  const message = String(reason);
  if (message.includes('Plugin execution failed') || message.includes('Plugin runtime failed')) {
    return '插件运行失败，请开始新的一局';
  }
  return message.replace(/^Error:\s*/, '');
}

function PieceImage({ color, piece, faint = false }: { color: Side; piece: string; faint?: boolean }) {
  const src = PIECE_IMAGES[`${color}_${piece}`];
  return <img className={`cg-piece${faint ? ' faint' : ''}`} src={src} alt={`${color === 'white' ? '白' : '黑'}${piece}`} draggable={false} />;
}

function CapturedRow({ pieces, color }: { pieces: string[]; color: Side }) {
  if (pieces.length === 0) {
    return <span className="cg-captured-empty">—</span>;
  }
  return (
    <div className="cg-captured-row">
      {pieces.map((piece, index) => (
        <PieceImage key={`${piece}-${index}`} color={color} piece={piece} />
      ))}
    </div>
  );
}

export default function ChessApp() {
  const [snapshot, setSnapshot] = useState<ChessSnapshot | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const [promotion, setPromotion] = useState<PromotionChoice | null>(null);
  const [pending, setPending] = useState<Pending>(null);
  const [error, setError] = useState('');
  const [hint, setHint] = useState<HintResult | null>(null);
  const [characterImage, setCharacterImage] = useState('');

  const [difficulty, setDifficulty] = useState<Difficulty>('club');
  const [userColor, setUserColor] = useState<Side>('white');

  const profileRef = useRef<CharacterProfile | null>(null);
  const pendingRef = useRef<Pending>(null);
  const mountedRef = useRef(true);
  const gameVersionRef = useRef(0);
  const aiLockRef = useRef(false);

  const setPendingAction = useCallback((next: Pending) => {
    pendingRef.current = next;
    if (mountedRef.current) setPending(next);
  }, []);

  const loadProfile = useCallback(async (emotion?: string) => {
    try {
      const profile = await invokePlugin<CharacterProfile>('profile', { emotion: emotion || '正常' });
      if (!mountedRef.current) return;
      if (!emotion) profileRef.current = profile;
      if (profile.avatar?.data_url) setCharacterImage(profile.avatar.data_url);
    } catch (reason) {
      // Missing avatar is non-fatal; the panel falls back to a glyph.
      console.warn('Unable to load character profile', reason);
    }
  }, []);

  // After any snapshot lands, refresh the panel avatar for the current emotion.
  const applySnapshot = useCallback((next: ChessSnapshot) => {
    if (!mountedRef.current) return;
    setSnapshot(next);
    setSelected(null);
    if (next.character_emotion && next.character_emotion !== '正常') {
      void loadProfile(next.character_emotion);
    }
  }, [loadProfile]);

  const publishBanter = useCallback((next: ChessSnapshot) => {
    if (!next.character_comment) return;
    const emotion = next.character_emotion || '正常';
    void publishDialogMessage(next.character_comment, emotion).catch((reason) => {
      console.warn('Unable to publish chess character comment', reason);
    });
  }, []);

  const runAiTurn = useCallback(async (current: ChessSnapshot) => {
    if (!current.ai_to_move || aiLockRef.current) return current;
    aiLockRef.current = true;
    setPendingAction('ai');
    setError('');
    try {
      const next = await invokePlugin<ChessSnapshot>('ai_move');
      applySnapshot(next);
      publishBanter(next);
      return next;
    } catch (reason) {
      if (mountedRef.current) setError(`AI 走子失败：${friendlyError(reason)}`);
      return current;
    } finally {
      aiLockRef.current = false;
      setPendingAction(null);
    }
  }, [applySnapshot, publishBanter, setPendingAction]);

  const requestComment = useCallback(async () => {
    try {
      const next = await invokePlugin<ChessSnapshot>('comment');
      if (!mountedRef.current) return;
      applySnapshot(next);
      publishBanter(next);
    } catch (reason) {
      // Banter is best-effort and must never block play.
      console.warn('Unable to generate chess commentary', reason);
    }
  }, [applySnapshot, publishBanter]);

  const startGame = useCallback(async (color: Side, level: Difficulty) => {
    setPendingAction('starting');
    setError('');
    setHint(null);
    try {
      gameVersionRef.current += 1;
      const seed = crypto.getRandomValues(new Uint32Array(2));
      const next = await invokePlugin<ChessSnapshot>('start_game', {
        userColor: color,
        difficulty: level,
        seedHigh: seed[0],
        seedLow: seed[1],
      });
      applySnapshot(next);
      void loadProfile();
      if (next.ai_to_move) {
        await runAiTurn(next);
      } else {
        // Opening banter is best-effort and must never block the game.
        requestComment().catch(() => undefined);
      }
    } catch (reason) {
      if (mountedRef.current) setError(`开始对局失败：${friendlyError(reason)}`);
    } finally {
      setPendingAction(null);
    }
  }, [applySnapshot, loadProfile, requestComment, runAiTurn, setPendingAction]);

  const submitMove = useCallback(async (uci: string) => {
    if (!snapshot || pendingRef.current) return;
    const version = gameVersionRef.current;
    setPendingAction('moving');
    setError('');
    setHint(null);
    try {
      const next = await invokePlugin<ChessSnapshot>('play_move', {
        uci,
        expectedPly: snapshot.ply,
      });
      if (version !== gameVersionRef.current || !mountedRef.current) return;
      applySnapshot(next);
      if (next.ai_to_move) {
        await runAiTurn(next);
      }
    } catch (reason) {
      const message = friendlyError(reason);
      if (message.includes('[state_conflict]') || hasCharacterContext(reason)) {
        try {
          const fresh = await invokePlugin<ChessSnapshot>('get_state');
          if (!mountedRef.current) return;
          applySnapshot(fresh);
          // The human's move may already be on the board; finish the AI turn
          // so the position never stalls waiting on a reply that never came.
          if (fresh.ai_to_move) await runAiTurn(fresh);
        } catch (syncReason) {
          if (mountedRef.current) setError(`同步棋局失败：${friendlyError(syncReason)}`);
        }
      } else if (mountedRef.current) {
        setError(message);
      }
    } finally {
      setPendingAction(null);
    }
  }, [applySnapshot, runAiTurn, setPendingAction, snapshot]);

  const handleSquareClick = useCallback((square: string) => {
    if (!snapshot || pendingRef.current) return;
    const userTurn = snapshot.status === 'playing' && snapshot.turn === snapshot.user_color;
    if (!userTurn) return;

    const piece = snapshot.board.find((cell) => cell.square === square);
    const isOwnPiece = piece && piece.color === snapshot.user_color;

    if (selected) {
      // Support the natural "king, then rook" castling gesture: select the
      // king, then click the rook it castles with. Cozy encodes castling as the
      // king moving to g1/c1, so map the clicked rook back to that destination.
      const selectedPiece = snapshot.board.find((cell) => cell.square === selected);
      if (
        piece
        && selectedPiece?.piece === 'K'
        && selectedPiece.color === snapshot.user_color
        && piece.piece === 'R'
        && piece.color === snapshot.user_color
        && square[1] === selected[1]
      ) {
        const castleFile = square[0] === 'h' ? 'g' : square[0] === 'a' ? 'c' : null;
        const castle = castleFile
          ? snapshot.legal_moves.find(
              (move) => move.from === selected
                && move.to === `${castleFile}${selected[1]}`
                && move.san.startsWith('O-O'),
            )
          : undefined;
        if (castle) {
          void submitMove(castle.uci);
          return;
        }
      }
      const toSelected = snapshot.legal_moves.filter(
        (move) => move.from === selected && move.to === square,
      );
      if (toSelected.length > 0) {
        if (toSelected.length > 1) {
          setPromotion({ from: selected, to: square, options: toSelected });
        } else {
          void submitMove(toSelected[0].uci);
        }
        return;
      }
    }
    if (isOwnPiece) {
      setSelected(square === selected ? null : square);
      setError('');
    } else {
      setSelected(null);
    }
  }, [selected, snapshot, submitMove]);

  const choosePromotion = useCallback((move: LegalMoveView) => {
    setPromotion(null);
    void submitMove(move.uci);
  }, [submitMove]);

  const showHint = useCallback(async () => {
    if (!snapshot || pendingRef.current) return;
    setPendingAction('hinting');
    setError('');
    try {
      const result = await invokePlugin<HintResult>('hint');
      if (!mountedRef.current) return;
      setHint(result);
      setSelected(result.uci.slice(0, 2));
    } catch (reason) {
      if (mountedRef.current) setError(`提示失败：${friendlyError(reason)}`);
    } finally {
      setPendingAction(null);
    }
  }, [setPendingAction, snapshot]);

  const undoMove = useCallback(async () => {
    if (!snapshot || pendingRef.current) return;
    setPendingAction('undoing');
    setError('');
    setHint(null);
    try {
      const next = await invokePlugin<ChessSnapshot>('undo');
      if (mountedRef.current) applySnapshot(next);
    } catch (reason) {
      if (mountedRef.current) setError(friendlyError(reason));
    } finally {
      setPendingAction(null);
    }
  }, [applySnapshot, setPendingAction, snapshot]);

  const resign = useCallback(async () => {
    if (!snapshot || pendingRef.current || snapshot.status !== 'playing') return;
    if (!window.confirm('确定要认输吗？')) return;
    setPendingAction('resigning');
    setError('');
    try {
      const next = await invokePlugin<ChessSnapshot>('resign');
      if (mountedRef.current) applySnapshot(next);
    } catch (reason) {
      if (mountedRef.current) setError(friendlyError(reason));
    } finally {
      setPendingAction(null);
    }
  }, [applySnapshot, setPendingAction, snapshot]);

  const closeWindow = useCallback(async () => {
    try {
      await closePluginWindow();
    } catch (reason) {
      if (mountedRef.current) setError(`关闭窗口失败：${String(reason)}`);
    }
  }, []);

  useEffect(() => {
    mountedRef.current = true;
    (async () => {
      try {
        const existing = await invokePlugin<ChessSnapshot>('get_state');
        if (mountedRef.current && existing) {
          applySnapshot(existing);
          void loadProfile();
        }
      } catch {
        // A missing game is the expected initial state.
      }
    })();
    return () => {
      mountedRef.current = false;
    };
  }, [applySnapshot, loadProfile]);

  const flipped = snapshot?.user_color === 'black';
  const displayFiles = useMemo(() => (flipped ? [...FILES].reverse() : FILES), [flipped]);
  const displayRanks = useMemo(
    () => (flipped ? [...RANK_LABELS].reverse() : RANK_LABELS),
    [flipped],
  );

  const boardMap = useMemo(() => {
    const map = new Map<string, { piece: string; color: Side }>();
    snapshot?.board.forEach((cell) => map.set(cell.square, { piece: cell.piece, color: cell.color }));
    return map;
  }, [snapshot]);

  const targets = useMemo(() => {
    const set = new Set<string>();
    if (selected && snapshot) {
      snapshot.legal_moves
        .filter((move) => move.from === selected)
        .forEach((move) => set.add(move.to));
    }
    return set;
  }, [selected, snapshot]);

  const hintSquares = useMemo(() => {
    if (!hint) return new Set<string>();
    return new Set([hint.uci.slice(0, 2), hint.uci.slice(2, 4)]);
  }, [hint]);

  // When the player selects their king, surface the rooks it can still castle
  // with, so "why can't I castle?" becomes visible at a glance. Short castle
  // (O-O) pairs with the h-file rook; long castle (O-O-O) with the a-file rook.
  const castleRooks = useMemo(() => {
    const set = new Set<string>();
    if (!selected || !snapshot) return set;
    const selectedPiece = snapshot.board.find((cell) => cell.square === selected);
    if (selectedPiece?.piece !== 'K') return set;
    const rank = selected[1];
    for (const move of snapshot.legal_moves) {
      if (move.from !== selected || !move.san.startsWith('O-O')) continue;
      const rookFile = move.san === 'O-O' ? 'h' : 'a';
      set.add(`${rookFile}${rank}`);
    }
    return set;
  }, [selected, snapshot]);

  const userTurn = !!snapshot && snapshot.status === 'playing'
    && snapshot.turn === snapshot.user_color && pending === null;

  const statusOver = snapshot ? snapshot.status !== 'playing' : false;
  const winnerLabel = snapshot?.winner ? (snapshot.winner === snapshot.user_color ? '你' : 'AI') : '';

  const movePairs = useMemo(() => {
    const rows: { no: number; white?: string; black?: string }[] = [];
    const moves = snapshot?.moves ?? [];
    const whiteMoves = moves.filter((move) => {
      const whiteFirst = snapshot?.user_color === 'white';
      return (move.by === 'you') === whiteFirst;
    });
    const blackMoves = moves.filter((move) => !whiteMoves.includes(move));
    for (let index = 0; index < Math.max(whiteMoves.length, blackMoves.length); index += 1) {
      rows.push({
        no: index + 1,
        white: whiteMoves[index]?.san,
        black: blackMoves[index]?.san,
      });
    }
    return rows;
  }, [snapshot]);

  if (!snapshot) {
    return (
      <main className="cg-app cg-welcome">
        <button className="cg-icon-button cg-exit" type="button" onClick={() => void closeWindow()} aria-label="关闭">
          <LogOut size={17} aria-hidden="true" />
        </button>
        <div className="cg-welcome-card">
          <div className="cg-kicker">YRChat · 对弈</div>
          <h1>国际象棋</h1>
          <p className="cg-welcome-sub">与 YRChat 角色对坐棋枰，每一步都由 AI 亲手决定。</p>

          <div className="cg-setup-group">
            <span className="cg-setup-label">执子</span>
            <div className="cg-segmented">
              <button
                type="button"
                className={userColor === 'white' ? 'active' : ''}
                onClick={() => setUserColor('white')}
              >
                <PieceImage color="white" piece="K" /> 执白先行
              </button>
              <button
                type="button"
                className={userColor === 'black' ? 'active' : ''}
                onClick={() => setUserColor('black')}
              >
                <PieceImage color="black" piece="K" /> 执黑后行
              </button>
            </div>
          </div>

          <div className="cg-setup-group">
            <span className="cg-setup-label">对手棋力</span>
            <div className="cg-segmented">
              {(['casual', 'club', 'master'] as Difficulty[]).map((level) => (
                <button
                  key={level}
                  type="button"
                  className={difficulty === level ? 'active' : ''}
                  onClick={() => setDifficulty(level)}
                >
                  {DIFFICULTY_LABELS[level]}
                </button>
              ))}
            </div>
          </div>

          <button
            className="cg-primary cg-start"
            type="button"
            onClick={() => void startGame(userColor, difficulty)}
            disabled={pending === 'starting'}
          >
            <Play size={18} fill="currentColor" aria-hidden="true" />
            <span>{pending === 'starting' ? '正在摆子…' : '开始对局'}</span>
          </button>
          {error && <div className="cg-error" role="alert">{error}</div>}
        </div>
        <p className="cg-credit">棋子素材：Cburnett（CC BY-SA 3.0）</p>
      </main>
    );
  }

  const thinking = pending === 'ai';
  const comment = snapshot.character_comment;
  const capturedByAi = snapshot.user_color === 'white' ? snapshot.captured.white : snapshot.captured.black;
  const capturedByUser = snapshot.user_color === 'white' ? snapshot.captured.black : snapshot.captured.white;
  const aiColor: Side = snapshot.user_color === 'white' ? 'black' : 'white';

  return (
    <main className="cg-app">
      <header className="cg-header">
        <div className="cg-title">
          <span className="cg-kicker">YRChat · 对弈</span>
          <h1>国际象棋</h1>
        </div>
        <div className="cg-header-meta">
          <span className={`cg-status-pill ${snapshot.in_check && !statusOver ? 'check' : ''}`}>
            {statusOver ? (snapshot.status === 'resigned' ? '已认输' : '本局结束') : snapshot.message}
          </span>
          <button className="cg-icon-button" type="button" onClick={() => void closeWindow()} aria-label="关闭">
            <LogOut size={17} aria-hidden="true" />
          </button>
        </div>
      </header>

      <section className="cg-body">
        <div className="cg-board-column">
          <div className="cg-captured-bar">
            <span className="cg-side-dot black" aria-hidden="true" />
            <CapturedRow pieces={capturedByAi} color={aiColor} />
            <span className="cg-captured-label">{snapshot.difficulty && DIFFICULTY_LABELS[snapshot.difficulty]}</span>
          </div>

          <div className="cg-board-wrap">
            <div className="cg-board" role="grid" aria-label="棋盘">
              {displayRanks.map((rank, rankIndex) => (
                displayFiles.map((file, fileIndex) => {
                  const square = `${file}${rank}`;
                  const cell = boardMap.get(square);
                  // Standard board: a1 is a dark square, h1 is light, so a
                  // square is dark when (file index + rank) is odd.
                  const dark = (FILES.indexOf(file) + Number(rank)) % 2 === 1;
                  const isSelected = selected === square;
                  const isTarget = targets.has(square);
                  const isCapture = isTarget && !!cell;
                  const isLast = snapshot.last_move
                    && (snapshot.last_move.from === square || snapshot.last_move.to === square);
                  const isHint = hintSquares.has(square);
                  const isCastleRook = castleRooks.has(square);
                  const isCheckedKing = snapshot.in_check && cell?.piece === 'K'
                    && cell.color === snapshot.turn && !statusOver;
                  return (
                    <button
                      key={square}
                      type="button"
                      role="gridcell"
                      aria-label={square}
                      className={[
                        'cg-square',
                        dark ? 'dark' : 'light',
                        isSelected ? 'selected' : '',
                        isLast ? 'last' : '',
                        isHint ? 'hint' : '',
                        isCastleRook ? 'castle-rook' : '',
                        isCheckedKing ? 'check' : '',
                      ].join(' ')}
                      onClick={() => handleSquareClick(square)}
                      disabled={!!promotion}
                    >
                      {fileIndex === 0 && <span className="cg-coord rank">{rank}</span>}
                      {rankIndex === 7 && <span className="cg-coord file">{file}</span>}
                      {cell && <PieceImage color={cell.color} piece={cell.piece} />}
                      {isTarget && !isCapture && <span className="cg-dot" aria-hidden="true" />}
                      {isCapture && <span className="cg-capture-ring" aria-hidden="true" />}
                    </button>
                  );
                })
              ))}
            </div>
          </div>

          <div className="cg-captured-bar bottom">
            <span className="cg-side-dot white" aria-hidden="true" />
            <CapturedRow pieces={capturedByUser} color={snapshot.user_color === 'white' ? 'black' : 'white'} />
            <span className="cg-captured-label">你</span>
          </div>
        </div>

        <aside className="cg-panel">
          <div className="cg-character-card">
            <div className={`cg-avatar ${characterImage ? 'has-image' : ''}`}>
              {characterImage
                ? <img src={characterImage} alt="角色头像" />
                : <span>{profileRef.current?.name?.slice(0, 1) || '棋'}</span>}
            </div>
            <div className="cg-character-meta">
              <strong>{profileRef.current?.name || 'YRChat'}</strong>
              <span className={`cg-turn-indicator ${thinking ? 'thinking' : ''}`}>
                {thinking ? '正在思考…' : statusOver ? '对局结束' : (userTurn ? '轮到你走' : 'AI 待走')}
              </span>
            </div>
            {snapshot.character_emotion !== '正常' && (
              <span className="cg-emotion-tag">{snapshot.character_emotion}</span>
            )}
          </div>

          <div className={`cg-comment ${comment ? snapshot.reaction_intensity : 'empty'}`} role="status">
            {comment || (thinking ? '棋子落下之前，先让我想想……' : '落子吧，我在这儿等你。')}
          </div>

          <div className="cg-movelist-card">
            <div className="cg-movelist-head">
              <span>着法</span>
              <span className="cg-ply-count">{snapshot.ply} 手</span>
            </div>
            <div className="cg-movelist">
              {movePairs.length === 0 ? (
                <div className="cg-movelist-empty">尚未落子</div>
              ) : (
                movePairs.map((row) => (
                  <div key={row.no} className="cg-move-row">
                    <span className="cg-move-no">{row.no}.</span>
                    <span className="cg-move-san">{row.white || '…'}</span>
                    <span className="cg-move-san">{row.black || ''}</span>
                  </div>
                ))
              )}
            </div>
          </div>

          <div className="cg-controls">
            {!statusOver ? (
              <>
                <button type="button" onClick={() => void showHint()} disabled={!userTurn || pending !== null}>
                  <HelpCircle size={16} aria-hidden="true" />提示
                </button>
                <button type="button" onClick={() => void undoMove()} disabled={!snapshot.can_undo || pending !== null}>
                  <Undo2 size={16} aria-hidden="true" />悔棋
                </button>
                <button type="button" className="danger" onClick={() => void resign()} disabled={pending !== null}>
                  <Flag size={16} aria-hidden="true" />认输
                </button>
              </>
            ) : (
              <button type="button" className="cg-primary" onClick={() => void startGame(userColor, difficulty)} disabled={pending !== null}>
                <RotateCcw size={16} aria-hidden="true" />再来一局
              </button>
            )}
          </div>

          {hint && !statusOver && (
            <div className="cg-hint-box">
              <Sparkles size={14} aria-hidden="true" />
              <span>建议 <b>{hint.san}</b>{hint.why ? ` · ${hint.why}` : ''}</span>
            </div>
          )}
          {error && (
            <div className="cg-error-panel">
              <div className="cg-error" role="alert">{error}</div>
              {snapshot.status === 'playing' && snapshot.ai_to_move && (
                <button
                  type="button"
                  className="cg-retry"
                  onClick={() => void runAiTurn(snapshot)}
                  disabled={pending !== null}
                >
                  AI 重新思考
                </button>
              )}
            </div>
          )}
        </aside>
      </section>

      {promotion && (
        <div className="cg-modal" role="dialog" aria-label="选择升变棋子">
          <div className="cg-promotion-card">
            <h3>升变为</h3>
            <div className="cg-promotion-options">
              {['q', 'r', 'b', 'n'].map((symbol) => {
                const move = promotion.options.find((option) => option.promotion === symbol);
                if (!move) return null;
                return (
                  <button key={symbol} type="button" onClick={() => choosePromotion(move)} aria-label={`升变为 ${symbol}`}>
                    <PieceImage color={snapshot.user_color} piece={symbol.toUpperCase()} />
                  </button>
                );
              })}
            </div>
            <button type="button" className="cg-promotion-cancel" onClick={() => setPromotion(null)}>取消</button>
          </div>
        </div>
      )}

      {statusOver && (
        <div className="cg-modal" role="dialog" aria-label="对局结果">
          <div className="cg-result-card">
            <span className="cg-result-kicker">
              {snapshot.status === 'checkmate' ? '将死' : snapshot.status === 'resigned' ? '认输' : '和棋'}
            </span>
            <h2>
              {snapshot.winner
                ? (snapshot.winner === snapshot.user_color ? '你赢了！' : `${profileRef.current?.name || 'AI'} 获胜`)
                : '平局收场'}
            </h2>
            {snapshot.winner && snapshot.winner !== snapshot.user_color && (
              <Crown size={30} className="cg-result-crown" aria-hidden="true" />
            )}
            <p>{snapshot.message}</p>
            <div className="cg-result-actions">
              <button type="button" className="cg-primary" onClick={() => void startGame(userColor, difficulty)} disabled={pending !== null}>
                <RotateCcw size={16} aria-hidden="true" />再来一局
              </button>
              <button type="button" onClick={() => void closeWindow()}>结束</button>
            </div>
          </div>
        </div>
      )}
    </main>
  );
}

document.body.className = 'chess';
const root = document.getElementById('root');
if (!root) throw new Error('Missing plugin root element');
ReactDOM.createRoot(root).render(
  <StrictMode>
    <ChessApp />
  </StrictMode>,
);
