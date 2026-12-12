//! YRChat international-chess plugin: protocol, AI move selection, banter,
//! hints, and character integration.
//!
//! Rules are fully deterministic (`game.rs`); the model is the sole decision
//! maker for which legal move to play, for suggestions, and for in-character
//! commentary. Every model reply is parsed and validated against the legal
//! move set before it can touch the board.

mod game;

use game::{color_zh, difficulty_guidance, parse_user_color, ChessGame};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use yrchat_plugin_sdk::{
    export_plugin, AiChatRequest, CharacterEmotionRequest, CharacterProfileRequest, Plugin,
    PluginHostResult, PluginResponse,
};

#[derive(Default)]
struct ChessPlugin {
    game: Option<ChessGame>,
    generation: u64,
}

#[derive(Deserialize, Serialize)]
enum Continuation {
    AiMove {
        generation: u64,
        ply: u32,
    },
    Hint {
        generation: u64,
        ply: u32,
    },
    Comment {
        generation: u64,
        ply: u32,
        fallback: String,
        intensity: String,
    },
    TachieEmotion {
        generation: u64,
    },
    Profile,
}

fn complete(value: Value) -> PluginResponse<Continuation> {
    PluginResponse::complete(value)
}

fn error(message: impl Into<String>) -> PluginResponse<Continuation> {
    PluginResponse::error(message)
}

fn snapshot(game: &ChessGame) -> PluginResponse<Continuation> {
    match serde_json::to_value(game.snapshot()) {
        Ok(value) => complete(value),
        Err(reason) => error(format!("无法序列化棋局：{reason}")),
    }
}

fn current_state(state: &mut ChessPlugin) -> PluginResponse<Continuation> {
    match state.game.as_ref() {
        Some(game) => snapshot(game),
        None => error("尚未开始棋局"),
    }
}

/// Strips common Markdown code fences a model may wrap JSON in.
fn strip_fences(raw: &str) -> &str {
    let trimmed = raw.trim();
    let without_open = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```JSON"))
        .or_else(|| trimmed.strip_prefix("```"))
        .unwrap_or(trimmed);
    without_open
        .strip_suffix("```")
        .unwrap_or(without_open)
        .trim()
}

#[derive(Deserialize)]
struct AiMoveReply {
    #[serde(default)]
    r#move: String,
    #[serde(default)]
    comment: String,
    #[serde(default)]
    emotion: String,
    #[serde(default)]
    intensity: String,
}

#[derive(Deserialize)]
struct HintReply {
    #[serde(default)]
    r#move: String,
    #[serde(default)]
    why: String,
}

/// Finds the first legal UCI move mentioned anywhere in a model response.
fn scan_legal_move(game: &ChessGame, haystack: &str) -> Option<String> {
    let lowered = haystack.to_ascii_lowercase();
    let legal = game.legal_uci_list();
    // Prefer the longest legal strings first so promotion moves (5 chars) win
    // over a same-prefix 4-char move.
    let mut candidates = legal;
    candidates.sort_by_key(|uci| std::cmp::Reverse(uci.len()));
    candidates
        .into_iter()
        .find(|uci| lowered.contains(&uci.to_ascii_lowercase()))
}

