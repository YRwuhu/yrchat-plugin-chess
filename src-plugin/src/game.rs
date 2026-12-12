//! Deterministic international-chess state built on `cozy-chess`.
//!
//! This module owns every rule that does not require a model: the board,
//! legal-move enumeration, applying moves, FEN/SAN/UCI serialization, game
//! status, take-backs, and the position briefs fed to the LLM. The actual
//! move *choices* still come from the model in `lib.rs`; here we only make sure
//! exactly one legal reply is ever accepted.

use cozy_chess::util::{display_san_move, display_uci_move, parse_san_move, parse_uci_move};
use cozy_chess::{Board, Color, GameStatus, Move as CozyMove, Piece, Square};
use serde::Serialize;

/// A snapshot of one occupied square, addressed the way the UI renders it.
#[derive(Clone, Serialize)]
pub struct PieceView {
    pub square: String,
    pub piece: String,
    pub color: String,
}

#[derive(Clone, Serialize)]
pub struct LegalMoveView {
    pub uci: String,
    pub san: String,
    pub from: String,
    pub to: String,
    pub promotion: Option<String>,
}

#[derive(Clone, Serialize)]
pub struct MoveRecordView {
    pub san: String,
    pub uci: String,
    pub ply: u32,
    /// "you" or "ai", relative to the human player.
    pub by: String,
}

#[derive(Clone, Serialize)]
pub struct LastMoveView {
    pub from: String,
    pub to: String,
}

#[derive(Clone, Serialize)]
pub struct CapturedView {
    /// Pieces the white side has lost (captured by black), as letters.
    pub white: Vec<String>,
    /// Pieces the black side has lost (captured by white), as letters.
    pub black: Vec<String>,
}

#[derive(Clone, Serialize)]
pub struct ChessSnapshot {
    /// Sparse list of occupied squares; empty squares are implied.
    pub board: Vec<PieceView>,
    pub turn: String,
    pub user_color: String,
    pub fen: String,
    /// Legal moves for the side to move. The UI filters by `from` when it is
    /// the human's turn; it is empty otherwise on purpose (the model decodes
    /// the AI side).
    pub legal_moves: Vec<LegalMoveView>,
    pub last_move: Option<LastMoveView>,
    pub in_check: bool,
    /// playing | checkmate | stalemate | draw | resigned
    pub status: String,
    /// "white" | "black" | null
    pub winner: Option<String>,
    pub moves: Vec<MoveRecordView>,
    pub captured: CapturedView,
    pub message: String,
    pub character_comment: Option<String>,
    pub character_emotion: String,
    pub reaction_intensity: String,
    pub difficulty: String,
    pub ply: u32,
    pub ai_to_move: bool,
    /// True when the human may ask for a take-back.
    pub can_undo: bool,
}

#[derive(Clone)]
pub struct MoveRecord {
    pub san: String,
    pub uci: String,
    pub from: String,
    pub to: String,
    pub ply: u32,
    pub mover: Color,
    /// The piece this move removed from the board, resolved before it was played.
    pub captured: Option<(Color, Piece)>,
}

#[derive(Clone)]
pub struct LegalMove {
    pub mv: CozyMove,
    pub uci: String,
    pub san: String,
}

pub struct ChessGame {
    board: Board,
    user_color: Color,
    difficulty: String,
    history: Vec<MoveRecord>,
    /// Board clones taken immediately before each half-move, for take-backs.
    positions: Vec<Board>,
    last_move: Option<LastMoveView>,
    character_name: String,
    character_comment: Option<String>,
    character_emotion: String,
    reaction_intensity: String,
    resigned: Option<Color>,
}

/// Position identity used for repetition detection: piece placement, side to
/// move, castling rights and the en passant square, without the clocks.
fn position_key(board: &Board) -> String {
    board
        .to_string()
        .split_whitespace()
        .take(4)
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn color_name(color: Color) -> &'static str {
    match color {
        Color::White => "white",
        Color::Black => "black",
    }
}

pub fn piece_letter(piece: Piece) -> &'static str {
    match piece {
        Piece::Pawn => "P",
        Piece::Knight => "N",
        Piece::Bishop => "B",
        Piece::Rook => "R",
        Piece::Queen => "Q",
        Piece::King => "K",
    }
}

fn normalize_difficulty(value: &str) -> String {
    match value {
        "casual" | "club" | "master" => value.to_string(),
        _ => "club".to_string(),
    }
}

