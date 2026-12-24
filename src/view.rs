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

    /// 顶栏提示当前决策、罚牌风险和漏喊窗口。
    fn dynamic_phase_label(&self) -> String {
        let base = match (self.stage, self.active()) {
            (Stage::Over, _) => self.last.clone(),
            (Stage::ChooseColor, Some(i)) => format!("轮到 {} 指定开局颜色", self.name(i)),
            (Stage::AfterDraw, Some(i)) => format!("轮到 {} 决定是否打出摸到的牌", self.name(i)),
            (Stage::Challenge, Some(i)) => {
                format!("{} 接受 +4 或质疑 · 质疑失败摸 6 张", self.name(i))
            }
            (Stage::Play, Some(i)) if self.pending_draw > 0 => {
                format!("{} 面临累计罚牌 +{}", self.name(i), self.pending_draw)
            }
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

    /// 普通牌直接展示跟色，万能牌在独立区域展示玩家指定的颜色。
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
        if let Some(color) = self.top().and_then(|card| card.color) {
            tokens.push(TableToken {
                instance_id: Some("indicator:color".into()),
                asset_id: format!("tok_{}", color.key()),
                label: format!("跟{}色", color.name()),
                count: None,
            });
        }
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

    /// 万能牌的实际跟色与弃牌图案不同，保留选色演出的目标。
    fn color_indicator_zone(color: Color) -> TableZone {
        let title = format!("跟{}色", color.name());
        let card = TableCard {
            asset_id: color.choice_asset().into(),
            alt: title.clone(),
            instance_id: Some("indicator:color".into()),
            caption: None,
            detail: Some(format!("万能牌已指定{}色。", color.name())),
            detail_placement: None,
            face_down: false,
            pick: None,
        };
        zone("active_color", TableSlot::Center, &title, vec![card])
    }

    fn scene(&self, mine: Option<usize>) -> StageComponent {
        let active = self.active();
        let seats = self
            .seats
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let is_active = active == Some(i);
                let is_vuln = self.vulnerable == Some(i);
                let mut badges = vec![];
                // 头像的行动边框和牌数由宿主提供，徽章仅提示额外状态。
                if is_vuln {
                    badges.push(TableBadge {
                        label: if Some(i) == mine { "快补喊 UNO" } else { "漏喊 UNO" }.into(),
                        tone: BadgeTone::Danger,
                    });
                } else if self.stage != Stage::Over && s.uno && (1..=2).contains(&s.hand.len()) {
                    badges.push(TableBadge {
                        label: "UNO!".into(),
                        tone: BadgeTone::Success,
                    });
                } else if self.stage != Stage::Over && s.hand.len() == 2 {
                    badges.push(TableBadge {
                        label: if Some(i) == mine && self.can_precall_uno(i) {
                            "记得喊 UNO".into()
                        } else {
                            "剩 2 张".into()
                        },
                        tone: BadgeTone::Accent,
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

                TableSeat {
                    actor_id: self.id(i).into(),
                    status: if self.config.score_to_win == 0 {
                        String::new()
                    } else {
                        format!("{} 分", s.score)
                    },
                    badges,
                    dimmed: false,
                    concealed,
                    shown: vec![],
                    back_asset: (concealed > 0).then(|| "back".into()),
                    token_asset: None,
                    tokens: None,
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
        let label = if self.stage == Stage::ChooseColor {
            "等待选色"
        } else {
            "弃牌区"
        };
        let mut discard = zone("discard", TableSlot::Center, label, discard_cards);
        discard.count = Some(self.discard.len() as u32);
        discard.tokens = Some(self.center_tokens());
        zones.push(discard);

        // 开局待定色时只展示弃牌和候选色，避免重复显示两张万能牌。
        if self.top().is_some_and(|card| card.rank.is_wild()) {
            if let Some(color) = self.color {
                zones.push(Self::color_indicator_zone(color));
            }
        }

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
                    if playable.iter().any(|id| id == &c.id) {
                        // 金边仅用于本席可出的手牌，弃牌和飞牌仍用原牌面。
                        card.asset_id = format!("play_{}", card.asset_id);
                        card.caption = Some(if drawn_id == Some(c.id.as_str()) {
                            "刚摸到".into()
                        } else {
                            "▲".into()
                        });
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
                || (active == Some(i) && self.stage == Stage::ChooseColor)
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

        StageComponent::TableScene {
            seats,
            zones,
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
        // 单局牌桌占满舞台。积分榜只读公开分数，窄窗口下自动排到桌面下方。
        let table = item(self.scene(mine)).key("table").height(vh(92));
        let root = if self.config.score_to_win == 0 {
            table
        } else {
            let scoreboard = item(StageComponent::NamedSandboxPanel {
                panel_id: "scoreboard".into(),
            })
            .key("scoreboard")
            .min_width(236)
            .max_width(288)
            .width(fr(1));
            row([table.min_width(720).width(fr(4)), scoreboard])
                .collapse(Collapse::Stack)
                .gap(GapToken::Md)
        };
        ui.insert(0, layout(root));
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
