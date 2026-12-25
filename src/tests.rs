//! UNO 规则、信息隔离、确定性与整局收敛验收。

use super::*;
use crate::cards::{standard_deck, Color, Rank};
use crate::state::{Board, Stage};
use alloc::collections::BTreeSet;
use serde_json::{json, Value};

#[derive(Clone, Copy)]
struct Seed(u64);

impl PluginRng for Seed {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        z ^ (z >> 31)
    }
}

fn players(n: u32) -> Vec<RoomPlayer> {
    (1..=n)
        .map(|seat_no| RoomPlayer {
            id: format!("p{seat_no}"),
            display_name: format!("{seat_no} 号"),
            player_type: PlayerType::LocalHuman,
            seat_no,
        })
        .collect()
}

fn default_config() -> Value {
    json!({
        "starter": 1,
        "force_play": true,
        "stacking": false,
        "challenge_wd4": true,
        "score_to_win": 0
    })
}

fn init(n: u32, seed: u64, config: Value) -> InitGameOutput {
    UnoGame
        .init_game(
            InitGameInput {
                room_id: "uno".into(),
                config,
                players: players(n),
                rng_seed: seed,
            },
            &mut Seed(seed),
        )
        .unwrap()
}

fn viewer(id: &str, access: ViewerAccess) -> ViewerContext {
    ViewerContext {
        viewer_id: id.into(),
        role_id: None,
        team_id: None,
        access,
    }
}

fn act(kind: &str, payload: Value) -> GameAction {
    GameAction {
        action_type: kind.into(),
        payload,
        client_req_id: None,
        expected_phase_seq: None,
    }
}

struct Game {
    state: PluginState,
    rng: Seed,
}

impl Game {
    fn start(n: u32, seed: u64, config: Value) -> Self {
        let mut rng = Seed(seed);
        let out = UnoGame
            .init_game(
                InitGameInput {
                    room_id: "uno".into(),
                    players: players(n),
                    config,
                    rng_seed: seed,
                },
                &mut rng,
            )
            .unwrap();
        Self { state: out.state, rng }
    }

    fn board(&self) -> Board {
        Board::decode(self.state.data.clone()).unwrap()
    }

    fn apply(&mut self, actor: &str, action: GameAction) {
        let out = UnoGame
            .apply_action(
                ApplyActionInput {
                    state: self.state.clone(),
                    actor_id: actor.into(),
                    action,
                },
                &mut self.rng,
            )
            .unwrap();
        self.state = out.state;
    }

    fn step_fallback(&mut self) -> bool {
        let board = self.board();
        let Some(who) = board.active() else { return false };
        let actor = board.id(who).to_string();
        let action = board.fallback(&actor).expect("行动者应有兜底动作");
        assert!(board.validate(&actor, &action).is_ok(), "兜底动作必须合法");
        self.apply(&actor, action);
        true
    }
}

#[test]
fn deck_has_108_unique_cards() {
    let deck = standard_deck();
    assert_eq!(deck.len(), 108);
    let ids: BTreeSet<_> = deck.iter().map(|c| c.id.clone()).collect();
    assert_eq!(ids.len(), 108);
    assert_eq!(deck.iter().filter(|c| c.rank == Rank::Wild).count(), 4);
    assert_eq!(deck.iter().filter(|c| c.rank == Rank::Wild4).count(), 4);
    assert_eq!(deck.iter().filter(|c| c.color == Some(Color::Red) && c.rank == Rank::Num(0)).count(), 1);
    assert_eq!(deck.iter().filter(|c| c.color == Some(Color::Red) && c.rank == Rank::Num(7)).count(), 2);
}

