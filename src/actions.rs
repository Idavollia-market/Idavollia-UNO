//! 合法动作、中文校验、手动喊 UNO / 举报抓包结算与确定性兜底。

use alloc::{
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};
use plugin_sdk::{abi::*, PluginRng};
use serde_json::{json, Value};

use crate::cards::{Color, Rank};
use crate::state::{Board, Stage, WildFour};

impl Board {
    pub(crate) fn validate(&self, actor_id: &str, action: &GameAction) -> Result<(), String> {
        let Some(who) = self.index(actor_id) else {
            return Err("你不是本局参战玩家。".into());
        };
        if self.stage == Stage::Over {
            return Err("本局已经结束。".into());
        }
        match action.action_type.as_str() {
            "call_uno" => return self.validate_call_uno(who, &action.payload),
            "catch_uno" => return self.validate_catch_uno(who, &action.payload),
            _ => {}
        }
        if self.active() != Some(who) {
            return Err("还没有轮到你行动。".into());
        }
        match action.action_type.as_str() {
            "play" => self.validate_play(who, &action.payload, false),
            "draw" => self.validate_draw(who, &action.payload),
            "keep" => self.validate_keep(who, &action.payload),
            "choose_color" => self.validate_color(who, &action.payload),
            "challenge" => {
                self.validate_empty(who, &action.payload, Stage::Challenge, "现在不能质疑万能 +4。")
            }
            "accept" => {
                self.validate_empty(who, &action.payload, Stage::Challenge, "现在不能接受罚牌。")
            }
            _ => Err("未知动作。".into()),
        }
    }

    fn empty_payload(payload: &Value) -> bool {
        payload.is_null() || payload.as_object().is_some_and(|o| o.is_empty())
    }

    fn validate_empty(
        &self,
        _who: usize,
        payload: &Value,
        stage: Stage,
        msg: &str,
    ) -> Result<(), String> {
        if self.stage != stage {
            return Err(msg.into());
        }
        if !Self::empty_payload(payload) {
            return Err("该动作不接受额外参数。".into());
        }
        Ok(())
    }

    fn validate_call_uno(&self, who: usize, payload: &Value) -> Result<(), String> {
        if !Self::empty_payload(payload) {
            return Err("喊 UNO 不接受额外参数。".into());
        }
        if !self.can_call_uno(who) {
            return Err("只有在出倒数第二张牌前，或刚剩 1 张尚未喊 UNO 时才能喊 UNO。".into());
        }
        Ok(())
    }

    fn validate_catch_uno(&self, who: usize, payload: &Value) -> Result<(), String> {
        if !Self::empty_payload(payload) {
            return Err("举报未喊 UNO 不接受额外参数。".into());
        }
        if !self.can_catch_uno(who) {
            return Err("当前没有可举报的未喊 UNO 玩家。".into());
        }
        Ok(())
    }

    fn validate_play(&self, who: usize, payload: &Value, _after_draw: bool) -> Result<(), String> {
        if !matches!(self.stage, Stage::Play | Stage::AfterDraw | Stage::Challenge) {
            return Err("现在不能出牌。".into());
        }
        let Some(card_id) = payload.get("card_id").and_then(Value::as_str) else {
            return Err("请选择要打出的手牌。".into());
        };
        let Some(card) = self.find_card(who, card_id) else {
            return Err("只能打出自己的手牌。".into());
        };
        if !self.playable_ids(who).iter().any(|id| id == card_id) {
            return Err("这张牌现在不能打出。".into());
        }
        if card.rank.is_wild() {
            let Some(color) = payload
                .get("color")
                .and_then(Value::as_str)
                .and_then(Color::from_key)
            else {
                return Err("打出万能牌时必须指定颜色。".into());
            };
            let _ = color;
            if payload
                .as_object()
                .is_some_and(|o| o.keys().any(|k| k != "card_id" && k != "color"))
            {
                return Err("出牌参数不正确。".into());
            }
        } else if payload.get("color").is_some() {
            return Err("只有万能牌需要指定颜色。".into());
        }
        Ok(())
    }

    fn validate_draw(&self, who: usize, payload: &Value) -> Result<(), String> {
        if self.stage != Stage::Play {
            return Err("现在不能摸牌。".into());
        }
        if !Self::empty_payload(payload) {
            return Err("摸牌不接受额外参数。".into());
        }
        if self.pending_draw == 0 && self.config.force_play && !self.playable_ids(who).is_empty() {
            return Err("你有可以打出的牌，必须出牌。".into());
        }
        Ok(())
    }

