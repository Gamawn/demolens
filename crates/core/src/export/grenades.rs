//! Grenades by kind: how many were bought, thrown, did something, and died in the pocket.

use super::json::{Obj, num};
use super::noise;
use crate::analysis::{Ctx, PlayerReport, weapons};
use crate::demo::model::*;
use serde_json::Value;

const KINDS: [GrenadeKind; 4] = [GrenadeKind::Flash, GrenadeKind::Smoke, GrenadeKind::He, GrenadeKind::Molotov];

/// Damage of a grenade that went off: (to enemies, to teammates).
pub fn dealt(c: &Ctx, by: Pid, e: &UtilEvent) -> (u32, u32) {
    let (until, is): (i32, fn(&str) -> bool) = match e.kind {
        GrenadeKind::He => (e.tick + 4, |w| w.contains("hegrenade")),
        GrenadeKind::Molotov => (e.tick + 8 * 64, |w| w.contains("inferno") || w.contains("molotov") || w.contains("incgrenade")),
        _ => return (0, 0),
    };
    let (mut enemy, mut team) = (0, 0);
    for h in c.m.events.hurts.iter().filter(|h| h.attacker == Some(by) && h.round == e.round && h.tick >= e.tick - 2 && h.tick <= until && is(&weapons::hit_key(&h.weapon))) {
        *(if c.enemies(by, h.victim, e.round) { &mut enemy } else { &mut team }) += h.dmg.max(0) as u32;
    }
    (enemy, team)
}