#[test]
fn init_filters_gm_and_deals_seven() {
    let mut seats = players(4);
    seats.push(RoomPlayer {
        id: "gm".into(),
        display_name: "主持".into(),
        player_type: PlayerType::Gm,
        seat_no: 9,
    });
    let out = UnoGame
        .init_game(
            InitGameInput {
                room_id: "uno".into(),
                config: default_config(),
                players: seats,
                rng_seed: 1,
            },
            &mut Seed(1),
        )
        .unwrap();
    let board = Board::decode(out.state.data).unwrap();
    assert_eq!(board.seats.len(), 4);
    assert!(board.seats.iter().all(|s| s.hand.len() == 7 || s.hand.len() == 9));
    let total: usize = board.seats.iter().map(|s| s.hand.len()).sum::<usize>() + board.deck.len() + board.discard.len();
    assert_eq!(total, 108);
}

#[test]
fn init_is_deterministic() {
    let a = init(3, 7, default_config());
    let b = init(3, 7, default_config());
    assert_eq!(a.state.data, b.state.data);
    assert_eq!(a.events.len(), b.events.len());
}

#[test]
fn opponent_cannot_see_private_card_ids() {
    let out = init(3, 2, default_config());
    let board = Board::decode(out.state.data.clone()).unwrap();
    let p1 = board.project(&viewer("p1", ViewerAccess::Player));
    let p2 = board.project(&viewer("p2", ViewerAccess::Player));
    let spec = board.project(&viewer("spec", ViewerAccess::Spectator));
    let p1_ids: Vec<String> = p1.private_state["hand"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap().to_string())
        .collect();
    let dumped = serde_json::to_string(&p2).unwrap();
    for id in &p1_ids {
        assert!(!dumped.contains(id), "对手视图泄露了 {id}");
    }
    assert_eq!(spec.private_state, json!({}));
    assert!(spec.allowed_actions.is_empty());
    let public = serde_json::to_string(&p1.public_state).unwrap();
    for id in &p1_ids {
        assert!(!public.contains(id));
    }
}

#[test]
fn wild_four_requires_no_current_color() {
    let mut board = Game::start(2, 11, default_config()).board();
    board.turn = 0;
    board.stage = Stage::Play;
    board.color = Some(Color::Red);
    board.pending_draw = 0;
    let four = standard_deck().into_iter().find(|c| c.rank == Rank::Wild4).unwrap();
    let red = standard_deck().into_iter().find(|c| c.color == board.color).unwrap();
    board.seats[0].hand = vec![four.clone(), red];
    assert!(!board.playable_ids(0).contains(&four.id));
    board.seats[0].hand.pop();
    assert!(board.playable_ids(0).contains(&four.id));
}

#[test]
fn stacked_last_draw_two_counts_all_penalties_before_scoring() {
    let mut board = Game::start(2, 11, default_config()).board();
    board.turn = 0;
    board.stage = Stage::Play;
    board.config.stacking = true;
    board.pending_draw = 4;
    board.pending_skip = true;
    let mut cards = standard_deck().into_iter().filter(|c| c.rank == Rank::Draw2);
    board.discard = vec![cards.next().unwrap()];
    let last = cards.next().unwrap();
    let play = act("play", json!({"card_id": last.id}));
    board.seats[0].hand = vec![last];
    let before = board.seats[1].hand.len();
    assert!(board.validate("p1", &play).is_ok());
    board.apply("p1", &play, &mut Seed(1), &mut vec![]);
    assert_eq!(board.seats[1].hand.len(), before + 6);
    assert_eq!(board.seats[0].score, board.hand_score(1));
    assert_eq!(board.pending_draw, 0);
    assert_eq!(board.winner, Some(0));
}

#[test]
fn two_player_reverse_returns_turn() {
    let mut board = Game::start(2, 5, default_config()).board();
    board.direction = 1;
    board.turn = 0;
    board.stage = Stage::Play;
    board.pending_draw = 0;
    board.color = Some(Color::Red);
    let reverse = crate::cards::Card {
        id: "rev".into(),
        color: Some(Color::Red),
        rank: Rank::Reverse,
    };
    board.seats[0].hand = vec![
        reverse.clone(),
        crate::cards::Card { id: "n1".into(), color: Some(Color::Blue), rank: Rank::Num(1) },
        crate::cards::Card { id: "n2".into(), color: Some(Color::Blue), rank: Rank::Num(2) },
    ];
    board.discard = vec![crate::cards::Card { id: "top".into(), color: Some(Color::Red), rank: Rank::Num(9) }];
    let mut events = vec![];
    let mut rng = Seed(1);
    board.apply("p1", &act("play", json!({"card_id":"rev"})), &mut rng, &mut events);
    assert_eq!(board.direction, -1);
    assert_eq!(board.turn, 0);
}