    fn validate_keep(&self, _who: usize, payload: &Value) -> Result<(), String> {
        if self.stage != Stage::AfterDraw {
            return Err("现在不能结束摸牌。".into());
        }
        if !Self::empty_payload(payload) {
            return Err("该动作不接受额外参数。".into());
        }
        Ok(())
    }

    fn validate_color(&self, _who: usize, payload: &Value) -> Result<(), String> {
        if self.stage != Stage::ChooseColor {
            return Err("现在不能指定开局颜色。".into());
        }
        if payload
            .get("color")
            .and_then(Value::as_str)
            .and_then(Color::from_key)
            .is_none()
        {
            return Err("请选择红、黄、绿或蓝。".into());
        }
        Ok(())
    }

    pub(crate) fn apply(
        &mut self,
        actor_id: &str,
        action: &GameAction,
        rng: &mut impl PluginRng,
        events: &mut Vec<NewEvent>,
    ) {
        let who = self.index(actor_id).expect("已验证行动者");
        let prev_turn = self.turn;
        match action.action_type.as_str() {
            "call_uno" => {
                self.apply_call_uno(who, events);
                return;
            }
            "catch_uno" => {
                self.apply_catch_uno(who, rng, events);
                return;
            }
            "play" => self.apply_play(who, &action.payload, rng, events),
            "draw" => self.apply_draw(who, rng, events),
            "keep" => self.apply_keep(who, events),
            "choose_color" => self.apply_choose_color(who, &action.payload, events),
            "challenge" => self.apply_challenge(who, true, rng, events),
            "accept" => self.apply_challenge(who, false, rng, events),
            _ => return,
        }
        if self.stage != Stage::Over && self.turn != prev_turn {
            events.push(NewEvent {
                event_type: "turn_changed".into(),
                actor_id: Some(self.id(self.turn).into()),
                payload: json!({
                    "prev_id": self.id(prev_turn),
                    "next_id": self.id(self.turn),
                    "summary": format!("轮到 {} 行动。", self.name(self.turn))
                }),
                visibility: VisibilityScope::Public,
            });
        }
    }

    fn apply_call_uno(&mut self, who: usize, events: &mut Vec<NewEvent>) {
        let late = self.vulnerable == Some(who);
        self.seats[who].uno = true;
        if late {
            self.vulnerable = None;
        }
        let msg = if late {
            format!("{} 抢先补喊 UNO！化险为夷。", self.name(who))
        } else {
            format!("{} 宣告 UNO！", self.name(who))
        };
        events.push(self.public_event("uno_called", who, json!({"late": late}), msg.clone()));
        self.last = msg;
    }

    fn apply_catch_uno(&mut self, who: usize, rng: &mut impl PluginRng, events: &mut Vec<NewEvent>) {
        let Some(victim) = self.vulnerable.take() else {
            return;
        };
        self.seats[victim].uno = false;
        let msg = format!(
            "{} 举报 {} 没喊 UNO！{} 罚摸 2 张牌。",
            self.name(who),
            self.name(victim),
            self.name(victim)
        );
        events.push(self.public_event(
            "uno_caught",
            who,
            json!({
                "accuser_id": self.id(who),
                "target_id": self.id(victim),
                "count": 2
            }),
            msg.clone(),
        ));
        self.draw_many(victim, 2, rng, events);
        self.last = msg;
    }