fn normalize_color(value: &str, default: Color) -> Color {
    match value {
        "white" | "w" => Color::White,
        "black" | "b" => Color::Black,
        _ => default,
    }
}

impl ChessGame {
    pub fn new(character_name: String, user_color: Color, difficulty: String) -> Self {
        let character_name = if character_name.trim().is_empty() {
            "YRChat".to_string()
        } else {
            character_name
        };
        Self {
            board: Board::startpos(),
            user_color,
            difficulty: normalize_difficulty(&difficulty),
            history: Vec::new(),
            positions: Vec::new(),
            last_move: None,
            character_name,
            character_comment: None,
            character_emotion: "正常".to_string(),
            reaction_intensity: "subtle".to_string(),
            resigned: None,
        }
    }

    pub fn user_color(&self) -> Color {
        self.user_color
    }

    pub fn ai_color(&self) -> Color {
        !self.user_color
    }

    pub fn side_to_move(&self) -> Color {
        self.board.side_to_move()
    }

    pub fn is_ai_turn(&self) -> bool {
        self.resigned.is_none() && self.status_code() == "playing" && self.side_to_move() == self.ai_color()
    }

    pub fn ply(&self) -> u32 {
        self.history.len() as u32
    }

    pub fn difficulty(&self) -> &str {
        &self.difficulty
    }

    pub fn character_comment(&self) -> Option<&str> {
        self.character_comment.as_deref()
    }

    pub fn reaction_intensity(&self) -> &str {
        &self.reaction_intensity
    }

    fn has_any_legal_move(&self) -> bool {
        self.board.generate_moves(|_| true)
    }