#[test]
fn fallback_finishes_two_and_ten_player_games() {
    for n in [2u32, 10] {
        let mut game = Game::start(n, 21 + n as u64, default_config());
        let mut steps = 0;
        while game.board().stage != Stage::Over && steps < 800 {
            assert!(game.step_fallback());
            steps += 1;
        }
        assert_eq!(game.board().stage, Stage::Over, "{n} 人局未能在 {steps} 步内结束");
        let victory = UnoGame.check_victory(CheckVictoryInput { state: game.state.data.clone() }).unwrap();
        assert!(victory.is_some());
    }
}

#[test]
fn cannot_draw_when_force_play_and_has_card() {
    let mut game = Game::start(3, 4, default_config());
    for _ in 0..3 {
        if game.board().stage == Stage::Play {
            break;
        }
        game.step_fallback();
    }
    let board = game.board();
    if board.stage != Stage::Play {
        return;
    }
    let who = board.turn;
    if board.playable_ids(who).is_empty() {
        return;
    }
    let err = board.validate(board.id(who), &act("draw", json!({}))).unwrap_err();
    assert!(err.contains("必须出牌"));
}

fn can_play(view: &ProjectedView, card: &TableCard) -> bool {
    view.ui_directives.iter().flat_map(stage_items).any(|item| {
        let StageComponent::TableScene { actions, .. } = item else { return false };
        actions.iter().any(|action| action.action_type == "play" && action.bindings.iter().any(|binding| {
            matches!(&binding.source, TableSource::Card { id: Some(id), zone: Some(zone), .. }
                if zone == "hand" && Some(id.as_str()) == card.instance_id.as_deref())
                && binding.assign.contains_key("card_id")
        }))
    })
}

#[test]
fn table_scene_has_sorted_hand_tokens_and_dedicated_color_choices() {
    let mut board = Game::start(3, 9, default_config()).board();
    board.stage = Stage::Play;
    board.turn = 0;
    board.color = Some(Color::Blue);
    board.direction = -1;
    board.seats[0].hand = vec![
        crate::cards::Card { id: "w1".into(), color: None, rank: Rank::Wild },
        crate::cards::Card { id: "b9".into(), color: Some(Color::Blue), rank: Rank::Num(9) },
        crate::cards::Card { id: "r2".into(), color: Some(Color::Red), rank: Rank::Num(2) },
    ];
    board.discard = vec![crate::cards::Card { id: "top".into(), color: Some(Color::Blue), rank: Rank::Draw2 }];
    board.config.stacking = false;
    board.pending_draw = 0;

    let p1 = board.project(&viewer("p1", ViewerAccess::Player));
    assert_schema_1_3_layout(&p1);
    assert!(
        !p1.ui_directives.iter().any(|d| matches!(d, UiDirective::SecretDrawer { .. })),
        "普通玩家不应重复下发 SecretDrawer"
    );
    let scene = p1
        .ui_directives
        .iter()
        .flat_map(stage_items)
        .find_map(|d| match d {
            StageComponent::TableScene { zones, .. } => Some(zones),
            _ => None,
        })
        .expect("应包含 TableScene");

    let hand = scene.iter().find(|z| z.id == "hand").unwrap();
    let assets: Vec<_> = hand.cards.iter().map(|c| c.asset_id.as_str()).collect();
    assert_eq!(assets, vec!["r_2", "play_b_9", "play_wild"], "仅可出牌带金边，理牌顺序保持不变");

    let discard = scene.iter().find(|z| z.id == "discard").unwrap();
    let tok_assets: Vec<_> = discard
        .tokens
        .as_ref()
        .unwrap()
        .iter()
        .map(|t| t.asset_id.as_str())
        .collect();
    assert_eq!(tok_assets, vec!["tok_ccw", "tok_blue"]);
    assert!(!scene.iter().any(|z| z.id == "active_color"));
    assert_eq!(discard.cards[0].asset_id, "b_draw2");
    assert!(!can_play(&p1, &hand.cards[0]));
    assert!(hand.cards[0].caption.is_none());
    for card in &hand.cards[1..] {
        assert_eq!(card.caption.as_deref(), Some("▲"));
        assert!(!card.alt.contains("可出"));
        assert!(can_play(&p1, card));
    }

    let choices = scene.iter().find(|z| z.id == "colors").unwrap();
    let choice_assets: Vec<_> = choices.cards.iter().map(|c| c.asset_id.as_str()).collect();
    assert_eq!(choice_assets, vec!["color_red", "color_yellow", "color_green", "color_blue"]);

    let priv_view = board.project(&viewer("gm", ViewerAccess::AuthorizedReplay));
    assert!(
        priv_view.ui_directives.iter().any(|d| matches!(d, UiDirective::SecretDrawer { .. })),
        "授权复盘应保留全局 SecretDrawer"
    );
}

