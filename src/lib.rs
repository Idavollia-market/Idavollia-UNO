//! 《UNO》规则插件。使用宿主随机流，按席位裁剪手牌与摸牌结果。

#![cfg_attr(not(test), no_std)]

extern crate alloc;
#[cfg(not(test))]
extern crate std;

mod actions;
mod cards;
mod presentation;
mod state;
mod view;

use alloc::{collections::BTreeSet, string::String, vec};
use plugin_sdk::{abi::*, export_plugin, AtpPlugin, PluginRng};
use state::{Board, Config, Stage};

/// 经典 UNO 的无状态裁判。
#[derive(Default)]
pub struct UnoGame;

impl AtpPlugin for UnoGame {
    fn init_game(&self, mut input: InitGameInput, rng: &mut impl PluginRng) -> Result<InitGameOutput, AbiError> {
        input.players.retain(|p| p.player_type != PlayerType::Gm);
        input.players.sort_by_key(|p| p.seat_no);
        let mut ids = BTreeSet::new();
        let mut seats = BTreeSet::new();
        if !(2..=10).contains(&input.players.len())
            || input.players.iter().any(|p| {
                p.seat_no == 0
                    || p.id.trim().is_empty()
                    || p.display_name.trim().is_empty()
                    || p.player_type == PlayerType::Npc
                    || !ids.insert(p.id.clone())
                    || !seats.insert(p.seat_no)
            })
        {
            return Err(AbiError::new(
                "invalid_players",
                "需要 2 至 10 个有效参战席位，座号和玩家标识须唯一。",
            ));
        }
        let identities = input
            .players
            .iter()
            .map(|p| {
                (
                    p.id.clone(),
                    PlayerIdentity {
                        role_id: Some("player".into()),
                        team_id: None,
                    },
                )
            })
            .collect();
        let config = Config::read(input.config)?;
        let mut board = Board {
            room: input.room_id,
            config: config.clone(),
            seats: vec![],
            deck: vec![],
            discard: vec![],
            color: None,
            direction: 1,
            turn: 0,
            turn_no: 1,
            stage: Stage::Play,
            drawn: None,
            pending_draw: 0,
            pending_skip: false,
            wild4: None,
            vulnerable: None,
            winner: None,
            last: String::new(),
        };
        let mut events = vec![];
        board.open(input.players, config, rng, &mut events)?;
        Ok(InitGameOutput {
            state: PluginState {
                phase: board.phase(),
                data: board.encode()?,
                identities,
            },
            events,
        })
    }

    fn project_view(&self, input: ProjectViewInput) -> Result<ProjectedView, AbiError> {
        Ok(Board::decode(input.state.data)?.project(&input.viewer))
    }

    fn project_presentation(&self, input: ProjectPresentationInput) -> Result<Option<Presentation>, AbiError> {
        Ok(presentation::project(&input.viewer, &input.step_events))
    }

    fn validate_action(&self, input: ValidateActionInput) -> Result<ValidationResult, AbiError> {
        Ok(match Board::decode(input.state)?.validate(&input.actor_id, &input.action) {
            Ok(()) => ValidationResult::Valid,
            Err(msg) => ValidationResult::Invalid {
                code: "illegal_action".into(),
                message: msg,
                hint: Some("请核对自己的手牌、当前跟色以及是否轮到你行动。".into()),
            },
        })
    }

    fn apply_action(&self, input: ApplyActionInput, rng: &mut impl PluginRng) -> Result<ApplyActionOutput, AbiError> {
        let mut state = input.state;
        let mut board = Board::decode(state.data)?;
        board
            .validate(&input.actor_id, &input.action)
            .map_err(|msg| AbiError::new("illegal_action", msg))?;
        let mut events = vec![];
        board.apply(&input.actor_id, &input.action, rng, &mut events);
        let phase = board.phase();
        let reenter_phase = board.stage != Stage::Over
            && (phase.active_speaker_id != state.phase.active_speaker_id
                || phase.name != state.phase.name
                || phase.floor_mode != state.phase.floor_mode
                || matches!(input.action.action_type.as_str(), "call_uno" | "catch_uno"));
        state.phase = phase;
        state.data = board.encode()?;
        Ok(ApplyActionOutput {
            state,
            events,
            reenter_phase,
        })
    }

    fn check_victory(&self, input: CheckVictoryInput) -> Result<Option<VictoryResult>, AbiError> {
        Ok(Board::decode(input.state)?.victory())
    }

    fn get_fallback_action(&self, input: FallbackActionInput) -> Result<Option<GameAction>, AbiError> {
        Ok(Board::decode(input.state.data)?.fallback(&input.actor_id))
    }
}

export_plugin!(UnoGame);

#[cfg(test)]
mod tests;