    fn apply_play(
        &mut self,
        who: usize,
        payload: &Value,
        rng: &mut impl PluginRng,
        events: &mut Vec<NewEvent>,
    ) {
        let card_id = payload["card_id"].as_str().expect("已验证牌号").to_string();
        let chosen = payload
            .get("color")
            .and_then(Value::as_str)
            .and_then(Color::from_key);
        let prev_color = self.color;
        let had_color = prev_color.is_some_and(|c| {
            self.seats[who]
                .hand
                .iter()
                .any(|card| card.id != card_id && card.color == Some(c))
        });
        // 新玩家出牌意味着错过了举报上一家忘喊 UNO 的窗口。
        self.vulnerable = None;
        let card = self.take_card(who, &card_id).expect("已验证手牌");
        events.push(self.personal("play_origin", who, json!({"card_id": card.id})));
        self.discard.push(card.clone());
        if card.rank.is_wild() {
            self.color = chosen;
        } else {
            self.color = card.color;
        }
        events.push(self.public_event(
            "card_played",
            who,
            json!({
                "asset_id": card.asset(),
                "color": self.color.map(Color::key),
                "rank": card.rank.code(),
                "title": card.title()
            }),
            format!("{} 打出{}。", self.name(who), card.title()),
        ));
        if self.seats[who].hand.is_empty() {
            if matches!(card.rank, Rank::Draw2 | Rank::Wild4) {
                let victim = self.next_seat(who);
                let n = if card.rank == Rank::Draw2 { 2 } else { 4 };
                // 最后一张罚牌仍需合并前序罚牌，摸完后再按剩余手牌积分。
                let total = self.pending_draw.saturating_add(n);
                self.pending_draw = 0;
                self.pending_skip = false;
                self.wild4 = None;
                self.draw_many(victim, total, rng, events);
            }
            self.finish_round(who, rng, events);
            return;
        }
        match card.rank {
            Rank::Skip => {
                let victim = self.next_seat(who);
                events.push(self.public_event(
                    "player_skipped",
                    who,
                    json!({"target_id": self.id(victim)}),
                    format!("{} 被停牌跳过。", self.name(victim)),
                ));
                self.last = format!("{} 打出停牌，{} 跳过。", self.name(who), self.name(victim));
                self.after_hand_change(who, true, events);
            }
            Rank::Reverse => {
                self.direction = -self.direction;
                let skip = self.n() == 2;
                let dir_name = if self.direction >= 0 { "顺时针" } else { "逆时针" };
                events.push(self.public_event(
                    "direction_reversed",
                    who,
                    json!({
                        "direction": if self.direction >= 0 { "clockwise" } else { "counterclockwise" },
                        "acted_as_skip": skip
                    }),
                    format!("出牌方向切换为{dir_name}。"),
                ));
                self.last = if skip {
                    format!("{} 打出反转，两人局视为停牌。", self.name(who))
                } else {
                    format!("{} 打出反转，方向转为{dir_name}。", self.name(who))
                };
                self.after_hand_change(who, skip, events);
            }
            Rank::Draw2 => {
                if self.config.stacking {
                    self.pending_draw = self.pending_draw.saturating_add(2);
                    self.pending_skip = true;
                    events.push(self.public_event(
                        "penalty_stacked",
                        who,
                        json!({"pending_draw": self.pending_draw}),
                        format!("累计罚牌升至 +{}。", self.pending_draw),
                    ));
                    self.last = format!(
                        "{} 打出 +2，当前累计罚 {} 张。",
                        self.name(who),
                        self.pending_draw
                    );
                    self.after_hand_change_stack(who, events);
                } else {
                    let victim = self.next_seat(who);
                    self.draw_many(victim, 2, rng, events);
                    self.last = format!(
                        "{} 打出 +2，{} 摸两张并停牌。",
                        self.name(who),
                        self.name(victim)
                    );
                    self.after_hand_change(who, true, events);
                }
            }
            Rank::Wild => {
                let cname = self.color.map(Color::name).unwrap_or("未知");
                if let Some(c) = self.color {
                    events.push(self.public_event(
                        "color_chosen",
                        who,
                        json!({"color": c.key(), "color_name": cname}),
                        format!("{} 指定跟色为{}色。", self.name(who), cname),
                    ));
                }
                self.last = format!("{} 打出万能变色，指定{}色。", self.name(who), cname);
                self.after_hand_change(who, false, events);
            }
            Rank::Wild4 => {
                let cname = self.color.map(Color::name).unwrap_or("未知");
                if let Some(c) = self.color {
                    events.push(self.public_event(
                        "color_chosen",
                        who,
                        json!({"color": c.key(), "color_name": cname}),
                        format!("{} 指定跟色为{}色。", self.name(who), cname),
                    ));
                }
                if self.config.stacking {
                    self.pending_draw = self.pending_draw.saturating_add(4);
                    self.pending_skip = true;
                    events.push(self.public_event(
                        "penalty_stacked",
                        who,
                        json!({"pending_draw": self.pending_draw}),
                        format!("累计罚牌升至 +{}。", self.pending_draw),
                    ));
                    self.last = format!(
                        "{} 叠出 +4，指定{}色，累计罚 {} 张。",
                        self.name(who),
                        cname,
                        self.pending_draw
                    );
                    if !self.config.challenge_wd4 {
                        self.after_hand_change_stack(who, events);
                    }
                }
                if self.config.challenge_wd4 {
                    let victim = self.next_seat(who);
                    self.wild4 = Some(WildFour {
                        actor: who,
                        victim,
                        prev_color: prev_color.unwrap_or(Color::Red),
                        had_color,
                    });
                    self.last = format!(
                        "{} 打出万能 +4（{}色），等待 {} 决定是否质疑。",
                        self.name(who),
                        cname,
                        self.name(victim)
                    );
                    self.check_uno_after_play(who, events);
                    self.turn = victim;
                    self.stage = Stage::Challenge;
                    self.turn_no = self.turn_no.saturating_add(1);
                } else if !self.config.stacking {
                    let victim = self.next_seat(who);
                    self.draw_many(victim, 4, rng, events);
                    self.last = format!(
                        "{} 打出万能 +4（{}色），{} 摸四张并停牌。",
                        self.name(who),
                        cname,
                        self.name(victim)
                    );
                    self.after_hand_change(who, true, events);
                }
            }
            Rank::Num(_) => {
                self.last = format!("{} 打出{}。", self.name(who), card.title());
                self.after_hand_change(who, false, events);
            }
        }
    }