#[test]
fn manual_call_uno_and_catch_uno_work_as_expected() {
    let mut board = Game::start(3, 15, default_config()).board();
    board.stage = Stage::Play;
    board.turn = 0;
    board.direction = 1;
    board.color = Some(Color::Red);
    board.pending_draw = 0;
    board.vulnerable = None;
    board.seats[0].uno = false;
    board.seats[0].hand = vec![
        crate::cards::Card { id: "r5".into(), color: Some(Color::Red), rank: Rank::Num(5) },
        crate::cards::Card { id: "b1".into(), color: Some(Color::Blue), rank: Rank::Num(1) },
    ];
    board.discard = vec![crate::cards::Card { id: "top".into(), color: Some(Color::Red), rank: Rank::Num(3) }];

    // 场景 1：手牌 2 张忘喊 UNO 直接出牌 -> 开放全桌举报窗口，非下家（p3）也能举报令 p1 罚摸 2 张。
    let mut events = vec![];
    let mut rng = Seed(42);
    board.apply("p1", &act("play", json!({"card_id": "r5"})), &mut rng, &mut events);
    assert_eq!(board.seats[0].hand.len(), 1);
    assert!(!board.seats[0].uno);
    assert_eq!(board.vulnerable, Some(0));
    assert_eq!(board.floor_mode(), FloorMode::OpenFloor);
    assert_eq!(board.turn, 1);
    assert!(board.allowed(0).iter().any(|a| a.action_type == "call_uno"));
    assert!(board.allowed(1).iter().any(|a| a.action_type == "catch_uno"));
    assert!(board.allowed(2).iter().any(|a| a.action_type == "catch_uno"));
    for (id, label) in [("p1", "快补喊 UNO"), ("p3", "漏喊 UNO")] {
        let view = board.project(&viewer(id, ViewerAccess::Player));
        let items = view.ui_directives.iter().flat_map(stage_items);
        assert!(items.into_iter().any(|item| matches!(
            item, StageComponent::TableScene { seats, .. }
                if seats[0].badges.iter().any(|badge| badge.label == label)
        )));
    }

    // 第 3 席 p3 抢先举报 p1
    let mut catch_events = vec![];
    assert!(board.validate("p3", &act("catch_uno", json!({}))).is_ok());
    board.apply("p3", &act("catch_uno", json!({})), &mut rng, &mut catch_events);
    assert_eq!(board.seats[0].hand.len(), 3, "被举报后应罚摸 2 张变成 3 张");
    assert_eq!(board.vulnerable, None);
    assert_eq!(board.floor_mode(), FloorMode::Sequential);
    assert_eq!(board.turn, 1, "举报不应消耗当前行动者 p2 的回合");

    // 场景 2：提前手动喊 UNO 后再出倒数第二张牌 -> 安全无漏洞。
    board.turn = 0;
    board.color = Some(Color::Red);
    board.seats[0].uno = false;
    board.seats[0].hand = vec![
        crate::cards::Card { id: "r8".into(), color: Some(Color::Red), rank: Rank::Num(8) },
        crate::cards::Card { id: "g4".into(), color: Some(Color::Green), rank: Rank::Num(4) },
    ];
    let mut call_events = vec![];
    assert!(board.validate("p1", &act("call_uno", json!({}))).is_ok());
    board.apply("p1", &act("call_uno", json!({})), &mut rng, &mut call_events);
    assert!(board.seats[0].uno);
    assert_eq!(board.turn, 0, "提前喊 UNO 不应结束自己回合");
    board.apply("p1", &act("play", json!({"card_id": "r8"})), &mut rng, &mut call_events);
    assert_eq!(board.seats[0].hand.len(), 1);
    assert!(board.seats[0].uno);
    assert_eq!(board.vulnerable, None, "已手动喊过 UNO 不应被举报");
    assert_eq!(board.floor_mode(), FloorMode::Sequential);
}