    /// Classifies the terminal state. `Won` in cozy-chess is always checkmate
    /// of the side to move; `Drawn` is stalemate or the fifty-move rule.
    fn status_code(&self) -> &'static str {
        if self.resigned.is_some() {
            return "resigned";
        }
        match self.board.status() {
            GameStatus::Ongoing => {
                if self.repetition_count() >= 3 || self.insufficient_material() {
                    "draw"
                } else {
                    "playing"
                }
            }
            GameStatus::Won => "checkmate",
            GameStatus::Drawn => {
                if !self.has_any_legal_move() && self.board.checkers().is_empty() {
                    "stalemate"
                } else {
                    "draw"
                }
            }
        }
    }

    /// How many times the current position has occurred, counting the current
    /// one itself. `positions` holds every earlier position, so a count of
    /// three means the same position has been reached three times.
    fn repetition_count(&self) -> usize {
        let key = position_key(&self.board);
        self.positions
            .iter()
            .filter(|board| position_key(board) == key)
            .count()
            + 1
    }

    /// True when neither side can possibly deliver mate: no pawn, rook or
    /// queen left, and at most one minor piece on the whole board.
    fn insufficient_material(&self) -> bool {
        if !self.board.pieces(Piece::Pawn).is_empty()
            || !self.board.pieces(Piece::Rook).is_empty()
            || !self.board.pieces(Piece::Queen).is_empty()
        {
            return false;
        }
        let minors = self.board.pieces(Piece::Knight).len() + self.board.pieces(Piece::Bishop).len();
        minors <= 1
    }

    /// A take-back is only offered once the human has actually moved, or when
    /// a resignation can be lifted. Otherwise a black-side player could rewind
    /// the opening reply and stall the game on the opponent's turn.
    fn can_undo(&self) -> bool {
        self.resigned.is_some() || self.history.iter().any(|record| record.mover == self.user_color)
    }

    fn winner_color(&self) -> Option<Color> {
        if let Some(loser) = self.resigned {
            return Some(!loser);
        }
        match self.board.status() {
            GameStatus::Won => Some(!self.board.side_to_move()),
            _ => None,
        }
    }

    fn player_label(&self, color: Color) -> String {
        if color == self.user_color {
            "你".to_string()
        } else {
            self.character_name.clone()
        }
    }

    fn legal_moves(&self) -> Vec<LegalMove> {
        let mut out = Vec::new();
        self.board.generate_moves(|moves| {
            for mv in moves {
                out.push(LegalMove {
                    mv,
                    uci: display_uci_move(&self.board, mv).to_string(),
                    san: display_san_move(&self.board, mv).to_string(),
                });
            }
            false
        });
        out
    }

    fn captured(&self) -> CapturedView {
        let mut view = CapturedView {
            white: Vec::new(),
            black: Vec::new(),
        };
        for record in &self.history {
            let Some((color, piece)) = record.captured else {
                continue;
            };
            match color {
                Color::White => view.white.push(piece_letter(piece).to_string()),
                Color::Black => view.black.push(piece_letter(piece).to_string()),
            }
        }
        view
    }

    fn message(&self, status: &str) -> String {
        let to_move = self.side_to_move();
        let label = self.player_label(to_move);
        let in_check = !self.board.checkers().is_empty();
        match status {
            "checkmate" => {
                let winner = self.winner_color().unwrap_or(!to_move);
                format!("{}获胜：将死", self.player_label(winner))
            }
            "stalemate" => "逼和：和棋".to_string(),
            "draw" => {
                if self.repetition_count() >= 3 {
                    "三次重复局面：和棋".to_string()
                } else if self.insufficient_material() {
                    "子力不足：和棋".to_string()
                } else {
                    "和棋".to_string()
                }
            }
            "resigned" => {
                let loser = self.resigned.unwrap();
                format!("{}认输，{}获胜", self.player_label(loser), self.player_label(!loser))
            }
            _ => {
                if in_check {
                    format!("将军！轮到{}走棋", label)
                } else if to_move == self.ai_color() {
                    format!("轮到{}思考", label)
                } else {
                    "轮到你走棋".to_string()
                }
            }
        }
    }

    pub fn snapshot(&self) -> ChessSnapshot {
        let board = Square::ALL
            .iter()
            .filter_map(|&square| {
                let piece = self.board.piece_on(square)?;
                let color = self.board.color_on(square)?;
                Some(PieceView {
                    square: square.to_string(),
                    piece: piece_letter(piece).to_string(),
                    color: color_name(color).to_string(),
                })
            })
            .collect::<Vec<_>>();

        let status = self.status_code();
        let user_turn = status == "playing" && self.side_to_move() == self.user_color;
        let legal_moves = if user_turn {
            self.legal_moves()
                .into_iter()
                .map(|mv| LegalMoveView {
                    from: mv.uci.chars().take(2).collect(),
                    to: mv.uci.chars().skip(2).take(2).collect(),
                    promotion: mv.uci.chars().nth(4).map(|c| c.to_string()),
                    uci: mv.uci,
                    san: mv.san,
                })
                .collect()
        } else {
            Vec::new()
        };

        ChessSnapshot {
            board,
            turn: color_name(self.side_to_move()).to_string(),
            user_color: color_name(self.user_color).to_string(),
            fen: self.board.to_string(),
            legal_moves,
            last_move: self.last_move.clone(),
            in_check: !self.board.checkers().is_empty(),
            status: status.to_string(),
            winner: self.winner_color().map(|c| color_name(c).to_string()),
            moves: self
                .history
                .iter()
                .map(|record| MoveRecordView {
                    san: record.san.clone(),
                    uci: record.uci.clone(),
                    ply: record.ply,
                    by: if record.mover == self.user_color {
                        "you".to_string()
                    } else {
                        "ai".to_string()
                    },
                })
                .collect(),
            captured: self.captured(),
            message: self.message(status),
            character_comment: self.character_comment.clone(),
            character_emotion: self.character_emotion.clone(),
            reaction_intensity: self.reaction_intensity.clone(),
            difficulty: self.difficulty.clone(),
            ply: self.ply(),
            ai_to_move: self.is_ai_turn(),
            can_undo: self.can_undo(),
        }
    }

    /// Resolves a caller-supplied move string into a legal `cozy-chess` move.
    /// Accepts standard UCI (including UCI castling), SAN, and the library's
    /// native king-captures-rook form, so both the UI and the model have slack.
    fn resolve_move(&self, raw: &str) -> Result<CozyMove, String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err("走法为空".to_string());
        }
        let parsed = parse_uci_move(&self.board, trimmed)
            .or_else(|_| parse_san_move(&self.board, trimmed))
            .or_else(|_| trimmed.parse::<CozyMove>())
            .map_err(|_| format!("无法识别的走法：{trimmed}"))?;
        self.legal_moves()
            .into_iter()
            .find(|legal| legal.mv == parsed)
            .map(|legal| legal.mv)
            .ok_or_else(|| format!("非法走法：{trimmed}"))
    }

    /// The piece a move removes from the board, resolved before it is played.
    /// En passant leaves the destination square empty, so the pawn standing
    /// beside the moving pawn is the one that falls.
    fn captured_piece(&self, mv: CozyMove) -> Option<(Color, Piece)> {
        if let Some(piece) = self.board.piece_on(mv.to) {
            return self.board.color_on(mv.to).map(|color| (color, piece));
        }
        if self.board.piece_on(mv.from) != Some(Piece::Pawn) || mv.from.file() == mv.to.file() {
            return None;
        }
        let square = Square::new(mv.to.file(), mv.from.rank());
        if self.board.piece_on(square) == Some(Piece::Pawn) {
            return Some((!self.board.side_to_move(), Piece::Pawn));
        }
        None
    }

    fn record_and_play(&mut self, mv: CozyMove) {
        let mover = self.board.side_to_move();
        let san = display_san_move(&self.board, mv).to_string();
        let uci = display_uci_move(&self.board, mv).to_string();
        let from = uci.chars().take(2).collect::<String>();
        let to = uci.chars().skip(2).take(2).collect::<String>();
        let captured = self.captured_piece(mv);
        self.positions.push(self.board.clone());
        self.board.play(mv);
        let ply = self.history.len() as u32 + 1;
        self.history.push(MoveRecord {
            san,
            uci,
            from: from.clone(),
            to: to.clone(),
            ply,
            mover,
            captured,
        });
        self.last_move = Some(LastMoveView { from, to });
        // A fresh move invalidates the previous turn's banter.
        self.character_comment = None;
        self.reaction_intensity = "subtle".to_string();
    }

    pub fn play_user(&mut self, uci: &str, expected_ply: Option<u32>) -> Result<(), String> {
        if self.status_code() != "playing" {
            return Err("对局已经结束".to_string());
        }
        if expected_ply.is_some_and(|ply| ply != self.ply()) {
            return Err("[state_conflict] 棋局状态已经更新".to_string());
        }
        if self.side_to_move() != self.user_color {
            return Err("[state_conflict] 现在不是你的回合".to_string());
        }
        let mv = self.resolve_move(uci)?;
        self.record_and_play(mv);
        Ok(())
    }

    pub fn play_ai(&mut self, raw: &str) -> Result<String, String> {
        if !self.is_ai_turn() {
            return Err("[state_conflict] 现在不是对手的回合".to_string());
        }
        let mv = self.resolve_move(raw)?;
        let san = display_san_move(&self.board, mv).to_string();
        self.record_and_play(mv);
        Ok(san)
    }

    pub fn resign(&mut self) -> Result<(), String> {
        if self.status_code() != "playing" {
            return Err("对局已经结束".to_string());
        }
        self.resigned = Some(self.user_color);
        Ok(())
    }

    pub fn undo(&mut self) -> Result<(), String> {
        if !self.can_undo() {
            return Err("没有可以撤销的走法".to_string());
        }
        // A resignation is simply lifted; a normal undo rewinds at least the
        // most recent half-move and then keeps rewinding until it is the
        // human's turn again (their own move plus the AI reply).
        self.resigned = None;
        if !self.history.is_empty() {
            self.pop_half_move();
            while !self.history.is_empty() && self.board.side_to_move() != self.user_color {
                self.pop_half_move();
            }
        }
        Ok(())
    }

    fn pop_half_move(&mut self) {
        if let Some(board) = self.positions.pop() {
            self.board = board;
        }
        self.history.pop();
        self.last_move = self.history.last().map(|record| LastMoveView {
            from: record.from.clone(),
            to: record.to.clone(),
        });
        self.character_comment = None;
        self.reaction_intensity = "subtle".to_string();
    }

    pub fn set_character_reaction(
        &mut self,
        ply: u32,
        comment: String,
        emotion: String,
        intensity: String,
    ) -> bool {
        if self.ply() != ply {
            return false;
        }
        if !comment.trim().is_empty() {
            self.character_comment = Some(comment);
        }
        if !emotion.trim().is_empty() {
            self.character_emotion = emotion;
        }
        if matches!(intensity.as_str(), "subtle" | "medium" | "strong") {
            self.reaction_intensity = intensity;
        }
        true
    }

    pub fn scene_summary(&self) -> String {
        let side = self.side_to_move();
        let status = self.status_code();
        let outcome = match status {
            "checkmate" | "resigned" => self
                .winner_color()
                .map(|w| format!("{}获胜", self.player_label(w)))
                .unwrap_or_else(|| "已分出胜负".to_string()),
            "stalemate" => "逼和".to_string(),
            "draw" => "和棋".to_string(),
            _ => "对局进行中".to_string(),
        };
        let last = self
            .last_move
            .as_ref()
            .map(|lm| format!("{}->{}", lm.from, lm.to))
            .unwrap_or_else(|| "无".to_string());
        let sans = self.move_sequence();
        format!(
            "你执{ai}，用户执{user}。当前轮到{side}方走棋。FEN：{fen}\n最近一步：{last}\n着法记录：{sans}\n局况：{outcome}\n{diagram}",
            ai = color_zh(self.ai_color()),
            user = color_zh(self.user_color),
            side = color_zh(side),
            fen = self.board,
            last = last,
            sans = if sans.is_empty() { "尚未落子".to_string() } else { sans },
            outcome = outcome,
            diagram = self.ascii_board(),
        )
    }

    /// A compact human-readable board the model can reason over.
    pub fn ascii_board(&self) -> String {
        let mut out = String::new();
        for rank in (0..8).rev() {
            out.push_str(&format!("{} ", rank + 1));
            for file in 0..8 {
                let square = Square::new(
                    cozy_chess::File::index(file),
                    cozy_chess::Rank::index(rank),
                );
                let cell = match (self.board.color_on(square), self.board.piece_on(square)) {
                    (Some(Color::White), Some(piece)) => piece_letter(piece).to_string(),
                    (Some(Color::Black), Some(piece)) => piece_letter(piece).to_lowercase(),
                    _ => ".".to_string(),
                };
                out.push_str(&cell);
                out.push(' ');
            }
            out.push('\n');
        }
        out.push_str("  a b c d e f g h\n");
        out
    }

    pub fn legal_moves_text(&self) -> String {
        let moves = self.legal_moves();
        if moves.is_empty() {
            return "无合法着法".to_string();
        }
        moves
            .into_iter()
            .map(|mv| if mv.san == mv.uci { mv.uci } else { format!("{} {}", mv.uci, mv.san) })
            .collect::<Vec<_>>()
            .join("、")
    }

    /// Every legal move as a plain UCI string, used to scan model output.
    pub fn legal_uci_list(&self) -> Vec<String> {
        self.legal_moves().into_iter().map(|mv| mv.uci).collect()
    }

    /// Confirms a caller string names a legal move and returns its canonical
    /// `(uci, san)` pair, or `None` when it does not.
    pub fn describe_legal(&self, raw: &str) -> Option<(String, String)> {
        let mv = self.resolve_move(raw).ok()?;
        Some((
            display_uci_move(&self.board, mv).to_string(),
            display_san_move(&self.board, mv).to_string(),
        ))
    }

    pub fn position_brief(&self) -> String {
        let in_check = !self.board.checkers().is_empty();
        format!(
            "当前轮到{side}方走棋，英文记号 {side_en}。\nFEN：{fen}\n{diagram}是否被将军：{check}\n最近一步：{last}\n你的合法着法，只能从中选择一步：\n{legal}",
            side = color_zh(self.side_to_move()),
            side_en = color_name(self.side_to_move()),
            fen = self.board,
            diagram = self.ascii_board(),
            check = if in_check { "是" } else { "否" },
            last = self
                .last_move
                .as_ref()
                .map(|lm| format!("{}->{}", lm.from, lm.to))
                .unwrap_or_else(|| "无".to_string()),
            legal = self.legal_moves_text(),
        )
    }

    /// Human-readable move sequence for the commentary model.
    pub fn move_sequence(&self) -> String {
        if self.history.is_empty() {
            return "尚未落子".to_string();
        }
        let mut out = String::new();
        for record in &self.history {
            if record.mover == Color::White {
                out.push_str(&format!("{}. ", record.ply.div_ceil(2)));
            }
            out.push_str(&record.san);
            out.push(' ');
        }
        out.trim_end().to_string()
    }
}

