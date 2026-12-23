//! 按视角裁剪公开状态、私有手牌与暖调复古标准牌桌。

use alloc::{format, string::String, vec, vec::Vec};
use plugin_sdk::abi::*;
use serde_json::{json, Value};

use crate::cards::{Card, Color};
use crate::state::{Board, Stage};

fn face(card: &Card) -> TableCard {
    TableCard {
        asset_id: card.asset(),
        alt: card.title(),
        instance_id: None,
        caption: None,
        detail: Some(card.detail()),
        detail_placement: None,
        face_down: false,
        pick: None,
    }
}

fn back_card() -> TableCard {
    TableCard {
        asset_id: "back".into(),
        alt: "牌背".into(),
        instance_id: None,
        caption: None,
        detail: None,
        detail_placement: None,
        face_down: true,
        pick: None,
    }
}

fn zone(id: &str, slot: TableSlot, label: &str, cards: Vec<TableCard>) -> TableZone {
    TableZone {
        id: id.into(),
        slot,
        label: label.into(),
        cards,
        tokens: None,
        count: None,
        order_field: None,
        when_field: None,
        drops: None,
    }
}

impl Board {
    fn my_seat(&self, viewer: &ViewerContext) -> Option<usize> {
        if viewer.access == ViewerAccess::Player {
            self.index(&viewer.viewer_id)
        } else {
            None
        }
    }

    fn privileged(viewer: &ViewerContext) -> bool {
        matches!(
            viewer.access,
            ViewerAccess::GameMaster
                | ViewerAccess::AuthorizedReplay
                | ViewerAccess::AuthorizedSpectator
        )
    }

    /// 顶栏动态阶段标题：把“轮到谁行动”与“未喊 UNO 可举报”直接放到最显眼的标题位。
    fn dynamic_phase_label(&self) -> String {
        let base = match (self.stage, self.active()) {
            (Stage::Over, _) => "终局结算".into(),
            (Stage::ChooseColor, Some(i)) => format!("轮到 {} 指定开局颜色", self.name(i)),
            (Stage::AfterDraw, Some(i)) => format!("轮到 {} 决定是否打出摸到的牌", self.name(i)),
            (Stage::Challenge, Some(i)) => format!("轮到 {} 决定是否质疑 +4", self.name(i)),
            (Stage::Play, Some(i)) => format!("轮到 {} 出牌", self.name(i)),
            _ => "出牌回合".into(),
        };
        if let Some(v) = self.vulnerable {
            format!("{base} · {} 未喊 UNO 可举报！", self.name(v))
        } else {
            base
        }
    }

    fn public(&self) -> Value {
        let seats: Vec<_> = self
            .seats
            .iter()
            .enumerate()
            .map(|(i, s)| {
                json!({
                    "actor_id": self.id(i),
                    "cards": s.hand.len(),
                    "score": s.score,
                    "uno": s.uno
                })
            })
            .collect();
        let top = self
            .top()
            .map(|c| json!({"color": c.color.map(Color::code), "rank": c.rank.code()}));
        json!({
            "summary": self.last,
            "phase_label": self.dynamic_phase_label(),
            "alive_ids": self.seats.iter().map(|s| s.info.actor_id.clone()).collect::<Vec<_>>(),
            "direction": if self.direction >= 0 { "clockwise" } else { "counterclockwise" },
            "current_color": self.color.map(Color::key),
            "top": top,
            "deck_count": self.deck.len(),
            "discard_count": self.discard.len(),
            "pending_draw": self.pending_draw,
            "force_play": self.config.force_play,
            "stacking": self.config.stacking,
            "challenge_wd4": self.config.challenge_wd4,
            "score_to_win": self.config.score_to_win,
            "seats": seats,
            "turn_owner": self.active().map(|i| self.id(i)),
            "vulnerable_id": self.vulnerable.map(|i| self.id(i)),
            "winner_id": self.winner.map(|i| self.id(i)),
        })
    }