#[test]
fn single_round_leaves_turn_and_counts_to_the_table() {
    let mut board = Game::start(3, 19, default_config()).board();
    board.stage = Stage::Play;
    board.turn = 1;
    board.vulnerable = None;

    let view = board.project(&viewer("p1", ViewerAccess::Player));
    assert_schema_1_3_layout(&view);
    assert_eq!(view.public_state["phase_label"].as_str(), Some("轮到 2 号 出牌"));
    let seats = view
        .ui_directives
        .iter()
        .flat_map(stage_items)
        .find_map(|d| match d {
            StageComponent::TableScene { seats, .. } => Some(seats),
            _ => None,
        })
        .unwrap();
    assert_eq!(view.active_speaker_id.as_deref(), Some("p2"));
    assert_eq!(view.ui_directives.iter().flat_map(stage_items).count(), 1);
    assert!(seats.iter().all(|s| !s.dimmed && s.status.is_empty()));
    assert!(seats[1].tokens.is_none() && seats[1].badges.is_empty());
    assert_eq!(seats[1].concealed, board.seats[1].hand.len() as u32);
}

fn table_zones(view: &ProjectedView) -> &[TableZone] {
    view.ui_directives.iter().flat_map(stage_items).find_map(|item| match item {
        StageComponent::TableScene { zones, .. } => Some(zones.as_slice()),
        _ => None,
    }).unwrap()
}

#[test]
fn wild_color_choices_are_private_and_selected_color_is_public() {
    let mut board = Game::start(2, 15, default_config()).board();
    board.stage = Stage::ChooseColor;
    board.turn = 0;
    board.color = None;
    board.discard = vec![crate::cards::Card { id: "top".into(), color: None, rank: Rank::Wild }];
    for id in ["p1", "p2"] {
        let view = board.project(&viewer(id, ViewerAccess::Player));
        let zones = table_zones(&view);
        assert!(!zones.iter().any(|z| z.id == "active_color"));
        assert_eq!(zones.iter().any(|z| z.id == "colors"), id == "p1");
    }
    board.apply("p1", &act("choose_color", json!({"color":"blue"})), &mut Seed(8), &mut vec![]);
    for id in ["p1", "p2"] {
        let view = board.project(&viewer(id, ViewerAccess::Player));
        let zones = table_zones(&view);
        let color = zones.iter().find(|z| z.id == "active_color").unwrap();
        assert_eq!(color.cards[0].asset_id, "color_blue");
        assert_eq!(color.cards[0].instance_id.as_deref(), Some("indicator:color"));
        assert!(!can_play(&view, &color.cards[0]));
        assert_eq!(zones.iter().find(|z| z.id == "discard").unwrap().tokens.as_ref().unwrap().len(), 1);
    }
}