pub fn color_zh(color: Color) -> &'static str {
    match color {
        Color::White => "白",
        Color::Black => "黑",
    }
}

pub fn difficulty_guidance(difficulty: &str) -> &'static str {
    match difficulty {
        "casual" => "你是一位休闲棋友：可以走自然但并非最优的着法，偶尔错过对方的威胁，不必刻意计算复杂战术，让对局轻松有趣。",
        "master" => "你是一位经验丰富的高手：尽量寻找最佳着法，重视王的安全、子力活跃与战术组合，但不必做超长计算。",
        _ => "你是一位业余俱乐部棋手：走出合理的开局与基本战术，注意保护子力和王的安全即可。",
    }
}

pub fn parse_user_color(value: &str) -> Color {
    normalize_color(value, Color::White)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fresh() -> ChessGame {
        ChessGame::new("ATRI".to_string(), Color::White, "club".to_string())
    }

    #[test]
    fn start_position_has_twenty_legal_moves_and_white_to_move() {
        let game = fresh();
        let snapshot = game.snapshot();
        assert_eq!(snapshot.turn, "white");
        assert_eq!(snapshot.legal_moves.len(), 20);
        assert_eq!(snapshot.status, "playing");
        assert!(snapshot.board.len() == 32);
        assert!(!snapshot.ai_to_move);
    }

    #[test]
    fn user_move_is_applied_and_ai_turn_follows() {
        let mut game = fresh();
        game.play_user("e2e4", Some(0)).unwrap();
        assert_eq!(game.side_to_move(), Color::Black);
        assert!(game.is_ai_turn());
        let snapshot = game.snapshot();
        assert_eq!(snapshot.moves.len(), 1);
        assert_eq!(snapshot.moves[0].san, "e4");
        assert_eq!(snapshot.moves[0].by, "you");
        assert_eq!(snapshot.last_move.as_ref().unwrap().from, "e2");
    }

    #[test]
    fn illegal_and_out_of_turn_moves_are_rejected() {
        let mut game = fresh();
        assert!(game.play_user("e2e5", Some(0)).is_err());
        assert!(game.play_user("e7e5", Some(0)).is_err());
        game.play_user("e2e4", Some(0)).unwrap();
        assert!(game
            .play_user("d2d4", Some(1))
            .unwrap_err()
            .contains("state_conflict"));
        assert!(game
            .play_user("d2d4", Some(0))
            .unwrap_err()
            .contains("state_conflict"));
    }

    #[test]
    fn staleness_guard_rejects_old_turn() {
        let mut game = fresh();
        game.play_user("e2e4", Some(0)).unwrap();
        game.play_ai("e7e5").unwrap();
        // now ply == 2, it is white's turn
        assert!(game.play_user("g1f3", Some(0)).is_err());
        game.play_user("g1f3", Some(2)).unwrap();
    }

    #[test]
    fn ai_rejects_garbage_without_touching_the_board() {
        let mut game = fresh();
        game.play_user("e2e4", Some(0)).unwrap();
        assert_eq!(game.play_ai("e7e5").unwrap(), "e5");

        // Garbage is rejected outright: no fallback reply may touch the board.
        let mut game = ChessGame::new("ATRI".to_string(), Color::Black, "club".to_string());
        game.play_ai("e2e4").unwrap();
        game.play_user("e7e5", Some(1)).unwrap();
        assert!(game.play_ai("this is not a move").is_err());
        let snapshot = game.snapshot();
        assert_eq!(snapshot.moves.len(), 2);
        assert_eq!(snapshot.turn, "white");
    }

    #[test]
    fn promotion_is_a_legal_uci_with_five_chars() {
        let mut game = ChessGame::new("ATRI".to_string(), Color::White, "club".to_string());
        game.board = "8/P7/8/8/8/8/8/k6K w - - 0 1".parse().unwrap();
        let promotions = game
            .snapshot()
            .legal_moves
            .into_iter()
            .filter(|mv| mv.promotion.is_some())
            .count();
        assert_eq!(promotions, 4);
        game.play_user("a7a8q", Some(0)).unwrap();
        assert_eq!(game.snapshot().moves.last().unwrap().san, "a8=Q+");
    }

    #[test]
    fn castling_is_recognised_by_standard_uci() {
        let mut game = ChessGame::new("ATRI".to_string(), Color::White, "club".to_string());
        game.board = "r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1".parse().unwrap();
        game.play_user("e1g1", Some(0)).unwrap();
        assert_eq!(game.snapshot().moves.last().unwrap().san, "O-O");
    }

    #[test]
    fn checkmate_status_reports_the_winner() {
        // Fool's mate: white has just been checkmated.
        let mut game = ChessGame::new("ATRI".to_string(), Color::White, "club".to_string());
        for mv in ["f2f3", "e7e5", "g2g4", "d8h4"] {
            if game.side_to_move() == Color::White {
                game.play_user(mv, None).unwrap();
            } else {
                game.play_ai(mv).unwrap();
            }
        }
        let snapshot = game.snapshot();
        assert_eq!(snapshot.status, "checkmate");
        assert_eq!(snapshot.winner.as_deref(), Some("black"));
        assert!(snapshot.message.contains("获胜"));
    }

    #[test]
    fn resignation_and_undo_restore_play() {
        let mut game = fresh();
        game.play_user("e2e4", Some(0)).unwrap();
        game.play_ai("e7e5").unwrap();
        game.resign().unwrap();
        assert_eq!(game.snapshot().status, "resigned");
        game.undo().unwrap();
        assert_eq!(game.snapshot().status, "playing");
        // undo also pops the last two half-moves back to the start.
        assert!(game.history.len() <= 1);
    }

    #[test]
    fn undo_returns_to_user_turn_after_ai_reply() {
        let mut game = fresh();
        game.play_user("e2e4", Some(0)).unwrap();
        game.play_ai("e7e5").unwrap();
        assert_eq!(game.ply(), 2);
        game.undo().unwrap();
        assert_eq!(game.ply(), 0);
        assert_eq!(game.side_to_move(), Color::White);
    }

    #[test]
    fn captured_pieces_are_counted() {
        let mut game = fresh();
        game.play_user("e2e4", Some(0)).unwrap();
        game.play_ai("d7d5").unwrap();
        game.play_user("e4d5", Some(2)).unwrap();
        let captured = game.snapshot().captured;
        assert_eq!(captured.black, vec!["P".to_string()]);
    }

    #[test]
    fn captured_pieces_track_a_promotion_capture() {
        let mut game = ChessGame::new("ATRI".to_string(), Color::White, "club".to_string());
        game.board = "1r6/P7/8/8/8/8/8/k6K w - - 0 1".parse().unwrap();
        game.play_user("a7b8q", Some(0)).unwrap();
        let captured = game.snapshot().captured;
        assert_eq!(captured.black, vec!["R".to_string()]);
        assert!(captured.white.is_empty());
    }

    #[test]
    fn threefold_repetition_is_a_draw() {
        let mut game = fresh();
        let cycle = ["g1f3", "g8f6", "f3g1", "f6g8"];
        for uci in cycle {
            if game.side_to_move() == Color::White {
                game.play_user(uci, None).unwrap();
            } else {
                game.play_ai(uci).unwrap();
            }
        }
        // One cycle back to the start: the position has been reached twice.
        assert_eq!(game.repetition_count(), 2);
        assert_eq!(game.snapshot().status, "playing");
        for uci in cycle {
            if game.side_to_move() == Color::White {
                game.play_user(uci, None).unwrap();
            } else {
                game.play_ai(uci).unwrap();
            }
        }
        // A second cycle: the position has been reached three times.
        assert_eq!(game.repetition_count(), 3);
        let snapshot = game.snapshot();
        assert_eq!(snapshot.status, "draw");
        assert!(snapshot.message.contains("三次重复局面"));
    }

    #[test]
    fn insufficient_material_is_a_draw() {
        let mut game = ChessGame::new("ATRI".to_string(), Color::White, "club".to_string());
        game.board = "k7/8/8/8/8/8/8/7K w - - 0 1".parse().unwrap();
        assert!(game.insufficient_material());
        let snapshot = game.snapshot();
        assert_eq!(snapshot.status, "draw");
        assert!(snapshot.message.contains("子力不足"));
    }

    #[test]
    fn black_user_cannot_undo_before_their_own_move() {
        let mut game = ChessGame::new("ATRI".to_string(), Color::Black, "club".to_string());
        game.play_ai("e2e4").unwrap();
        assert!(!game.snapshot().can_undo);
        assert!(game.undo().is_err());
    }

    #[test]
    fn character_reaction_is_turn_scoped() {
        let mut game = fresh();
        game.play_user("e2e4", Some(0)).unwrap();
        game.play_ai("e7e5").unwrap();
        let ply = game.ply();
        assert!(game.set_character_reaction(
            ply,
            "这一步我早就料到了。".to_string(),
            "自信".to_string(),
            "medium".to_string()
        ));
        assert_eq!(game.character_comment(), Some("这一步我早就料到了。"));
        assert!(!game.set_character_reaction(
            ply + 5,
            "过期的台词".to_string(),
            "正常".to_string(),
            "subtle".to_string()
        ));
    }
}