    fn seat_private(&self, i: usize) -> Value {
        let hand: Vec<_> = self.seats[i]
            .hand
            .iter()
            .map(|c| json!({"id": c.id, "c": c.color.map(Color::code), "r": c.rank.code()}))
            .collect();
        json!({
            "hand": hand,
            "drawn_id": self.drawn.clone().filter(|_| self.turn == i && self.stage == Stage::AfterDraw),
            "uno": self.seats[i].uno
        })
    }

    fn private(&self, viewer: &ViewerContext) -> Value {
        if let Some(i) = self.my_seat(viewer) {
            return self.seat_private(i);
        }
        if Self::privileged(viewer) {
            let all: Vec<_> = (0..self.n())
                .map(|i| json!({"actor_id": self.id(i), "private": self.seat_private(i)}))
                .collect();
            return json!({"players": all});
        }
        json!({})
    }

    fn secrets(&self, i: usize) -> Vec<SecretEntry> {
        let mut cards: Vec<&Card> = self.seats[i].hand.iter().collect();
        cards.sort_by_key(|c| (c.sort_key(), c.id.as_str()));
        cards
            .into_iter()
            .map(|c| SecretEntry {
                label: format!("{} · 手牌", self.name(i)),
                content: c.title(),
                asset_id: Some(c.asset()),
            })
            .collect()
    }

    /// 弃牌区桌心状态指示物：出牌方向罗盘与累计罚牌警报（当前花色由独立大号展示区呈现）。
    fn center_tokens(&self) -> Vec<TableToken> {
        let mut tokens = vec![];
        let (dir_asset, dir_label) = if self.direction >= 0 {
            ("tok_cw", "顺时针")
        } else {
            ("tok_ccw", "逆时针")
        };
        tokens.push(TableToken {
            instance_id: Some("token:dir".into()),
            asset_id: dir_asset.into(),
            label: dir_label.into(),
            count: None,
        });
        if self.pending_draw > 0 {
            tokens.push(TableToken {
                instance_id: Some("token:penalty".into()),
                asset_id: "tok_penalty".into(),
                label: "累计罚牌".into(),
                count: Some(self.pending_draw as u32),
            });
        }
        tokens
    }

    /// 桌心独立大号「当前花色」展示区，尺寸与桌面主牌一致，一眼看清当前跟色。
    fn color_indicator_zone(&self) -> TableZone {
        let (label, card) = match self.color {
            Some(color) => {
                let title = format!("当前花色 · {}色", color.name());
                let card = TableCard {
                    asset_id: color.choice_asset().into(),
                    alt: title.clone(),
                    instance_id: Some("indicator:color".into()),
                    caption: Some(format!("跟{}色", color.name())),
                    detail: Some(format!(
                        "当前必须打出{}色牌、与弃牌顶同点/同符号的牌，或万能牌。",
                        color.name()
                    )),
                    detail_placement: None,
                    face_down: false,
                    pick: None,
                };
                (title, card)
            }
            None => {
                let card = TableCard {
                    asset_id: "wild".into(),
                    alt: "等待指定花色".into(),
                    instance_id: Some("indicator:color".into()),
                    caption: Some("待定色".into()),
                    detail: Some("正在等待玩家指定接下来的跟色。".into()),
                    detail_placement: None,
                    face_down: false,
                    pick: None,
                };
                ("当前花色 · 待定".into(), card)
            }
        };
        zone("active_color", TableSlot::Center, &label, vec![card])
    }

