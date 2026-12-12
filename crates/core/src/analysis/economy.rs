//! Economy: buy type per round compared with the team, unspent money.

use super::Ctx;
use crate::demo::model::*;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Buy {
    Pistol,
    Eco,
    Force,
    Full,
}

impl Buy {
    pub fn of(equip: f32, pistol: bool) -> Buy {
        if pistol {
            Buy::Pistol
        } else if equip < 1500.0 {
            Buy::Eco
        } else if equip < 3600.0 {
            Buy::Force
        } else {
            Buy::Full
        }
    }
    pub fn label_ru(self) -> &'static str {
        match self {
            Buy::Pistol => "пистолетка",
            Buy::Eco => "эко",
            Buy::Force => "форс",
            Buy::Full => "фулл-бай",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoundEco {
    pub round: u16,
    pub side: Side,
    pub equip: u16,
    pub money_left: u16,
    pub team_equip: f32,
    pub buy: Buy,
    pub team_buy: Buy,
    pub won: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Economy {
    pub rounds: Vec<RoundEco>,
    /// Bought far more or far less than the team.
    pub desync: u16,
    pub avg_money_left_full: Option<f32>,
}

pub fn is_pistol_round(num: u16) -> bool {
    num == 1 || num == 13
}

pub fn compute(c: &Ctx, p: Pid) -> Economy {
    let mut e = Economy::default();
    let mut left = vec![];
    for r in &c.m.rounds {
        let Some(side) = r.sides.get(p as usize).copied().flatten() else { continue };
        let mates: Vec<usize> = (0..c.n).filter(|&q| r.sides[q] == Some(side)).collect();
        let team_equip = mates.iter().map(|&q| r.equip[q] as f32).sum::<f32>() / mates.len().max(1) as f32;
        let pistol = is_pistol_round(r.num);
        let equip = r.equip[p as usize];
        let buy = Buy::of(equip as f32, pistol);
        let team_buy = Buy::of(team_equip, pistol);
        if !pistol && ((buy == Buy::Full && team_buy == Buy::Eco) || (buy == Buy::Eco && team_buy == Buy::Full)) {
            e.desync += 1;
        }
        if buy == Buy::Full {
            left.push(r.money[p as usize] as f32);
        }
        e.rounds.push(RoundEco {
            round: r.num,
            side,
            equip,
            money_left: r.money[p as usize],
            team_equip,
            buy,
            team_buy,
            won: r.winner == Some(side),
        });
    }
    e.avg_money_left_full = super::geom::mean(&left);
    e
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buy_types() {
        assert_eq!(Buy::of(800.0, true), Buy::Pistol);
        assert_eq!(Buy::of(1000.0, false), Buy::Eco);
        assert_eq!(Buy::of(2700.0, false), Buy::Force);
        assert_eq!(Buy::of(5200.0, false), Buy::Full);
        assert!(is_pistol_round(13) && !is_pistol_round(12));
    }
}