#[test]
fn scoreboard_only_in_points_mode_with_native_score_fallback() {
    for n in [2, 10] {
        let mut config = default_config();
        config["score_to_win"] = json!(500);
        let mut board = Game::start(n, 19, config).board();
        board.seats[0].score = 143;
        let view = board.project(&viewer("p1", ViewerAccess::Player));
        let items: Vec<_> = view.ui_directives.iter().flat_map(stage_items).collect();
        assert_eq!(items.len(), 2);
        assert!(matches!(items[0], StageComponent::TableScene { seats, .. } if seats[0].status == "143 分"));
        assert!(matches!(items[1], StageComponent::NamedSandboxPanel { panel_id } if panel_id == "scoreboard"));
        assert_eq!(view.public_state["seats"][0]["score"], 143);
    }
}

#[test]
fn only_just_drawn_card_is_marked_after_draw() {
    let mut board = Game::start(2, 15, default_config()).board();
    board.stage = Stage::AfterDraw;
    board.turn = 0;
    board.color = Some(Color::Blue);
    board.drawn = Some("new".into());
    board.seats[0].hand = ["old", "new"].map(|id| crate::cards::Card {
        id: id.into(), color: Some(Color::Blue), rank: Rank::Num(9),
    }).to_vec();
    for id in ["p1", "p2"] {
        let view = board.project(&viewer(id, ViewerAccess::Player));
        let hand = table_zones(&view).iter().find(|z| z.id == "hand").unwrap();
        for card in &hand.cards {
            let drawn = card.instance_id.as_deref() == Some("new");
            assert_eq!(can_play(&view, card), drawn);
            assert_eq!(card.asset_id.starts_with("play_"), drawn);
            assert_eq!(card.caption.as_deref(), drawn.then_some("刚摸到"));
        }
    }
}

#[test]
fn every_hand_face_has_a_registered_playable_variant() {
    let schema: Value = serde_json::from_str(include_str!("../ui_schema.json")).unwrap();
    for card in standard_deck() {
        let key = format!("play_{}", card.asset());
        let path = schema["assets"]["images"][&key].as_str().expect("缺少可出牌素材声明");
        assert!(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(path).is_file(), "{key}");
    }
}

// 沿布局树读取真实组件，检验各视角的手牌、点选及具名面板。
fn stage_items(d: &UiDirective) -> Vec<&StageComponent> {
    fn collect<'a>(node: &'a LayoutNode, out: &mut Vec<&'a StageComponent>) {
        match node {
            LayoutNode::Item { content, .. } => out.push(content),
            LayoutNode::Row { children, .. } | LayoutNode::Column { children, .. } => {
                for child in children { collect(child, out); }
            }
        }
    }
    let mut out = Vec::new();
    if let UiDirective::Layout { root } = d {
        collect(root, &mut out);
    }
    out
}

fn assert_schema_1_3_layout(view: &ProjectedView) {
    let dumped = serde_json::to_string(view).unwrap();
    assert!(!dumped.contains("\"center_note\""));
    assert!(!dumped.contains("\"target_selector\""));
    assert!(matches!(
        view.ui_directives.first(),
        Some(UiDirective::Layout {
            root: LayoutNode::Item {
                content: StageComponent::TableScene { .. },
                ..
            }
        })
    ));
    let layouts = view
        .ui_directives
        .iter()
        .filter(|d| matches!(d, UiDirective::Layout { .. }))
        .count();
    assert_eq!(layouts, 1);
}

