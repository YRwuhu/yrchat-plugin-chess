/** Shared data contracts between the React UI and the Rust/WASM core. */

export type Side = 'white' | 'black';
export type Difficulty = 'casual' | 'club' | 'master';

export interface PieceView {
  /** Square name such as "e4". */
  square: string;
  /** One of P N B R Q K (uppercase). The color field disambiguates. */
  piece: string;
  color: Side;
}

export interface LegalMoveView {
  uci: string;
  san: string;
  from: string;
  to: string;
  promotion: string | null;
}

export interface MoveRecordView {
  san: string;
  uci: string;
  ply: number;
  by: 'you' | 'ai';
}

export interface LastMoveView {
  from: string;
  to: string;
}

export interface CapturedView {
  /** White pieces captured (by black). */
  white: string[];
  /** Black pieces captured (by white). */
  black: string[];
}

export type GameStatus = 'playing' | 'checkmate' | 'stalemate' | 'draw' | 'resigned';

export interface ChessSnapshot {
  board: PieceView[];
  turn: Side;
  user_color: Side;
  fen: string;
  /** Populated only when it is the human's turn. */
  legal_moves: LegalMoveView[];
  last_move: LastMoveView | null;
  in_check: boolean;
  status: GameStatus;
  winner: Side | null;
  moves: MoveRecordView[];
  captured: CapturedView;
  message: string;
  character_comment: string | null;
  character_emotion: string;
  reaction_intensity: 'subtle' | 'medium' | 'strong';
  difficulty: Difficulty;
  ply: number;
  ai_to_move: boolean;
  can_undo: boolean;
}

export interface HintResult {
  uci: string;
  san: string;
  why: string;
}

export interface TachieAsset {
  data_url: string;
  width: number;
  height: number;
  size_pct: number;
}

export interface CharacterProfile {
  name: string;
  prompt: string;
  prompt_style: string;
  default_emotion: string;
  emotions: string[];
  avatar: TachieAsset | null;
}