fn parse_ai_move(game: &ChessGame, raw: &str) -> Option<(String, AiMoveReply)> {
    let cleaned = strip_fences(raw);
    let reply = serde_json::from_str::<AiMoveReply>(cleaned).unwrap_or(AiMoveReply {
        r#move: String::new(),
        comment: String::new(),
        emotion: String::new(),
        intensity: String::new(),
    });
    let named = game
        .describe_legal(&reply.r#move)
        .map(|(uci, _san)| uci)
        .or_else(|| scan_legal_move(game, cleaned));
    named.map(|move_uci| (move_uci, reply))
}

fn parse_hint(game: &ChessGame, raw: &str) -> Option<(String, String, String)> {
    let cleaned = strip_fences(raw);
    let reply = serde_json::from_str::<HintReply>(cleaned).unwrap_or(HintReply {
        r#move: String::new(),
        why: String::new(),
    });
    let (uci, san) = game
        .describe_legal(&reply.r#move)
        .or_else(|| scan_legal_move(game, cleaned).and_then(|uci| game.describe_legal(&uci)))?;
    Some((uci, san, reply.why))
}

fn sanitize_line(text: &str, limit: usize) -> String {
    let stripped = text.replace(
        ['\r', '\n', '"', '“', '”', '·', '(', ')', '（', '）'],
        " ",
    );
    let stripped = strip_caps_words(&stripped);
    stripped
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim()
        .chars()
        .take(limit)
        .collect()
}

/// Drops runs of two or more consecutive ASCII capitals that form a whole
/// word, which is how the UI rule bans all-caps English words in generated
/// lines. A capital run followed by lowercase letters belongs to a mixed-case
/// word such as a character name, so it is kept; single capitals are kept too
/// so piece letters survive.
fn strip_caps_words(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < chars.len() {
        if !chars[index].is_ascii_uppercase() {
            out.push(chars[index]);
            index += 1;
            continue;
        }
        let start = index;
        while index < chars.len() && chars[index].is_ascii_uppercase() {
            index += 1;
        }
        let run_len = index - start;
        let followed_by_lower = chars
            .get(index)
            .is_some_and(|ch| ch.is_ascii_lowercase());
        if run_len >= 2 && !followed_by_lower {
            // Drop the all-caps word.
            continue;
        }
        out.extend(chars[start..index].iter());
    }
    out
}

fn ai_move_system(difficulty: &str) -> String {
    format!(
        "你正在以当前角色本人的身份与用户对弈国际象棋，棋步与台词都由你决定。{}\
         首要任务是从下方给出的合法着法列表中，为当前行棋方选出你认为最有利的一步，棋力优先；\
         然后再用一句自然、简短的中文说出这步棋的想法或临场吐槽。不得虚构合法着法列表之外的走法，\
         不得代替用户落子，不得改动局面。只输出一个 JSON 对象：\
         {{\"move\":\"合法着法列表中的某个 UCI 走法\",\"comment\":\"一句不超过 30 字的中文台词\",\"emotion\":\"立绘表情名\",\"intensity\":\"subtle|medium|strong\"}}。\
         台词和理由里不要使用中点、括号，也不要使用全大写的英文单词。\
         不要输出 JSON 之外的任何文字，不要使用代码块。",
        difficulty_guidance(difficulty)
    )
}

fn ai_move_request(
    state: &ChessPlugin,
    game: &ChessGame,
) -> PluginResponse<Continuation> {
    let ply = game.ply();
    let side = color_zh(game.side_to_move());
    PluginResponse::ai_chat(
        AiChatRequest {
            system: ai_move_system(game.difficulty()),
            user: format!(
                "当前局况：你执{ai}，用户执{user}。现在由{side}方行棋。\n{pos}\n请严格从上面的合法着法中选择一步。",
                ai = color_zh(game.ai_color()),
                user = color_zh(game.user_color()),
                side = side,
                pos = game.position_brief(),
            ),
            use_character: true,
        },
        Continuation::AiMove {
            generation: state.generation,
            ply,
        },
    )
}

fn comment_request(
    state: &ChessPlugin,
    game: &ChessGame,
) -> PluginResponse<Continuation> {
    let ply = game.ply();
    let fallback = game.character_comment().unwrap_or("").to_string();
    let intensity = game.reaction_intensity().to_string();
    let scene = game.scene_summary();
    PluginResponse::ai_chat(
        AiChatRequest {
            system: "你正在以当前角色本人的人格、口癖和说话风格旁观一局正在进行的国际象棋对弈。必须遵循宿主提供的角色设定，不要使用通用旁白或系统口吻；角色设定中与输出格式冲突的要求本次不适用。只输出一个 JSON 对象：{\"comment\":\"一句自然简短的中文点评\",\"emotion\":\"立绘表情名\",\"intensity\":\"subtle|medium|strong\"}。点评要像角色本人临场说出的一句话，不解释规则，不虚构未发生的走法。台词和理由里不要使用中点、括号，也不要使用全大写的英文单词。".to_string(),
            user: format!("请点评当前的棋局：\n{scene}"),
            use_character: true,
        },
        Continuation::Comment {
            generation: state.generation,
            ply,
            fallback,
            intensity,
        },
    )
}

fn start_game(state: &mut ChessPlugin, payload: &Value) -> PluginResponse<Continuation> {
    let user_color = parse_user_color(
        payload
            .get("userColor")
            .and_then(Value::as_str)
            .unwrap_or("white"),
    );
    let difficulty = payload
        .get("difficulty")
        .and_then(Value::as_str)
        .unwrap_or("club")
        .to_string();
    // Older UI builds still send the seed fields; the core no longer needs
    // them, so they are read and ignored.
    let _seed_high = payload.get("seedHigh").and_then(Value::as_u64).unwrap_or(0);
    let _seed_low = payload.get("seedLow").and_then(Value::as_u64).unwrap_or(0);
    let name = payload
        .get("_host")
        .and_then(|host| host.get("characterName"))
        .or_else(|| payload.get("characterName"))
        .and_then(Value::as_str)
        .unwrap_or("YRChat")
        .trim()
        .to_string();
    state.generation = state.generation.wrapping_add(1).max(1);
    state.game = Some(ChessGame::new(name, user_color, difficulty));
    current_state(state)
}

fn play_move(state: &mut ChessPlugin, payload: &Value) -> PluginResponse<Continuation> {
    let Some(uci) = payload.get("uci").and_then(Value::as_str) else {
        return error("缺少走法");
    };
    let expected_ply = payload
        .get("expectedPly")
        .and_then(Value::as_u64)
        .and_then(|ply| u32::try_from(ply).ok());
    let Some(game) = state.game.as_mut() else {
        return error("尚未开始棋局");
    };
    match game.play_user(uci, expected_ply) {
        Ok(()) => snapshot(game),
        Err(reason) => error(reason),
    }
}

fn ai_move(state: &mut ChessPlugin) -> PluginResponse<Continuation> {
    let Some(game) = state.game.as_ref() else {
        return error("尚未开始棋局");
    };
    if !game.is_ai_turn() {
        // Nothing for the model to do; just report the current position.
        return snapshot(game);
    }
    ai_move_request(state, game)
}

fn hint(state: &mut ChessPlugin) -> PluginResponse<Continuation> {
    let Some(game) = state.game.as_ref() else {
        return error("尚未开始棋局");
    };
    let ply = game.ply();
    PluginResponse::ai_chat(
        AiChatRequest {
            system: "你是国际象棋教练。请从给出的合法着法列表中，为用户当前行棋方挑选一步稳健的好棋，并简短说明理由。只输出一个 JSON 对象：{\"move\":\"合法着法列表中的某个 UCI 走法\",\"why\":\"不超过 40 字的中文理由\"}，台词和理由里不要使用中点、括号，也不要使用全大写的英文单词。不要输出 JSON 之外的任何文字。".to_string(),
            user: format!("请为用户推荐一步棋。\n{}", game.position_brief()),
            use_character: false,
        },
        Continuation::Hint {
            generation: state.generation,
            ply,
        },
    )
}

fn comment(state: &mut ChessPlugin) -> PluginResponse<Continuation> {
    let Some(game) = state.game.as_ref() else {
        return error("尚未开始棋局");
    };
    comment_request(state, game)
}

fn request_profile(payload: &Value) -> PluginResponse<Continuation> {
    PluginResponse::character_profile(
        CharacterProfileRequest {
            emotion: payload
                .get("emotion")
                .and_then(Value::as_str)
                .map(str::to_string),
        },
        Continuation::Profile,
    )
}

impl Plugin for ChessPlugin {
    type Continuation = Continuation;

    fn handle(&mut self, operation: &str, payload: Value) -> PluginResponse<Continuation> {
        match operation {
            "start_game" => start_game(self, &payload),
            "get_state" => current_state(self),
            "play_move" => play_move(self, &payload),
            "ai_move" => ai_move(self),
            "hint" => hint(self),
            "comment" => comment(self),
            "undo" => {
                let Some(game) = self.game.as_mut() else {
                    return error("尚未开始棋局");
                };
                match game.undo() {
                    Ok(()) => snapshot(game),
                    Err(reason) => error(reason),
                }
            }
            "resign" => {
                let Some(game) = self.game.as_mut() else {
                    return error("尚未开始棋局");
                };
                match game.resign() {
                    Ok(()) => snapshot(game),
                    Err(reason) => error(reason),
                }
            }
            "profile" => request_profile(&payload),
            "context" => complete(
                self.game
                    .as_ref()
                    .map(|game| {
                        Value::String(format!("[正在进行国际象棋对局]\n{}", game.scene_summary()))
                    })
                    .unwrap_or(Value::Null),
            ),
            "reset_game" => {
                self.game = None;
                self.generation = self.generation.wrapping_add(1).max(1);
                complete(Value::Null)
            }
            operation => error(format!("未知的插件操作：{operation}")),
        }
    }

    fn resume(
        &mut self,
        continuation: Continuation,
        result: PluginHostResult,
    ) -> PluginResponse<Continuation> {
        match continuation {
            Continuation::Profile => {
                if result.ok {
                    complete(result.value)
                } else {
                    error(if result.error.is_empty() {
                        "无法读取角色资料".to_string()
                    } else {
                        result.error
                    })
                }
            }
            Continuation::TachieEmotion { generation } => {
                if generation != self.generation {
                    return current_state(self);
                }
                current_state(self)
            }
            Continuation::Hint { generation, ply } => {
                if generation != self.generation {
                    return current_state(self);
                }
                if !result.ok {
                    return error(if result.error.is_empty() {
                        "无法生成走法建议".to_string()
                    } else {
                        result.error
                    });
                }
                let Some(game) = self.game.as_ref() else {
                    return error("尚未开始棋局");
                };
                if game.ply() != ply {
                    return snapshot(game);
                }
                let raw = result.value.as_str().unwrap_or_default();
                match parse_hint(game, raw) {
                    Some((uci, san, why)) => complete(json!({
                        "uci": uci,
                        "san": san,
                        "why": sanitize_line(&why, 80),
                    })),
                    None => error("没能从上一步建议中找到合法走法，请重试"),
                }
            }
            Continuation::AiMove { generation, ply } => {
                if generation != self.generation {
                    return current_state(self);
                }
                if !result.ok {
                    return error(if result.error.is_empty() {
                        "对手没有给出合法走法，请重试".to_string()
                    } else {
                        result.error
                    });
                }
                let Some(game) = self.game.as_mut() else {
                    return error("尚未开始棋局");
                };
                if game.ply() != ply || !game.is_ai_turn() {
                    // The position changed while the model was thinking; the
                    // reply no longer applies to the live board.
                    return snapshot(game);
                }
                let raw = result.value.as_str().unwrap_or_default();
                let (move_uci, reply) = match parse_ai_move(game, raw) {
                    Some(parsed) => parsed,
                    None => {
                        // The board is left untouched and the UI is told to ask
                        // the model again, instead of faking a reply.
                        return error("对手没有给出合法走法，请重试");
                    }
                };
                if let Err(reason) = game.play_ai(&move_uci) {
                    return error(reason);
                }
                let comment = sanitize_line(&reply.comment, 40);
                let emotion = sanitize_line(&reply.emotion, 24);
                let intensity = reply.intensity.trim().to_string();
                game.set_character_reaction(
                    game.ply(),
                    comment,
                    emotion.clone(),
                    if matches!(intensity.as_str(), "subtle" | "medium" | "strong") {
                        intensity
                    } else {
                        "subtle".to_string()
                    },
                );
                if emotion.is_empty() {
                    return snapshot(game);
                }
                PluginResponse::character_emotion(
                    CharacterEmotionRequest { emotion },
                    Continuation::TachieEmotion {
                        generation: self.generation,
                    },
                )
            }
            Continuation::Comment {
                generation,
                ply,
                fallback,
                intensity,
            } => {
                if generation != self.generation {
                    return current_state(self);
                }
                if !result.ok {
                    return error(if result.error.is_empty() {
                        "无法生成角色点评".to_string()
                    } else {
                        result.error
                    });
                }
                let raw = strip_fences(result.value.as_str().unwrap_or_default());
                let parsed = serde_json::from_str::<AiMoveReply>(raw).ok();
                let comment = parsed
                    .as_ref()
                    .map(|reply| sanitize_line(&reply.comment, 40))
                    .filter(|line| !line.is_empty())
                    .unwrap_or_else(|| fallback.clone());
                let emotion = parsed
                    .as_ref()
                    .map(|reply| sanitize_line(&reply.emotion, 24))
                    .filter(|line| !line.is_empty())
                    .unwrap_or_else(|| "正常".to_string());
                let generated_intensity = parsed
                    .as_ref()
                    .map(|reply| reply.intensity.trim().to_string())
                    .filter(|value| matches!(value.as_str(), "subtle" | "medium" | "strong"))
                    .unwrap_or(intensity);
                let Some(game) = self.game.as_mut() else {
                    return error("尚未开始棋局");
                };
                if game.ply() != ply {
                    return snapshot(game);
                }
                game.set_character_reaction(ply, comment, emotion.clone(), generated_intensity);
                PluginResponse::character_emotion(
                    CharacterEmotionRequest { emotion },
                    Continuation::TachieEmotion {
                        generation: self.generation,
                    },
                )
            }
        }
    }
}

export_plugin!(ChessPlugin);

#[cfg(test)]
mod tests {
    use super::*;

    fn start(plugin: &mut ChessPlugin, payload: Value) -> Value {
        match plugin.handle("start_game", payload) {
            PluginResponse::Complete(value) => value,
            _ => panic!("start_game should complete synchronously"),
        }
    }

    #[test]
    fn start_game_returns_a_white_to_move_snapshot() {
        let mut plugin = ChessPlugin::default();
        let snap = start(
            &mut plugin,
            json!({ "userColor": "white", "difficulty": "club", "_host": { "characterName": "测试角色" } }),
        );
        assert_eq!(snap["turn"], "white");
        assert_eq!(snap["user_color"], "white");
        assert_eq!(snap["status"], "playing");
        assert_eq!(snap["legal_moves"].as_array().unwrap().len(), 20);
        assert_eq!(snap["ai_to_move"], false);
    }

    #[test]
    fn user_plays_black_so_ai_moves_first() {
        let mut plugin = ChessPlugin::default();
        let snap = start(&mut plugin, json!({ "userColor": "black" }));
        assert_eq!(snap["user_color"], "black");
        assert_eq!(snap["ai_to_move"], true);
        assert!(matches!(plugin.handle("ai_move", Value::Null), PluginResponse::Effect { .. }));
    }

    #[test]
    fn ai_move_effect_plays_the_named_legal_move() {
        let mut plugin = ChessPlugin::default();
        start(&mut plugin, json!({ "userColor": "white" }));
        let _ = plugin.handle("play_move", json!({ "uci": "e2e4", "expectedPly": 0 }));
        let response = plugin.handle("ai_move", Value::Null);
        let PluginResponse::Effect {
            continuation,
            request,
        } = response
        else {
            panic!("ai_move should request an AI chat");
        };
        assert!(matches!(
            request,
            yrchat_plugin_sdk::HostRequest::AiChat(ref chat) if chat.use_character
        ));
        let resumed = plugin.resume(
            continuation,
            PluginHostResult {
                ok: true,
                value: Value::String(
                    r#"{"move":"e7e5","comment":"来而不往非礼也。","emotion":"自信","intensity":"medium"}"#
                        .to_string(),
                ),
                error: String::new(),
            },
        );
        // After playing, the plugin requests a tachie emotion change.
        let PluginResponse::Effect {
            request: yrchat_plugin_sdk::HostRequest::CharacterEmotion(emotion),
            continuation,
        } = resumed
        else {
            panic!("ai move with an emotion should change the tachie");
        };
        assert_eq!(emotion.emotion, "自信");
        let done = plugin.resume(
            continuation,
            PluginHostResult { ok: true, value: Value::Null, error: String::new() },
        );
        let PluginResponse::Complete(snap) = done else {
            panic!("final resume should complete the snapshot");
        };
        assert_eq!(snap["moves"].as_array().unwrap().len(), 2);
        assert_eq!(snap["moves"][1]["san"], "e5");
        assert_eq!(snap["character_comment"], "来而不往非礼也。");
    }

    #[test]
    fn ai_move_parses_a_fenced_json_reply() {
        let mut plugin = ChessPlugin::default();
        start(&mut plugin, json!({ "userColor": "white" }));
        let _ = plugin.handle("play_move", json!({ "uci": "d2d4", "expectedPly": 0 }));
        let PluginResponse::Effect { continuation, .. } = plugin.handle("ai_move", Value::Null) else {
            panic!("expected effect");
        };
        let resumed = plugin.resume(
            continuation,
            PluginHostResult {
                ok: true,
                value: Value::String("```json\n{\"move\":\"d7d5\",\"comment\":\"稳。\",\"emotion\":\"正常\",\"intensity\":\"subtle\"}\n```".to_string()),
                error: String::new(),
            },
        );
        let _ = resumed;
        let snap = match plugin.resume(
            Continuation::TachieEmotion { generation: plugin.generation },
            PluginHostResult { ok: true, value: Value::Null, error: String::new() },
        ) {
            PluginResponse::Complete(value) => value,
            _ => panic!("expected completed snapshot"),
        };
        assert_eq!(snap["moves"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn ai_move_rejects_a_reply_with_no_legal_move() {
        let mut plugin = ChessPlugin::default();
        start(&mut plugin, json!({ "userColor": "white" }));
        let _ = plugin.handle("play_move", json!({ "uci": "e2e4", "expectedPly": 0 }));
        let PluginResponse::Effect { continuation, .. } = plugin.handle("ai_move", Value::Null) else {
            panic!("expected effect");
        };
        let resumed = plugin.resume(
            continuation,
            PluginHostResult {
                ok: true,
                value: Value::String("{\"comment\":\"我随便说说\"}".to_string()),
                error: String::new(),
            },
        );
        let PluginResponse::Error(message) = resumed else {
            panic!("a reply without a legal move should fail");
        };
        assert_eq!(message, "对手没有给出合法走法，请重试");
    }

    #[test]
    fn stale_ai_move_after_new_game_is_ignored() {
        let mut plugin = ChessPlugin::default();
        start(&mut plugin, json!({ "userColor": "white" }));
        let _ = plugin.handle("play_move", json!({ "uci": "e2e4", "expectedPly": 0 }));
        let PluginResponse::Effect { continuation, .. } = plugin.handle("ai_move", Value::Null) else {
            panic!("expected effect");
        };
        // Start a brand-new game before the first reply lands.
        start(&mut plugin, json!({ "userColor": "white" }));
        let resumed = plugin.resume(
            continuation,
            PluginHostResult {
                ok: true,
                value: Value::String("{\"move\":\"e7e5\",\"comment\":\"x\",\"emotion\":\"正常\"}".to_string()),
                error: String::new(),
            },
        );
        let PluginResponse::Complete(snap) = resumed else {
            panic!("stale reply should just return the current snapshot");
        };
        assert_eq!(snap["moves"].as_array().unwrap().len(), 0);
    }

    #[test]
    fn hint_returns_a_legal_move_with_reason() {
        let mut plugin = ChessPlugin::default();
        start(&mut plugin, json!({ "userColor": "white" }));
        let PluginResponse::Effect { continuation, request } = plugin.handle("hint", Value::Null) else {
            panic!("hint should request a chat effect");
        };
        assert!(matches!(
            request,
            yrchat_plugin_sdk::HostRequest::AiChat(ref chat) if !chat.use_character
        ));
        let suggested = plugin.resume(
            continuation,
            PluginHostResult {
                ok: true,
                value: Value::String("{\"move\":\"g1f3\",\"why\":\"先出马控中心\"}".to_string()),
                error: String::new(),
            },
        );
        let PluginResponse::Complete(value) = suggested else {
            panic!("hint should complete with a suggestion");
        };
        assert_eq!(value["uci"], "g1f3");
        assert_eq!(value["san"], "Nf3");
    }

    #[test]
    fn context_is_null_without_a_game() {
        let mut plugin = ChessPlugin::default();
        assert!(matches!(
            plugin.handle("context", Value::Null),
            PluginResponse::Complete(value) if value.is_null()
        ));
    }

    #[test]
    fn sanitize_line_removes_banned_characters_and_all_caps_words() {
        let cleaned = sanitize_line("这步 AI 走得好（真的）· 很妙", 40);
        assert_eq!(cleaned, "这步 走得好 真的 很妙");
        assert!(!cleaned.contains("AI"));
        // Mixed-case names and single piece letters survive.
        assert_eq!(sanitize_line("YRChat 的 N 走得好", 40), "YRChat 的 N 走得好");
    }

    #[test]
    fn unknown_operation_errors() {
        let mut plugin = ChessPlugin::default();
        assert!(matches!(
            plugin.handle("nope", Value::Null),
            PluginResponse::Error(_)
        ));
    }
}