#[test]
fn schema_1_3_layout_and_summary_cover_all_stages_and_viewers() {
    let mut board = Game::start(3, 27, default_config()).board();
    board.last = "开局发牌完成。".into();
    for stage in [
        Stage::ChooseColor,
        Stage::Play,
        Stage::AfterDraw,
        Stage::Challenge,
        Stage::Over,
    ] {
        board.stage = stage;
        for v in [
            viewer("p1", ViewerAccess::Player),
            viewer("p2", ViewerAccess::Player),
            viewer("spec", ViewerAccess::Spectator),
            viewer("replay", ViewerAccess::AuthorizedReplay),
        ] {
            let projected = board.project(&v);
            assert_schema_1_3_layout(&projected);
            assert_eq!(projected.public_state["summary"], json!("开局发牌完成。"));
            let has_secret = projected
                .ui_directives
                .iter()
                .any(|d| matches!(d, UiDirective::SecretDrawer { .. }));
            assert_eq!(has_secret, v.access == ViewerAccess::AuthorizedReplay);
        }
    }
}
#[test]
fn wild_four_stacks_from_first_card_with_and_without_challenge() {
    use crate::cards::Card;
    for (challenge, response, penalty) in [(true, "accept", 8), (true, "challenge", 10), (false, "draw", 8)] {
        let mut board = Game::start(3, 22, default_config()).board();
        board.turn = 0;
        board.stage = Stage::Play;
        board.direction = 1;
        board.color = Some(Color::Red);
        board.config.stacking = true;
        board.config.challenge_wd4 = challenge;
        board.pending_draw = 0;
        for i in 0..2 {
            board.seats[i].hand = vec![
                Card { id: format!("wild{i}"), color: None, rank: Rank::Wild4 },
                Card { id: format!("blue{i}"), color: Some(Color::Blue), rank: Rank::Num(3) },
                Card { id: format!("green{i}"), color: Some(Color::Green), rank: Rank::Num(4) },
            ];
        }
        let mut rng = Seed(123);
        for i in 0..2 {
            let actor = board.id(i).to_string();
            let action = act("play", json!({"card_id":format!("wild{i}"),"color":"red"}));
            assert!(board.allowed(i).iter().any(|a| a.action_type == "play"));
            assert!(board.validate(&actor, &action).is_ok());
            board.apply(&actor, &action, &mut rng, &mut vec![]);
            assert_eq!(board.pending_draw, 4 * (i as u8 + 1));
        }
        let before = board.seats[2].hand.len();
        let answer = act(response, json!({}));
        assert!(board.validate("p3", &answer).is_ok());
        board.apply("p3", &answer, &mut rng, &mut vec![]);
        assert_eq!(board.seats[2].hand.len(), before + penalty);
        assert_eq!(board.pending_draw, 0);
        assert_eq!(board.turn, 0);
    }
}

#[test]
fn five_hundred_points_mode_finishes_on_threshold() {
    let mut config = default_config();
    config["score_to_win"] = json!(500);
    let mut game = Game::start(3, 19, config);
    let mut rounds = 0;
    for _ in 0..3000 {
        let board = game.board();
        if let Some(winner) = board.winner {
            assert!(board.seats[winner].score >= 500);
            assert!(rounds > 0);
            return;
        }
        assert!(board.seats.iter().all(|s| s.score < 500));
        let total: u32 = board.seats.iter().map(|s| s.score).sum();
        assert!(game.step_fallback());
        if game.board().seats.iter().map(|s| s.score).sum::<u32>() > total {
            rounds += 1;
        }
    }
    panic!("积分模式未结束");
}
#[test]
fn wild_four_finishes_points_match_only_after_the_penalty() {
    let mut board = Game::start(2, 42, default_config()).board();
    board.config.score_to_win = 500;
    board.config.stacking = true;
    board.stage = Stage::Play;
    board.turn = 0;
    board.color = Some(Color::Blue);
    board.pending_draw = 0;
    board.seats[0].score = 490;
    board.seats[0].hand = vec![crate::cards::Card { id: "end".into(), color: None, rank: Rank::Wild4 }];
    board.seats[1].hand = vec![crate::cards::Card { id: "single".into(), color: Some(Color::Red), rank: Rank::Num(1) }];
    board.deck = standard_deck().into_iter().filter(|c| c.rank == Rank::Num(3)).take(4).collect();
    let action = act("play", json!({"card_id":"end","color":"red"}));
    assert!(board.validate("p1", &action).is_ok());
    board.apply("p1", &action, &mut Seed(7), &mut vec![]);
    assert_eq!(board.seats[1].hand.len(), 5);
    assert_eq!(board.seats[0].score, 503);
    assert_eq!(board.winner, Some(0));
}
