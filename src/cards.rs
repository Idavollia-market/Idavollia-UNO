//! UNO 牌面、牌库构成与公开素材键。

use alloc::{format, string::String, vec::Vec};
use serde::{Deserialize, Serialize};

/// 四种跟色。万能牌在打出前没有颜色。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Color {
    Red,
    Yellow,
    Green,
    Blue,
}

impl Color {
    pub(crate) const ALL: [Color; 4] = [Color::Red, Color::Yellow, Color::Green, Color::Blue];

    pub(crate) fn key(self) -> &'static str {
        match self {
            Color::Red => "red",
            Color::Yellow => "yellow",
            Color::Green => "green",
            Color::Blue => "blue",
        }
    }

    pub(crate) fn from_key(key: &str) -> Option<Self> {
        match key {
            "red" => Some(Color::Red),
            "yellow" => Some(Color::Yellow),
            "green" => Some(Color::Green),
            "blue" => Some(Color::Blue),
            _ => None,
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Color::Red => "红",
            Color::Yellow => "黄",
            Color::Green => "绿",
            Color::Blue => "蓝",
        }
    }

    pub(crate) fn prefix(self) -> &'static str {
        match self {
            Color::Red => "r",
            Color::Yellow => "y",
            Color::Green => "g",
            Color::Blue => "b",
        }
    }

    pub(crate) fn code(self) -> u8 {
        match self {
            Color::Red => 0,
            Color::Yellow => 1,
            Color::Green => 2,
            Color::Blue => 3,
        }
    }

    pub(crate) fn choice_asset(self) -> &'static str {
        match self {
            Color::Red => "color_red",
            Color::Yellow => "color_yellow",
            Color::Green => "color_green",
            Color::Blue => "color_blue",
        }
    }

    pub(crate) fn token_asset(self) -> &'static str {
        match self {
            Color::Red => "tok_red",
            Color::Yellow => "tok_yellow",
            Color::Green => "tok_green",
            Color::Blue => "tok_blue",
        }
    }
}

/// 牌面点数或功能。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Rank {
    Num(u8),
    Skip,
    Reverse,
    Draw2,
    Wild,
    Wild4,
}

impl Rank {
    pub(crate) fn code(self) -> u8 {
        match self {
            Rank::Num(n) => n,
            Rank::Skip => 10,
            Rank::Reverse => 11,
            Rank::Draw2 => 12,
            Rank::Wild => 13,
            Rank::Wild4 => 14,
        }
    }

    pub(crate) fn score(self) -> u32 {
        match self {
            Rank::Num(n) => n as u32,
            Rank::Skip | Rank::Reverse | Rank::Draw2 => 20,
            Rank::Wild | Rank::Wild4 => 50,
        }
    }

    pub(crate) fn is_wild(self) -> bool {
        matches!(self, Rank::Wild | Rank::Wild4)
    }

    pub(crate) fn label(self) -> String {
        match self {
            Rank::Num(n) => format!("{n}"),
            Rank::Skip => "停牌".into(),
            Rank::Reverse => "反转".into(),
            Rank::Draw2 => "+2".into(),
            Rank::Wild => "变色".into(),
            Rank::Wild4 => "+4".into(),
        }
    }
}

/// 一张实体牌。编号只发给持有者，牌面在打出后才公开。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Card {
    pub id: String,
    pub color: Option<Color>,
    pub rank: Rank,
}

impl Card {
    pub(crate) fn asset(&self) -> String {
        match (self.color, self.rank) {
            (_, Rank::Wild) => "wild".into(),
            (_, Rank::Wild4) => "wild4".into(),
            (Some(color), Rank::Num(n)) => format!("{}_{n}", color.prefix()),
            (Some(color), Rank::Skip) => format!("{}_skip", color.prefix()),
            (Some(color), Rank::Reverse) => format!("{}_reverse", color.prefix()),
            (Some(color), Rank::Draw2) => format!("{}_draw2", color.prefix()),
            (None, _) => "back".into(),
        }
    }

    pub(crate) fn title(&self) -> String {
        match (self.color, self.rank) {
            (_, Rank::Wild) => "万能变色".into(),
            (_, Rank::Wild4) => "万能 +4".into(),
            (Some(color), rank) => format!("{}{}", color.name(), rank.label()),
            (None, rank) => rank.label(),
        }
    }

    pub(crate) fn detail(&self) -> String {
        match self.rank {
            Rank::Num(_) => format!("打出{}色同色或同点的牌。", self.color.map(Color::name).unwrap_or("")),
            Rank::Skip => "下家停牌一次。".into(),
            Rank::Reverse => "改变出牌方向。两人局中相当于停牌。".into(),
            Rank::Draw2 => "下家摸两张并停牌。".into(),
            Rank::Wild => "指定接下来的跟色。".into(),
            Rank::Wild4 => "指定颜色，下家摸四张并停牌。仅在没有当前颜色牌时可以打出。".into(),
        }
    }

    /// 手牌自动理牌键：按红→黄→绿→蓝→万能，再按点数与功能有序排列。
    pub(crate) fn sort_key(&self) -> (u8, u8) {
        (self.color.map(Color::code).unwrap_or(4), self.rank.code())
    }
}

/// 生成一副标准 108 张牌，编号与牌面独立。
pub(crate) fn standard_deck() -> Vec<Card> {
    let mut faces = Vec::with_capacity(108);
    for color in Color::ALL {
        faces.push((Some(color), Rank::Num(0)));
        for n in 1..=9 {
            faces.push((Some(color), Rank::Num(n)));
            faces.push((Some(color), Rank::Num(n)));
        }
        for rank in [Rank::Skip, Rank::Reverse, Rank::Draw2] {
            faces.push((Some(color), rank));
            faces.push((Some(color), rank));
        }
    }
    for _ in 0..4 {
        faces.push((None, Rank::Wild));
        faces.push((None, Rank::Wild4));
    }
    faces
        .into_iter()
        .enumerate()
        .map(|(i, (color, rank))| Card {
            id: format!("c{i:03}"),
            color,
            rank,
        })
        .collect()
}
