//! 按当前查看者可见的本步事件生成飞牌、回合流转、喊 UNO、抓包与质疑演出。

use alloc::format;
use plugin_sdk::{abi::*, CueBuilder, PresentationBuilder};

fn color_card_asset(key: &str) -> &'static str {
    match key {
        "red" => "color_red",
        "yellow" => "color_yellow",
        "green" => "color_green",
        "blue" => "color_blue",
        _ => "wild",
    }
}

fn color_name(key: &str) -> &'static str {
    match key {
        "red" => "红色",
        "yellow" => "黄色",
        "green" => "绿色",
        "blue" => "蓝色",
        _ => "指定色",
    }
}

pub(crate) fn project(viewer: &ViewerContext, events: &[GameEvent]) -> Option<Presentation> {
    let seq = events.last()?.seq;
    let dramatic = events.iter().any(|e| {
        matches!(
            e.event_type.as_str(),
            "challenge_won" | "challenge_lost" | "uno_caught" | "round_won"
        )
    });
    let mut batch = if dramatic {
        PresentationBuilder::queue(format!("uno-{seq}"))
    } else {
        PresentationBuilder::new(format!("uno-{seq}"))
    };

    for event in events {
        match event.event_type.as_str() {
            "hands_dealt" => {
                batch.push(
                    CueBuilder::new(MotionKind::Shuffle)
                        .to(BoardAnchor::pile("deck"))
                        .subject(MotionSubject::asset("back", Some("洗牌发牌".into()))),
                );
            }
            "starter_flipped" => {
                if let Some(asset) = event.payload["asset_id"].as_str() {
                    batch.next_group();
                    batch.push(
                        CueBuilder::new(MotionKind::Flip)
                            .from(BoardAnchor::pile("deck"))
                            .to(BoardAnchor::instance("discard:top"))
                            .subject(MotionSubject::asset(
                                asset,
                                event.payload["summary"].as_str().map(Into::into),
                            ))
                            .face(CardFace::Up)
                            .title("开局翻牌"),
                    );
                }
            }
            "card_played" => {
                let actor = event.actor_id.as_deref()?;
                let asset = event.payload["asset_id"].as_str().unwrap_or("back");
                let own = if viewer.access == ViewerAccess::Player && viewer.viewer_id == actor {
                    events
                        .iter()
                        .find(|e| {
                            e.event_type == "play_origin" && e.actor_id.as_deref() == Some(actor)
                        })
                        .and_then(|e| e.payload["card_id"].as_str())
                } else {
                    None
                };
                let from = own
                    .map(BoardAnchor::instance)
                    .unwrap_or_else(|| BoardAnchor::seat(actor));
                let title = event.payload["title"].as_str().map(Into::into);
                let subject = match own {
                    Some(id) => MotionSubject::instance(id, Some(asset.into()), title),
                    None => MotionSubject::asset(asset, title),
                };
                batch.push(
                    CueBuilder::new(MotionKind::Move)
                        .from(from)
                        .to(BoardAnchor::instance("discard:top"))
                        .subject(subject)
                        .face(CardFace::Up)
                        .title("出牌"),
                );
            }
            "player_skipped" => {
                if let Some(target) = event.payload["target_id"].as_str() {
                    batch.next_group();
                    batch.push(
                        CueBuilder::new(MotionKind::Badge)
                            .to(BoardAnchor::seat(target))
                            .title("停牌跳过"),
                    );
                }
            }
            "direction_reversed" => {
                let clockwise = event.payload["direction"].as_str() != Some("counterclockwise");
                let asset = if clockwise { "tok_cw" } else { "tok_ccw" };
                let label = if clockwise {
                    "转向 · 顺时针"
                } else {
                    "转向 · 逆时针"
                };
                batch.next_group();
                batch.push(
                    CueBuilder::new(MotionKind::Orient)
                        .to(BoardAnchor::instance("token:dir"))
                        .subject(MotionSubject::asset(asset, Some(label.into())))
                        .title(label),
                );
            }
            "color_chosen" => {
                if let Some(key) = event.payload["color"].as_str() {
                    let cname = color_name(key);
                    batch.next_group();
                    batch.push(
                        CueBuilder::new(MotionKind::Highlight)
                            .to(BoardAnchor::instance("indicator:color"))
                            .subject(MotionSubject::asset(
                                color_card_asset(key),
                                Some(format!("当前花色：{cname}")),
                            ))
                            .title(format!("切换为{cname}")),
                    );
                }
            }
            "penalty_stacked" => {
                let total = event.payload["pending_draw"].as_u64().unwrap_or(2);
                batch.next_group();
                batch.push(
                    CueBuilder::new(MotionKind::Float)
                        .to(BoardAnchor::zone("discard"))
                        .subject(MotionSubject::asset(
                            "tok_penalty",
                            Some(format!("累计 +{total}")),
                        ))
                        .title(format!("罚牌叠加 +{total}")),
                );
            }
            "cards_drawn" => {
                let actor = event.actor_id.as_deref()?;
                let count = event.payload["count"].as_u64().unwrap_or(1) as u32;
                let own = viewer.access == ViewerAccess::Player && viewer.viewer_id == actor;
                let to = if own {
                    BoardAnchor::zone("hand")
                } else {
                    BoardAnchor::seat(actor)
                };
                batch.next_group();
                batch.push(
                    CueBuilder::new(MotionKind::Draw)
                        .from(BoardAnchor::pile("deck"))
                        .to(to)
                        .subject(MotionSubject::stack_item(
                            Some("back".into()),
                            Some(format!("摸 {count} 张")),
                            Some(count),
                        ))
                        .face(CardFace::Down),
                );
            }
            "uno_called" => {
                if let Some(actor) = event.actor_id.as_deref() {
                    let late = event.payload["late"].as_bool().unwrap_or(false);
                    batch.next_group();
                    batch.push(
                        CueBuilder::new(MotionKind::Badge)
                            .to(BoardAnchor::seat(actor))
                            .title(if late { "补喊 UNO!" } else { "UNO!" }),
                    );
                }
            }
            "uno_missed" => {
                if let Some(target) = event.payload["target_id"].as_str() {
                    batch.next_group();
                    batch.push(
                        CueBuilder::new(MotionKind::Badge)
                            .to(BoardAnchor::seat(target))
                            .title("未喊 UNO!"),
                    );
                }
            }
            "uno_caught" => {
                if let Some(target) = event.payload["target_id"].as_str() {
                    batch.next_group();
                    let detail = event.payload["summary"]
                        .as_str()
                        .unwrap_or("举报成功！未喊 UNO 罚摸 2 张牌。");
                    batch.push(
                        CueBuilder::new(MotionKind::Highlight)
                            .to(BoardAnchor::seat(target))
                            .card_asset("tok_alert")
                            .title("抓包！未喊 UNO")
                            .detail(detail)
                            .hold_ms(950),
                    );
                }
            }
            "challenge_won" => {
                if let Some(target) = event.payload["target_id"].as_str() {
                    batch.next_group();
                    let detail = event.payload["summary"]
                        .as_str()
                        .unwrap_or("质疑成功，出牌方罚摸 4 张。");
                    batch.push(
                        CueBuilder::new(MotionKind::Highlight)
                            .to(BoardAnchor::seat(target))
                            .card_asset("wild4")
                            .title("质疑成功")
                            .detail(detail)
                            .hold_ms(900),
                    );
                }
            }
            "challenge_lost" => {
                if let Some(actor) = event.actor_id.as_deref() {
                    batch.next_group();
                    let detail = event.payload["summary"]
                        .as_str()
                        .unwrap_or("质疑失败，挑战方罚摸 6 张并停牌。");
                    batch.push(
                        CueBuilder::new(MotionKind::Highlight)
                            .to(BoardAnchor::seat(actor))
                            .card_asset("wild4")
                            .title("质疑失败")
                            .detail(detail)
                            .hold_ms(900),
                    );
                }
            }
            "turn_changed" => {
                if let Some(next) = event.payload["next_id"].as_str() {
                    batch.next_group();
                    if let Some(prev) = event.payload["prev_id"].as_str() {
                        batch.push(
                            CueBuilder::new(MotionKind::Move)
                                .from(BoardAnchor::seat(prev))
                                .to(BoardAnchor::instance("token:turn"))
                                .subject(MotionSubject::instance(
                                    "token:turn",
                                    Some("tok_turn".into()),
                                    Some("轮到行动".into()),
                                )),
                        );
                    }
                    batch.push(
                        CueBuilder::new(MotionKind::Speaker)
                            .to(BoardAnchor::seat(next))
                            .title("轮到出牌"),
                    );
                }
            }
            "deck_recycled" => {
                batch.push(
                    CueBuilder::new(MotionKind::Shuffle)
                        .to(BoardAnchor::pile("deck"))
                        .subject(MotionSubject::asset("back", Some("洗回牌库".into()))),
                );
            }
            "round_won" => {
                if let Some(actor) = event.actor_id.as_deref() {
                    batch.next_group();
                    let detail = event.payload["summary"]
                        .as_str()
                        .unwrap_or("率先出完手牌，赢得本轮！");
                    batch.push(
                        CueBuilder::new(MotionKind::Highlight)
                            .to(BoardAnchor::seat(actor))
                            .card_asset("back")
                            .title("出完手牌")
                            .detail(detail)
                            .hold_ms(1000),
                    );
                }
            }
            _ => {}
        }
    }
    batch.build()
}