/// An item of the inventory or of a purchase.
fn kind_of(item: &str) -> Option<GrenadeKind> {
    Some(match weapons::hit_key(item).as_str() {
        "flashbang" => GrenadeKind::Flash,
        "smokegrenade" => GrenadeKind::Smoke,
        "hegrenade" => GrenadeKind::He,
        "molotov" | "incgrenade" => GrenadeKind::Molotov,
        _ => return None,
    })
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Line {
    bought: u32,
    thrown: u32,
    /// A flash that blinded an enemy for a second or more, an HE or a fire that hurt an enemy.
    worked: u32,
    damage: u32,
    /// Still carried at death.
    left: u32,
}

#[derive(Debug, Clone, Default)]
pub struct Grenades {
    lines: [Line; KINDS.len()],
    rounds: u32,
}

impl Grenades {
    pub fn of(c: &Ctx, r: &PlayerReport) -> Grenades {
        let p = r.pid;
        let mut g = Grenades { rounds: r.basic.rounds as u32, ..Default::default() };
        let at = |k: GrenadeKind| KINDS.iter().position(|x| *x == k);
        for e in c.m.events.utility.iter().filter(|e| e.thrower == Some(p) && e.phase == UtilPhase::Detonate) {
            let Some(i) = at(e.kind) else { continue };
            let damage = dealt(c, p, e).0;
            let blinded = e.kind == GrenadeKind::Flash && r.utility.flashes_detail.iter().any(|f| f.tick == e.tick && f.enemies > 0);
            g.lines[i].thrown += 1;
            g.lines[i].damage += damage;
            g.lines[i].worked += (damage > 0 || blinded) as u32;
        }
        for round in &c.m.rounds {
            for i in c.m.purchases_of(p, round).iter().filter_map(|x| at(kind_of(&x.item)?)) {
                g.lines[i].bought += 1;
            }
            for i in c.m.kills_of(round).filter(|k| k.victim == p).flat_map(|k| &k.victim_inventory).filter_map(|x| at(kind_of(x)?)) {
                g.lines[i].left += 1;
            }
        }
        g
    }

    pub fn merge(&mut self, o: &Grenades) {
        self.rounds += o.rounds;
        for (a, b) in self.lines.iter_mut().zip(&o.lines) {
            a.bought += b.bought;
            a.thrown += b.thrown;
            a.worked += b.worked;
            a.damage += b.damage;
            a.left += b.left;
        }
    }

    pub fn json(&self, others: &Grenades, before: Option<&Grenades>) -> Value {
        let per_round = |g: &Grenades, i: usize| (g.rounds > 0).then(|| num(g.lines[i].thrown as f32 / g.rounds as f32, 2));
        let share = |l: &Line| (l.thrown > 0).then(|| num(l.worked as f32 * 100.0 / l.thrown as f32, 0));
        let damage = |l: &Line| (l.thrown > 0).then(|| num(l.damage as f32 / l.thrown as f32, 1));
        let counts = |l: &Line| (l.worked as f64, l.thrown as f64);
        let mut out = vec![];
        for (i, kind) in KINDS.into_iter().enumerate() {
            let (me, oth) = (&self.lines[i], &others.lines[i]);
            if *me == Line::default() && oth.thrown == 0 {
                continue;
            }
            // a smoke has no result that could be counted
            let (works, hurts) = (kind != GrenadeKind::Smoke, matches!(kind, GrenadeKind::He | GrenadeKind::Molotov));
            let mut o = Obj::new()
                .set("kind", kind.label_ru())
                .set("bought", me.bought)
                .set("thrown", me.thrown)
                .set("unused_at_death", me.left)
                .opt("thrown_per_round", per_round(self, i))
                .opt("others_thrown_per_round", per_round(others, i));
            if works {
                o = o
                    .set("worked", me.worked)
                    .opt("worked_pct", share(me))
                    .opt("others_worked_pct", share(oth))
                    .opt("verdict", (me.thrown > 0 && oth.thrown > 0).then(|| noise::shares(counts(me), counts(oth), true).against()));
            }
            if hurts {
                o = o.set("damage", me.damage).opt("damage_per_throw", damage(me)).opt("others_damage_per_throw", damage(oth));
            }
            if let Some(b) = before {
                let l = &b.lines[i];
                o = o.set(
                    "before",
                    Obj::new()
                        .set("bought", l.bought)
                        .set("thrown", l.thrown)
                        .set("unused_at_death", l.left)
                        .opt("thrown_per_round", per_round(b, i))
                        .opt("worked_pct", share(l).filter(|_| works))
                        .opt("damage_per_throw", damage(l).filter(|_| hurts))
                        .build(),
                );
            }
            out.push(o.build());
        }
        Value::from(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn items_are_known_by_event_and_display_names() {
        for (item, kind) in [
            ("flashbang", GrenadeKind::Flash),
            ("Flashbang", GrenadeKind::Flash),
            ("weapon_smokegrenade", GrenadeKind::Smoke),
            ("Smoke Grenade", GrenadeKind::Smoke),
            ("High Explosive Grenade", GrenadeKind::He),
            ("Incendiary Grenade", GrenadeKind::Molotov),
            ("molotov", GrenadeKind::Molotov),
        ] {
            assert_eq!(kind_of(item), Some(kind), "{item}");
        }
        assert_eq!(kind_of("AK-47"), None);
        assert_eq!(kind_of("Decoy Grenade"), None);
    }

    #[test]
    fn rows_pool_and_compare() {
        let one = |thrown, worked, damage, rounds| {
            let mut g = Grenades { rounds, ..Default::default() };
            g.lines[2] = Line { bought: thrown + 1, thrown, worked, damage, left: 1 };
            g
        };
        let mut me = one(20, 2, 60, 50);
        me.merge(&one(20, 2, 20, 50));
        let v = me.json(&one(400, 200, 8000, 900), Some(&one(10, 5, 100, 20)));
        assert_eq!(v.as_array().unwrap().len(), 1);
        let he = &v[0];
        assert_eq!((&he["bought"], &he["thrown"], &he["worked_pct"], &he["others_worked_pct"]), (&42.into(), &40.into(), &10.into(), &50.into()));
        assert_eq!(he["verdict"], "хуже");
        assert_eq!((&he["damage_per_throw"], &he["others_damage_per_throw"]), (&2.into(), &20.into()));
        assert_eq!(he["thrown_per_round"], 0.4);
        assert_eq!(he["before"]["worked_pct"], 50);
    }
}
