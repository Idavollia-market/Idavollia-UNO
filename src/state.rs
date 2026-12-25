//! 对局权威状态：席位手牌、牌库、跟色、方向与待结算窗口。

use alloc::{format, string::String, vec, vec::Vec};
use plugin_sdk::{abi::*, PluginRng};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::cards::{standard_deck, Card, Color, Rank};

/// 开局配置。缺省值与 config_schema.json 一致。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Config {
    pub starter: u32,
    pub force_play: bool,
    pub stacking: bool,
    pub challenge_wd4: bool,
    pub score_to_win: u32,
}

impl Config {
    pub(crate) fn read(value: Value) -> Result<Self, AbiError> {
        let cfg = if value.is_null() || value.as_object().is_some_and(|o| o.is_empty()) {
            json!({
                "starter": 0,
                "force_play": true,
                "stacking": false,
                "challenge_wd4": true,
                "score_to_win": 0
            })
        } else {
            value
        };
        let parsed: Self = serde_json::from_value(cfg)
            .map_err(|_| AbiError::new("invalid_config", "开局配置无法解析。"))?;
        if parsed.score_to_win != 0 && parsed.score_to_win != 500 {
            return Err(AbiError::new("invalid_config", "获胜分数只能是一局定胜负或 500 分。"));
        }
        Ok(parsed)
    }
}

/// 一名参战席位。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Seat {
    pub info: PlayerSeatView,
    pub hand: Vec<Card>,
    pub score: u32,
    pub uno: bool,
}

/// 当前等待行动的窗口。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Stage {
    ChooseColor,
    Play,
    AfterDraw,
    Challenge,
    Over,
}

impl Stage {
    pub(crate) fn key(self) -> &'static str {
        match self {
            Stage::ChooseColor => "choose_color",
            Stage::Play => "play",
            Stage::AfterDraw => "after_draw",
            Stage::Challenge => "challenge",
            Stage::Over => "over",
        }
    }
}

/// 万能 +4 质疑所需的公开前局面。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct WildFour {
    pub actor: usize,
    pub victim: usize,
    pub prev_color: Color,
    pub had_color: bool,
}

/// 一局 UNO 的完整裁判状态。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Board {
    pub room: String,
    pub config: Config,
    pub seats: Vec<Seat>,
    pub deck: Vec<Card>,
    pub discard: Vec<Card>,
    pub color: Option<Color>,
    pub direction: i8,
    pub turn: usize,
    pub turn_no: u32,
    pub stage: Stage,
    pub drawn: Option<String>,
    pub pending_draw: u8,
    pub pending_skip: bool,
    pub wild4: Option<WildFour>,
    pub vulnerable: Option<usize>,
    pub winner: Option<usize>,
    pub last: String,
}

impl Board {
    pub(crate) fn decode(data: Value) -> Result<Self, AbiError> {
        serde_json::from_value(data).map_err(|_| AbiError::new("invalid_state", "无法读取 UNO 对局。"))
    }

    pub(crate) fn encode(&self) -> Result<Value, AbiError> {
        serde_json::to_value(self).map_err(|_| AbiError::new("invalid_state", "无法保存 UNO 对局。"))
    }

    pub(crate) fn id(&self, i: usize) -> &str {
        &self.seats[i].info.actor_id
    }

    pub(crate) fn name(&self, i: usize) -> &str {
        &self.seats[i].info.display_name
    }

    pub(crate) fn index(&self, id: &str) -> Option<usize> {
        self.seats.iter().position(|s| s.info.actor_id == id)
    }

    pub(crate) fn top(&self) -> Option<&Card> {
        self.discard.last()
    }

    pub(crate) fn n(&self) -> usize {
        self.seats.len()
    }

    pub(crate) fn step(&self, from: usize, steps: usize) -> usize {
        let n = self.n();
        if self.direction >= 0 {
            (from + steps) % n
        } else {
            (from + n - (steps % n)) % n
        }
    }

    pub(crate) fn next_seat(&self, from: usize) -> usize {
        self.step(from, 1)
    }

    pub(crate) fn active(&self) -> Option<usize> {
        if self.stage == Stage::Over {
            None
        } else {
            Some(self.turn)
        }
    }

    pub(crate) fn floor_mode(&self) -> FloorMode {
        if self.stage != Stage::Over && self.vulnerable.is_some() {
            FloorMode::OpenFloor
        } else {
            FloorMode::Sequential
        }
    }