    fn scene(&self, mine: Option<usize>) -> UiDirective {
        let active = self.active();
        let seats = self
            .seats
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let is_active = active == Some(i);
                let is_vuln = self.vulnerable == Some(i);
                let mut badges = vec![];
                let mut seat_tokens = vec![];

                // 强提示：当前行动席位带醒目徽章与暖金回合令牌。
                if is_active {
                    let turn_label = match self.stage {
                        Stage::ChooseColor => "▶ 选色中",
                        Stage::Challenge => "▶ 决定质疑",
                        Stage::AfterDraw => "▶ 摸牌决策",
                        _ => "▶ 正在出牌",
                    };
                    badges.push(TableBadge {
                        label: turn_label.into(),
                        tone: BadgeTone::Accent,
                    });
                    seat_tokens.push(TableToken {
                        instance_id: Some("token:turn".into()),
                        asset_id: "tok_turn".into(),
                        label: "当前行动回合".into(),
                        count: None,
                    });
                }

                // UNO 状态区分：未喊可举报（红标 + 警示令牌）vs 已手动喊过 UNO（绿标安全）。
                if is_vuln {
                    badges.push(TableBadge {
                        label: "未喊 UNO!".into(),
                        tone: BadgeTone::Danger,
                    });
                    seat_tokens.push(TableToken {
                        instance_id: Some("token:alert".into()),
                        asset_id: "tok_alert".into(),
                        label: "未喊 UNO，可举报罚摸 2 张".into(),
                        count: None,
                    });
                } else if s.uno && s.hand.len() <= 2 {
                    badges.push(TableBadge {
                        label: "UNO!".into(),
                        tone: BadgeTone::Success,
                    });
                }

                if self.stage == Stage::Challenge {
                    if let Some(w) = &self.wild4 {
                        if w.actor == i {
                            badges.push(TableBadge {
                                label: "打出 +4".into(),
                                tone: BadgeTone::Neutral,
                            });
                        }
                    }
                }
                if self.pending_draw > 0 && is_active {
                    badges.push(TableBadge {
                        label: format!("待罚 +{}", self.pending_draw),
                        tone: BadgeTone::Danger,
                    });
                }
                if self.winner == Some(i) {
                    badges.push(TableBadge {
                        label: "胜出".into(),
                        tone: BadgeTone::Success,
                    });
                }

                let concealed = if Some(i) == mine { 0 } else { s.hand.len() as u32 };
                // 柔和暗化非焦点席位，让“轮到谁出牌”与“未喊 UNO”一眼聚焦。
                let dimmed = self.stage != Stage::Over && !is_active && !is_vuln;

                TableSeat {
                    actor_id: self.id(i).into(),
                    status: if self.config.score_to_win == 0 {
                        format!("{} 张", s.hand.len())
                    } else {
                        format!("{} 分", s.score)
                    },
                    badges,
                    dimmed,
                    concealed,
                    shown: vec![],
                    back_asset: (concealed > 0).then(|| "back".into()),
                    token_asset: None,
                    tokens: (!seat_tokens.is_empty()).then_some(seat_tokens),
                }
            })
            .collect();

        let mut zones = vec![];

        // 牌库堆
        let mut deck_back = back_card();
        deck_back.instance_id = Some("deck:top".into());
        let mut deck = zone("deck", TableSlot::Pile, "牌库", vec![deck_back]);
        deck.count = Some(self.deck.len() as u32);
        zones.push(deck);

        // 弃牌区（挂载方向与罚牌指示物）
        let discard_cards = if let Some(top) = self.top() {
            let mut shown = face(top);
            shown.instance_id = Some("discard:top".into());
            vec![shown]
        } else {
            vec![]
        };
        let mut discard = zone("discard", TableSlot::Center, "弃牌区", discard_cards);
        discard.count = Some(self.discard.len() as u32);
        discard.tokens = Some(self.center_tokens());
        zones.push(discard);

        // 桌心大号当前花色标识区
        zones.push(self.color_indicator_zone());

        // 本人手牌（按红→黄→绿→蓝→万能自动理牌）
        if let Some(i) = mine {
            let playable = if active == Some(i) {
                self.playable_ids(i)
            } else {
                vec![]
            };
            let drawn_id = if self.turn == i && self.stage == Stage::AfterDraw {
                self.drawn.as_deref()
            } else {
                None
            };
            let need_uno_hint = self.can_precall_uno(i);
            let mut ordered: Vec<&Card> = self.seats[i].hand.iter().collect();
            ordered.sort_by_key(|c| (c.sort_key(), c.id.as_str()));
            let hand: Vec<_> = ordered
                .into_iter()
                .map(|c| {
                    let mut card = face(c);
                    card.instance_id = Some(c.id.clone());
                    if drawn_id == Some(c.id.as_str()) {
                        card.caption = Some("刚摸到".into());
                    }
                    if playable.iter().any(|id| id == &c.id) {
                        let hint = if c.rank.is_wild() && need_uno_hint {
                            Some("请选择接下来的跟色（剩 2 张记得先点「喊 UNO！」）。".into())
                        } else if c.rank.is_wild() {
                            Some("请选择接下来的跟色。".into())
                        } else if need_uno_hint {
                            Some("提示：手牌剩 2 张，出牌前可先点底部「喊 UNO！」，否则会被举报！".into())
                        } else {
                            None
                        };
                        card.pick = Some(TablePick {
                            action_type: "play".into(),
                            field: "card_id".into(),
                            value: json!(c.id),
                            requires: if c.rank.is_wild() {
                                vec!["color".into()]
                            } else {
                                vec![]
                            },
                            target_ids: vec![],
                            primary: true,
                            await_drop: None,
                            hint,
                            confirm: Some(true),
                        });
                    }
                    card
                })
                .collect();
            if !hand.is_empty() {
                zones.push(zone("hand", TableSlot::Hand, "手牌", hand));
            }

            // 专属四色宝石选色卡（仅在打万能牌或开局选色时展开）
            if playable
                .iter()
                .any(|id| self.find_card(i, id).is_some_and(|c| c.rank.is_wild()))
                || self.stage == Stage::ChooseColor
            {
                let cards = Color::ALL
                    .into_iter()
                    .map(|color| TableCard {
                        asset_id: color.choice_asset().into(),
                        alt: format!("指定{}色", color.name()),
                        instance_id: Some(format!("color:{}", color.key())),
                        caption: Some(format!("{}色", color.name())),
                        detail: Some(format!("将当前跟色切换为{}色。", color.name())),
                        detail_placement: None,
                        face_down: false,
                        pick: Some(TablePick {
                            action_type: if self.stage == Stage::ChooseColor {
                                "choose_color".into()
                            } else {
                                "play".into()
                            },
                            field: "color".into(),
                            value: json!(color.key()),
                            requires: vec![],
                            target_ids: vec![],
                            primary: self.stage == Stage::ChooseColor,
                            await_drop: None,
                            hint: None,
                            confirm: Some(true),
                        }),
                    })
                    .collect();
                let mut choices = zone("colors", TableSlot::Choices, "选择跟色", cards);
                if self.stage != Stage::ChooseColor {
                    choices.when_field = Some("color".into());
                }
                zones.push(choices);
            }
        }

        UiDirective::TableScene {
            seats,
            zones,
            center_note: Some(self.last.clone()),
        }
    }

    pub(crate) fn project(&self, viewer: &ViewerContext) -> ProjectedView {
        let mine = self.my_seat(viewer);
        let mut ui = vec![];
        if mine.is_none() && Self::privileged(viewer) {
            ui.push(UiDirective::SecretDrawer {
                entries: (0..self.n()).flat_map(|i| self.secrets(i)).collect(),
                press_to_reveal: false,
            });
        }
        ui.push(self.scene(mine));
        ProjectedView {
            room_id: self.room.clone(),
            viewer_id: viewer.viewer_id.clone(),
            phase: self.stage.key().into(),
            phase_seq: 0,
            round_num: self.turn_no,
            floor_mode: self.floor_mode(),
            active_speaker_id: self.active().map(|i| self.id(i).into()),
            players: self.seats.iter().map(|s| s.info.clone()).collect(),
            public_state: self.public(),
            private_state: self.private(viewer),
            allowed_actions: mine.map(|i| self.allowed(i)).unwrap_or_default(),
            ui_directives: ui,
        }
    }
}