    /// 检查出牌后是否仅剩 1 张：若未手动喊 UNO，则开放全桌举报窗口。
    fn check_uno_after_play(&mut self, who: usize, events: &mut Vec<NewEvent>) {
        if self.seats[who].hand.len() == 1 {
            if !self.seats[who].uno {
                self.vulnerable = Some(who);
                let msg = format!("{} 仅剩 1 张却忘了喊 UNO！全桌可举报！", self.name(who));
                events.push(self.public_event(
                    "uno_missed",
                    who,
                    json!({"target_id": self.id(who)}),
                    msg,
                ));
                self.last.push_str(&format!("（{} 未喊 UNO，可举报！）", self.name(who)));
            }
        } else {
            self.seats[who].uno = false;
        }
    }

    fn after_hand_change(&mut self, who: usize, skip_next: bool, events: &mut Vec<NewEvent>) {
        self.check_uno_after_play(who, events);
        self.advance_after_play(skip_next);
    }

    fn after_hand_change_stack(&mut self, who: usize, events: &mut Vec<NewEvent>) {
        self.check_uno_after_play(who, events);
        self.turn = self.next_seat(who);
        self.turn_no = self.turn_no.saturating_add(1);
        self.stage = Stage::Play;
        self.maybe_offer_catch();
    }

    fn apply_draw(&mut self, who: usize, rng: &mut impl PluginRng, events: &mut Vec<NewEvent>) {
        self.vulnerable = None;
        if self.pending_draw > 0 {
            let n = self.pending_draw;
            self.draw_many(who, n, rng, events);
            self.last = format!("{} 摸了 {} 张罚牌。", self.name(who), n);
            self.advance_after_play(false);
            return;
        }
        if let Some(card) = self.draw_one(who, rng, events) {
            events.push(self.public_event(
                "cards_drawn",
                who,
                json!({"count": 1, "hand": self.seats[who].hand.len()}),
                format!("{} 摸了 1 张牌。", self.name(who)),
            ));
            if self.matches_top(&card) {
                self.drawn = Some(card.id);
                self.stage = Stage::AfterDraw;
                self.last = format!("{} 摸到可打出的牌，可以选择打出或留下。", self.name(who));
            } else {
                self.last = format!("{} 摸牌后没有可出的牌。", self.name(who));
                self.advance_after_play(false);
            }
        } else {
            self.last = format!("{} 无牌可摸，跳过。", self.name(who));
            self.advance_after_play(false);
        }
    }

    fn apply_keep(&mut self, who: usize, events: &mut Vec<NewEvent>) {
        let _ = events;
        self.vulnerable = None;
        self.last = format!("{} 留下摸到的牌。", self.name(who));
        self.advance_after_play(false);
    }

    fn apply_choose_color(&mut self, who: usize, payload: &Value, events: &mut Vec<NewEvent>) {
        self.vulnerable = None;
        let color = Color::from_key(payload["color"].as_str().unwrap_or("red")).unwrap_or(Color::Red);
        self.color = Some(color);
        self.stage = Stage::Play;
        events.push(self.public_event(
            "color_chosen",
            who,
            json!({"color": color.key(), "color_name": color.name()}),
            format!("{} 指定开局颜色为{}色。", self.name(who), color.name()),
        ));
        self.last = format!("开局颜色为{}色，轮到 {}。", color.name(), self.name(who));
    }