    pub(crate) fn phase(&self) -> Phase {
        Phase {
            name: self.stage.key().into(),
            round_num: self.turn_no,
            floor_mode: self.floor_mode(),
            active_speaker_id: self.active().map(|i| self.id(i).into()),
        }
    }

    /// 玩家在出牌前（手牌恰为 2 张且有合法牌）是否可提前手动喊 UNO。
    pub(crate) fn can_precall_uno(&self, who: usize) -> bool {
        self.active() == Some(who)
            && matches!(self.stage, Stage::Play | Stage::AfterDraw | Stage::Challenge)
            && self.seats[who].hand.len() == 2
            && !self.seats[who].uno
            && !self.playable_ids(who).is_empty()
    }

    /// 玩家是否可以手动喊 UNO（出牌前提前声明，或忘喊剩 1 张后抢先补喊自救）。
    pub(crate) fn can_call_uno(&self, who: usize) -> bool {
        self.stage != Stage::Over
            && (self.can_precall_uno(who) || self.vulnerable == Some(who))
    }

    /// 玩家是否可以举报某位未喊 UNO 且仅剩 1 张牌的对手。
    pub(crate) fn can_catch_uno(&self, who: usize) -> bool {
        self.stage != Stage::Over
            && self.vulnerable.is_some_and(|v| v != who)
    }

    pub(crate) fn public_event(&self, kind: &str, by: usize, mut payload: Value, summary: String) -> NewEvent {
        payload["summary"] = json!(summary);
        NewEvent {
            event_type: kind.into(),
            actor_id: Some(self.id(by).into()),
            payload,
            visibility: VisibilityScope::Public,
        }
    }

    pub(crate) fn personal(&self, kind: &str, by: usize, payload: Value) -> NewEvent {
        NewEvent {
            event_type: kind.into(),
            actor_id: Some(self.id(by).into()),
            payload,
            visibility: VisibilityScope::Players {
                targets: vec![self.id(by).into()],
            },
        }
    }

    pub(crate) fn recycle(&mut self, rng: &mut impl PluginRng, events: &mut Vec<NewEvent>) {
        if self.deck.is_empty() && self.discard.len() > 1 {
            let top = self.discard.pop().expect("弃牌顶存在");
            let mut rest = core::mem::take(&mut self.discard);
            rng.shuffle(&mut rest);
            self.deck = rest;
            self.discard.push(top);
            events.push(NewEvent {
                event_type: "deck_recycled".into(),
                actor_id: None,
                payload: json!({"summary": "弃牌堆已洗回牌库。", "deck_count": self.deck.len()}),
                visibility: VisibilityScope::Public,
            });
        }
    }

    pub(crate) fn draw_one(&mut self, who: usize, rng: &mut impl PluginRng, events: &mut Vec<NewEvent>) -> Option<Card> {
        self.recycle(rng, events);
        let card = self.deck.pop()?;
        events.push(self.personal(
            "card_drawn",
            who,
            json!({"card_id": card.id, "c": card.color.map(Color::code), "r": card.rank.code()}),
        ));
        self.seats[who].hand.push(card.clone());
        self.seats[who].uno = false;
        Some(card)
    }

    pub(crate) fn draw_many(&mut self, who: usize, count: u8, rng: &mut impl PluginRng, events: &mut Vec<NewEvent>) {
        let mut got = 0u8;
        for _ in 0..count {
            if self.draw_one(who, rng, events).is_some() {
                got += 1;
            } else {
                break;
            }
        }
        events.push(self.public_event(
            "cards_drawn",
            who,
            json!({"count": got, "hand": self.seats[who].hand.len()}),
            format!("{} 摸了 {} 张牌。", self.name(who), got),
        ));
    }

    pub(crate) fn matches_top(&self, card: &Card) -> bool {
        if self.pending_draw > 0 {
            if !self.config.stacking {
                return false;
            }
            return match (self.top().map(|c| c.rank), card.rank) {
                (Some(Rank::Draw2), Rank::Draw2) => true,
                (Some(Rank::Wild4), Rank::Wild4) => {
                    self.color.is_none_or(|c| !self.has_color_in_hand_except(card, c))
                }
                _ => false,
            };
        }
        match card.rank {
            Rank::Wild => true,
            Rank::Wild4 => self.color.is_none_or(|c| !self.has_color_in_hand_except(card, c)),
            _ => {
                let color_ok = self.color.is_some_and(|c| card.color == Some(c));
                let rank_ok = self.top().is_some_and(|t| t.rank == card.rank && !t.rank.is_wild());
                color_ok || rank_ok
            }
        }
    }

