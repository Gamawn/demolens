//! Where the bomb is at any moment of a round, worked out from the bomb events and the positions.
//!
//! The demo says who picked the bomb up and who dropped it, with two gaps:
//! - the position of a drop is the player's, while the bomb flies on (about 200 units when thrown).
//!   Where it came to rest is known from the next pickup: it is picked up by touching it;
//! - a pickup right after the buy time is sometimes missing. The carrier then shows up later, dropping or
//!   planting a bomb that he never picked up.

use super::model::*;

/// Ticks a dropped bomb takes to come to rest.
const FLIGHT: i32 = 45;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Bomb {
    Carried(Pid),
    /// Lies on the ground. The place is exact if somebody picks it up later in the round; otherwise it is
    /// where the player lost it.
    Dropped(Vec3),
    Planted(Vec3),
    Defused(Vec3),
    Exploded(Vec3),
}

/// `Bomb` from `since` until the next step; a dropped bomb flies from `from` to its place first.
struct Step {
    since: i32,
    bomb: Bomb,
    from: Vec3,
}

impl MatchData {
    /// The bomb at `tick` of the round; None if the demo has not shown it yet.
    pub fn bomb_at(&self, r: &Round, tick: i32) -> Option<Bomb> {
        let steps = self.bomb_steps(r);
        let i = steps.iter().rposition(|s| s.since <= tick)?;
        let s = &steps[i];
        Some(match s.bomb {
            Bomb::Dropped(to) => {
                let flight = steps.get(i + 1).map_or(FLIGHT, |n| (n.since - s.since).clamp(1, FLIGHT));
                let left = 1.0 - ((tick - s.since) as f32 / flight as f32).min(1.0);
                let k = 1.0 - left * left; // slows down as it lands
                let mix = |a: f32, b: f32| a + (b - a) * k;
                Bomb::Dropped(Vec3::new(mix(s.from.x, to.x), mix(s.from.y, to.y), mix(s.from.z, to.z)))
            }
            b => b,
        })
    }

    fn bomb_steps(&self, r: &Round) -> Vec<Step> {
        let mut steps: Vec<Step> = vec![];
        for e in self.events.bomb.iter().filter(|e| e.round == r.num) {
            let pos = e.pos.or_else(|| self.valid_pos(e.player?, self.timeline.frame_at(e.tick)?));
            let last = steps.last().map(|s| s.bomb);
            if let Some(Bomb::Planted(at)) = last {
                match e.action {
                    BombAction::Defused => steps.push(Step { since: e.tick, bomb: Bomb::Defused(at), from: at }),
                    BombAction::Exploded => steps.push(Step { since: e.tick, bomb: Bomb::Exploded(at), from: at }),
                    _ => {}
                }
                continue;
            }
            let (Some(p), Some(pos)) = (e.player, pos) else { continue };
            match e.action {
                BombAction::Pickup => take(&mut steps, e.tick, p, pos),
                BombAction::Drop | BombAction::BeginPlant | BombAction::Planted => {
                    if last != Some(Bomb::Carried(p)) {
                        let (tick, at) = self.missing_pickup(r, &steps, p, e.tick).unwrap_or((e.tick, pos));
                        take(&mut steps, tick, p, at);
                    }
                    match e.action {
                        BombAction::Drop => steps.push(Step { since: e.tick, bomb: Bomb::Dropped(pos), from: pos }),
                        BombAction::Planted => steps.push(Step { since: e.tick, bomb: Bomb::Planted(pos), from: pos }),
                        _ => {}
                    }
                }
                BombAction::BeginDefuse | BombAction::Defused | BombAction::Exploded => {}
            }
        }
        steps
    }

    /// `p` has the bomb at `until`, but nothing says when he took it: most likely when he was closest to
    /// where it had been dropped.
    fn missing_pickup(&self, r: &Round, steps: &[Step], p: Pid, until: i32) -> Option<(i32, Vec3)> {
        let Some(Step { since, bomb: Bomb::Dropped(at), .. }) = steps.last() else { return None };
        self.timeline
            .frame_range(r.freeze_end.max(since + 1), until)
            .filter_map(|f| Some((self.timeline.ticks[f], self.valid_pos(p, f)?)))
            .min_by(|a, b| a.1.dist(at).total_cmp(&b.1.dist(at)))
    }