    fn apply_challenge(
        &mut self,
        who: usize,
        challenge: bool,
        rng: &mut impl PluginRng,
        events: &mut Vec<NewEvent>,
    ) {
        self.vulnerable = None;
        let Some(info) = self.wild4.clone() else {
            return;
        };
        let penalty = self.pending_draw.max(4);
        if challenge {
            if info.had_color {
                self.draw_many(info.actor, 4, rng, events);
                self.pending_draw = self.pending_draw.saturating_sub(4);
                self.pending_skip = self.pending_draw > 0;
                events.push(self.public_event(
                    "challenge_won",
                    who,
                    json!({"target_id": self.id(info.actor)}),
                    format!("{} 质疑成功，{} 摸四张。", self.name(who), self.name(info.actor)),
                ));
                self.last = format!("{} 质疑成功，轮到 {} 出牌。", self.name(who), self.name(who));
                self.wild4 = None;
                self.turn = who;
                self.stage = Stage::Play;
            } else {
                let total = penalty.saturating_add(2);
                self.draw_many(who, total, rng, events);
                events.push(self.public_event(
                    "challenge_lost",
                    who,
                    json!({}),
                    format!("{} 质疑失败，摸 {total} 张并停牌。", self.name(who)),
                ));
                self.last = format!("{} 质疑失败，摸 {total} 张并停牌。", self.name(who));
                self.wild4 = None;
                self.advance_after_play(false);
            }
        } else {
            self.draw_many(who, penalty, rng, events);
            self.last = format!("{} 接受罚牌，摸 {penalty} 张并停牌。", self.name(who));
            self.wild4 = None;
            self.advance_after_play(false);
        }
    }

    pub(crate) fn fallback(&self, actor_id: &str) -> Option<GameAction> {
        let who = self.index(actor_id)?;
        if self.stage == Stage::Over {
            return None;
        }
        let action = |kind: &str, payload: Value| GameAction {
            action_type: kind.into(),
            payload,
            client_req_id: None,
            expected_phase_seq: None,
        };
        // 开放举报窗口期：未喊者补喊自救，其他玩家举报抓包。
        if self.vulnerable == Some(who) {
            return Some(action("call_uno", json!({})));
        }
        if self.can_catch_uno(who) {
            return Some(action("catch_uno", json!({})));
        }
        if self.active() != Some(who) {
            return None;
        }
        // 奇数轮提前手动喊 UNO，偶数轮直接出牌（让模拟同时覆盖提前喊 UNO 与忘喊被抓包两条路径）。
        if self.can_precall_uno(who) && self.turn_no % 2 == 1 {
            return Some(action("call_uno", json!({})));
        }
        Some(match self.stage {
            Stage::ChooseColor => action("choose_color", json!({"color": "red"})),
            Stage::Challenge => action("accept", json!({})),
            Stage::AfterDraw => {
                if let Some(id) = self.playable_ids(who).into_iter().next() {
                    action("play", self.play_payload(who, &id))
                } else {
                    action("keep", json!({}))
                }
            }
            Stage::Play => {
                if let Some(id) = self.best_play(who) {
                    action("play", self.play_payload(who, &id))
                } else {
                    action("draw", json!({}))
                }
            }
            Stage::Over => return None,
        })
    }

    fn best_play(&self, who: usize) -> Option<String> {
        let ids = self.playable_ids(who);
        ids.iter()
            .find(|id| self.find_card(who, id).is_some_and(|c| !c.rank.is_wild()))
            .cloned()
            .or_else(|| ids.into_iter().next())
    }

    fn play_payload(&self, who: usize, id: &str) -> Value {
        let card = self.find_card(who, id).expect("兜底牌存在");
        if card.rank.is_wild() {
            json!({"card_id": id, "color": self.color.map(Color::key).unwrap_or("red")})
        } else {
            json!({"card_id": id})
        }
    }