    fn has_color_in_hand_except(&self, card: &Card, color: Color) -> bool {
        // 合法性在出牌者自己的手牌上判断，调用方保证 card 属于当前行动者。
        self.seats[self.turn]
            .hand
            .iter()
            .any(|c| c.id != card.id && c.color == Some(color))
    }

    pub(crate) fn playable_ids(&self, who: usize) -> Vec<String> {
        if who != self.turn {
            return vec![];
        }
        let hand = &self.seats[who].hand;
        match self.stage {
            Stage::AfterDraw => self
                .drawn
                .as_ref()
                .and_then(|id| hand.iter().find(|c| c.id == *id))
                .filter(|c| self.matches_top(c))
                .map(|c| vec![c.id.clone()])
                .unwrap_or_default(),
            Stage::Challenge if !self.config.stacking || self.pending_draw == 0 => vec![],
            Stage::Play | Stage::Challenge => hand
                .iter()
                .filter(|c| self.matches_top(c))
                .map(|c| c.id.clone())
                .collect(),
            _ => vec![],
        }
    }

    pub(crate) fn find_card(&self, who: usize, id: &str) -> Option<&Card> {
        self.seats[who].hand.iter().find(|c| c.id == id)
    }

    pub(crate) fn take_card(&mut self, who: usize, id: &str) -> Option<Card> {
        let pos = self.seats[who].hand.iter().position(|c| c.id == id)?;
        Some(self.seats[who].hand.remove(pos))
    }

    pub(crate) fn hand_score(&self, who: usize) -> u32 {
        self.seats[who].hand.iter().map(|c| c.rank.score()).sum()
    }

    pub(crate) fn open(
        &mut self,
        players: Vec<RoomPlayer>,
        config: Config,
        rng: &mut impl PluginRng,
        events: &mut Vec<NewEvent>,
    ) -> Result<(), AbiError> {
        self.config = config;
        self.seats = players
            .into_iter()
            .map(|p| Seat {
                info: PlayerSeatView {
                    actor_id: p.id,
                    seat_no: p.seat_no,
                    display_name: p.display_name,
                },
                hand: vec![],
                score: 0,
                uno: false,
            })
            .collect();
        let start = if self.config.starter == 0 {
            rng.gen_range_usize(0..self.n())
        } else {
            self.seats
                .iter()
                .position(|s| s.info.seat_no == self.config.starter)
                .unwrap_or_else(|| rng.gen_range_usize(0..self.n()))
        };
        self.turn = start;
        self.deal_round(rng, events);
        Ok(())
    }

    pub(crate) fn deal_round(&mut self, rng: &mut impl PluginRng, events: &mut Vec<NewEvent>) {
        self.deck = standard_deck();
        rng.shuffle(&mut self.deck);
        self.discard.clear();
        self.color = None;
        self.direction = 1;
        self.drawn = None;
        self.pending_draw = 0;
        self.pending_skip = false;
        self.wild4 = None;
        self.vulnerable = None;
        self.winner = None;
        self.stage = Stage::Play;
        for seat in &mut self.seats {
            seat.hand.clear();
            seat.uno = false;
        }
        for _ in 0..7 {
            for i in 0..self.n() {
                let _ = self.draw_one(i, rng, events);
            }
        }
        events.push(NewEvent {
            event_type: "hands_dealt".into(),
            actor_id: None,
            payload: json!({"summary": "每位玩家获得 7 张手牌。", "count": 7}),
            visibility: VisibilityScope::Public,
        });
        self.flip_starter(rng, events);
    }