    fn valid_pos(&self, p: Pid, f: usize) -> Option<Vec3> {
        self.timeline.tracks.get(p as usize).map(|t| t.pos(f)).filter(|v| v.is_valid())
    }
}

/// `p` picks the bomb up at `at`, which is also where it was lying.
fn take(steps: &mut Vec<Step>, tick: i32, p: Pid, at: Vec3) {
    if let Some(Step { bomb: Bomb::Dropped(rest), .. }) = steps.last_mut() {
        *rest = at;
    }
    steps.push(Step { since: tick, bomb: Bomb::Carried(p), from: at });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f32) -> Vec3 {
        Vec3::new(x, 0.0, 0.0)
    }
    /// One round, ticks 1000..=2000. Player 0 stands at x = 0, player 1 runs from x = -300, one unit per tick.
    fn game(events: &[(i32, BombAction, Pid, f32)]) -> MatchData {
        let mut m = MatchData::default();
        m.rounds.push(Round {
            num: 1,
            freeze_end: 1000,
            end: 1900,
            window_end: 2000,
            winner: None,
            reason: String::new(),
            sides: vec![Some(Side::T); 2],
            score_after: [0, 0],
            equip: vec![0; 2],
            money: vec![0; 2],
        });
        m.timeline.ticks = (1000..=2000).collect();
        for p in 0..2 {
            let mut t = Track::with_len(1001, false);
            for f in 0..1001 {
                (t.x[f], t.y[f], t.z[f]) = (if p == 0 { 0.0 } else { f as f32 - 300.0 }, 0.0, 0.0);
            }
            m.timeline.tracks.push(t);
        }
        m.events.bomb = events.iter().map(|&(tick, action, p, x)| BombEvent { tick, round: 1, action, player: Some(p), pos: Some(at(x)) }).collect();
        m
    }
    fn look(m: &MatchData, tick: i32) -> Option<Bomb> {
        m.bomb_at(&m.rounds[0], tick)
    }

    #[test]
    fn follows_the_events() {
        use BombAction::*;
        let m = game(&[(900, Pickup, 0, 0.0), (1100, Drop, 0, 0.0), (1400, Pickup, 1, 200.0), (1500, BeginPlant, 1, 210.0), (1600, Planted, 1, 210.0), (1700, BeginDefuse, 0, 220.0), (1800, Defused, 0, 220.0)]);
        assert_eq!(look(&m, 800), None);
        assert_eq!(look(&m, 1000), Some(Bomb::Carried(0)));
        // flies from the player to where it is picked up later
        assert_eq!(look(&m, 1100), Some(Bomb::Dropped(at(0.0))));
        assert!(matches!(look(&m, 1120), Some(Bomb::Dropped(v)) if v.x > 50.0 && v.x < 200.0));
        assert_eq!(look(&m, 1200), Some(Bomb::Dropped(at(200.0))));
        assert_eq!(look(&m, 1550), Some(Bomb::Carried(1)));
        assert_eq!(look(&m, 1700), Some(Bomb::Planted(at(210.0))));
        // where it was planted, not where the defuser stands
        assert_eq!(look(&m, 1900), Some(Bomb::Defused(at(210.0))));
    }

    #[test]
    fn restores_a_missing_pickup() {
        use BombAction::*;
        // thrown away in freeze time at x = 0; player 1 is there at tick 1300 and later dies with the bomb
        let m = game(&[(900, Pickup, 0, 0.0), (950, Drop, 0, 0.0), (1700, Drop, 1, 400.0)]);
        assert_eq!(look(&m, 1299), Some(Bomb::Dropped(at(0.0))));
        assert_eq!(look(&m, 1300), Some(Bomb::Carried(1)));
        assert_eq!(look(&m, 1699), Some(Bomb::Carried(1)));
        // nobody takes it again: stays where it was lost
        assert_eq!(look(&m, 2000), Some(Bomb::Dropped(at(400.0))));
    }

    #[test]
    fn left_at_the_spawn() {
        use BombAction::*;
        let m = game(&[(900, Pickup, 0, 0.0), (950, Drop, 0, 5.0)]);
        assert_eq!(look(&m, 1900), Some(Bomb::Dropped(at(5.0))));
    }
}