    pub(crate) fn allowed(&self, who: usize) -> Vec<AllowedAction> {
        if self.stage == Stage::Over {
            return vec![];
        }
        let empty = json!({"type":"object","properties":{},"additionalProperties":false});
        let mut out = vec![];

        // 1. 若有人忘喊 UNO，其余所有席位均可抢按举报；漏喊本人可抢先补喊自救。
        if let Some(v) = self.vulnerable {
            if v == who {
                out.push(AllowedAction {
                    action_type: "call_uno".into(),
                    label: "补喊 UNO！".into(),
                    payload_schema: empty.clone(),
                });
            } else {
                out.push(AllowedAction {
                    action_type: "catch_uno".into(),
                    label: format!("举报 {} 没喊 UNO", self.name(v)),
                    payload_schema: empty.clone(),
                });
            }
        }

        if self.active() != Some(who) {
            return out;
        }

        // 2. 轮到自己且手牌恰为 2 张有牌可出时，可提前手动喊 UNO。
        if self.can_precall_uno(who) {
            out.push(AllowedAction {
                action_type: "call_uno".into(),
                label: "喊 UNO！".into(),
                payload_schema: empty.clone(),
            });
        }

        match self.stage {
            Stage::ChooseColor => out.push(AllowedAction {
                action_type: "choose_color".into(),
                label: "指定开局颜色".into(),
                payload_schema: json!({
                    "type":"object",
                    "additionalProperties":false,
                    "required":["color"],
                    "properties":{"color":{"title":"颜色","type":"string","enum":["red","yellow","green","blue"]}}
                }),
            }),
            Stage::Challenge => {
                if let Some(schema) = self.play_schema(who) {
                    out.push(AllowedAction {
                        action_type: "play".into(),
                        label: "叠加万能 +4".into(),
                        payload_schema: schema,
                    });
                }
                out.push(AllowedAction {
                    action_type: "accept".into(),
                    label: format!("接受罚 {} 张", self.pending_draw.max(4)),
                    payload_schema: empty.clone(),
                });
                out.push(AllowedAction {
                    action_type: "challenge".into(),
                    label: "质疑万能 +4".into(),
                    payload_schema: empty,
                });
            }
            Stage::AfterDraw => {
                if let Some(schema) = self.play_schema(who) {
                    out.push(AllowedAction {
                        action_type: "play".into(),
                        label: "打出摸到的牌".into(),
                        payload_schema: schema,
                    });
                }
                out.push(AllowedAction {
                    action_type: "keep".into(),
                    label: "留下这张牌".into(),
                    payload_schema: empty,
                });
            }
            Stage::Play => {
                if let Some(schema) = self.play_schema(who) {
                    out.push(AllowedAction {
                        action_type: "play".into(),
                        label: "出牌".into(),
                        payload_schema: schema,
                    });
                }
                let can_draw = self.pending_draw > 0
                    || !self.config.force_play
                    || self.playable_ids(who).is_empty();
                if can_draw {
                    let label = if self.pending_draw > 0 {
                        format!("摸 {} 张罚牌", self.pending_draw)
                    } else {
                        "摸牌".into()
                    };
                    out.push(AllowedAction {
                        action_type: "draw".into(),
                        label,
                        payload_schema: empty,
                    });
                }
            }
            Stage::Over => {}
        }
        out
    }

    fn play_schema(&self, who: usize) -> Option<Value> {
        let mut ids = self.playable_ids(who);
        if ids.is_empty() {
            return None;
        }
        // 高分牌与功能牌优先排在前面：玩家选牌更顺手，也有助于快速收尾不拖长局。
        ids.sort_by(|a, b| {
            let ca = self.find_card(who, a);
            let cb = self.find_card(who, b);
            let ka = ca.map(|c| (c.rank.is_wild(), core::cmp::Reverse(c.rank.code()), c.id.as_str()));
            let kb = cb.map(|c| (c.rank.is_wild(), core::cmp::Reverse(c.rank.code()), c.id.as_str()));
            ka.cmp(&kb)
        });
        let mut wild = vec![];
        let mut normal = vec![];
        for id in &ids {
            if self.find_card(who, id).is_some_and(|c| c.rank.is_wild()) {
                wild.push(id.clone());
            } else {
                normal.push(id.clone());
            }
        }
        let mut branches = vec![];
        if !normal.is_empty() {
            branches.push(json!({
                "additionalProperties": false,
                "required": ["card_id"],
                "properties": { "card_id": { "type": "string", "enum": normal } }
            }));
        }
        if !wild.is_empty() {
            branches.push(json!({
                "additionalProperties": false,
                "required": ["card_id", "color"],
                "properties": {
                    "card_id": { "type": "string", "enum": wild },
                    "color": { "title": "指定颜色", "type": "string", "enum": ["red","yellow","green","blue"] }
                }
            }));
        }
        Some(json!({
            "type": "object",
            "x-aim-style": "gold",
            "properties": {
                "card_id": { "title": "要打出的手牌" },
                "color": { "title": "指定颜色" }
            },
            "oneOf": branches
        }))
    }
}