    fn flip_starter(&mut self, rng: &mut impl PluginRng, events: &mut Vec<NewEvent>) {
        for _ in 0..16 {
            self.recycle(rng, events);
            let Some(card) = self.deck.pop() else { break };
            if card.rank == Rank::Wild4 {
                self.deck.insert(0, card);
                rng.shuffle(&mut self.deck);
                continue;
            }
            self.discard.push(card.clone());
            events.push(NewEvent {
                event_type: "starter_flipped".into(),
                actor_id: None,
                payload: json!({
                    "summary": format!("开局翻开{}。", card.title()),
                    "asset_id": card.asset(),
                    "color": card.color.map(Color::key),
                    "rank": card.rank.code()
                }),
                visibility: VisibilityScope::Public,
            });
            match card.rank {
                Rank::Wild => {
                    self.color = None;
                    self.stage = Stage::ChooseColor;
                    self.last = format!("{} 指定开局颜色。", self.name(self.turn));
                }
                Rank::Skip => {
                    self.color = card.color;
                    let skipped = self.turn;
                    self.turn = self.next_seat(skipped);
                    self.stage = Stage::Play;
                    self.last = format!("开局翻到停牌，{} 被跳过。", self.name(skipped));
                }
                Rank::Reverse => {
                    self.color = card.color;
                    self.direction = -1;
                    if self.n() == 2 {
                        let skipped = self.turn;
                        self.turn = self.next_seat(skipped);
                        self.last = format!("开局翻到反转，两人局中 {} 先手。", self.name(self.turn));
                    } else {
                        self.turn = self.step(self.turn, self.n() - 1);
                        self.last = "开局翻到反转，改为逆时针。".into();
                    }
                    self.stage = Stage::Play;
                }
                Rank::Draw2 => {
                    self.color = card.color;
                    let victim = self.turn;
                    self.draw_many(victim, 2, rng, events);
                    self.turn = self.next_seat(victim);
                    self.stage = Stage::Play;
                    self.last = format!("开局翻到 +2，{} 摸两张并被跳过。", self.name(victim));
                }
                Rank::Num(_) => {
                    self.color = card.color;
                    self.stage = Stage::Play;
                    self.last = format!("开局翻开{}，轮到 {}。", card.title(), self.name(self.turn));
                }
                Rank::Wild4 => unreachable!(),
            }
            return;
        }
        // 极端情况下连续翻到 +4，按万能变色处理，避免开局停滞。
        if let Some(card) = self.deck.pop() {
            self.discard.push(card);
        }
        self.stage = Stage::ChooseColor;
        self.last = format!("{} 指定开局颜色。", self.name(self.turn));
    }

    pub(crate) fn finish_round(&mut self, winner: usize, rng: &mut impl PluginRng, events: &mut Vec<NewEvent>) {
        let gained: u32 = (0..self.n()).filter(|&i| i != winner).map(|i| self.hand_score(i)).sum();
        self.seats[winner].score = self.seats[winner].score.saturating_add(gained);
        events.push(self.public_event(
            "round_won",
            winner,
            json!({"gained": gained, "score": self.seats[winner].score}),
            format!("{} 出完手牌，本轮获得 {} 分。", self.name(winner), gained),
        ));
        let match_over = self.config.score_to_win == 0 || self.seats[winner].score >= self.config.score_to_win;
        if match_over {
            self.winner = Some(winner);
            self.stage = Stage::Over;
            self.last = format!("{} 获胜，本轮 +{gained} 分，累计 {} 分。", self.name(winner), self.seats[winner].score);
        } else {
            self.turn = winner;
            self.turn_no = self.turn_no.saturating_add(1);
            self.deal_round(rng, events);
            self.last = format!("{} 上轮 +{gained} 分，累计 {} 分。开始下一轮。", self.name(winner), self.seats[winner].score);
        }
    }

    pub(crate) fn advance_after_play(&mut self, skip_next: bool) {
        self.drawn = None;
        self.pending_draw = 0;
        self.pending_skip = false;
        self.wild4 = None;
        if skip_next {
            self.turn = self.step(self.turn, 2);
        } else {
            self.turn = self.next_seat(self.turn);
        }
        self.turn_no = self.turn_no.saturating_add(1);
        self.stage = Stage::Play;
        self.maybe_offer_catch();
    }

    pub(crate) fn maybe_offer_catch(&mut self) {
        if let Some(who) = self.vulnerable {
            if self.seats[who].hand.len() != 1 || self.seats[who].uno {
                self.vulnerable = None;
            }
        }
    }

    pub(crate) fn victory(&self) -> Option<VictoryResult> {
        let winner = self.winner?;
        if self.stage != Stage::Over {
            return None;
        }
        let summary = if self.config.score_to_win == 0 {
            format!("{} 率先出完手牌，赢得本局。", self.name(winner))
        } else {
            format!(
                "{} 以 {} 分达到 {} 分，赢得本场。",
                self.name(winner),
                self.seats[winner].score,
                self.config.score_to_win
            )
        };
        Some(VictoryResult {
            winning_teams: vec![],
            winner_ids: vec![self.id(winner).into()],
            reason: "empty_hand".into(),
            summary,
        })
    }
}
