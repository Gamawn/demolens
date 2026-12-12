//! Weapon facts the analysis needs: class, max running speed (accuracy threshold = 34% of it), price.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Class {
    Pistol,
    Smg,
    Rifle,
    Sniper,
    Shotgun,
    Mg,
    Knife,
    Grenade,
    Other,
}

impl Class {
    pub fn label_ru(self) -> &'static str {
        match self {
            Class::Pistol => "пистолеты",
            Class::Smg => "ПП",
            Class::Rifle => "винтовки",
            Class::Sniper => "снайперки",
            Class::Shotgun => "дробовики",
            Class::Mg => "пулемёты",
            Class::Knife => "нож",
            Class::Grenade => "гранаты",
            Class::Other => "другое",
        }
    }
    /// Guns whose first-bullet accuracy depends on standing still.
    pub fn is_gun(self) -> bool {
        matches!(self, Class::Pistol | Class::Smg | Class::Rifle | Class::Sniper | Class::Shotgun | Class::Mg)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Info {
    pub class: Class,
    pub max_speed: f32,
    pub price: u16,
    pub display: &'static str,
}

/// Normalise names from events ("ak47", "weapon_ak47") and props ("AK-47").
pub fn key(name: &str) -> String {
    let l = name.trim().to_lowercase();
    let l = l.strip_prefix("weapon_").unwrap_or(&l).to_string();
    l.replace([' ', '-'], "")
}

pub fn info(name: &str) -> Info {
    let k = key(name);
    let i = |class, max_speed, price, display| Info { class, max_speed, price, display };
    use Class::*;
    match k.as_str() {
        "ak47" => i(Rifle, 215.0, 2700, "AK-47"),
        "m4a1" | "m4a4" => i(Rifle, 225.0, 2900, "M4A4"),
        "m4a1silencer" | "m4a1s" | "m4a1_silencer" => i(Rifle, 225.0, 2900, "M4A1-S"),
        "famas" => i(Rifle, 220.0, 1950, "FAMAS"),
        "galilar" | "galil" => i(Rifle, 215.0, 1800, "Galil AR"),
        "aug" => i(Rifle, 220.0, 3300, "AUG"),
        "sg556" | "sg553" => i(Rifle, 210.0, 3000, "SG 553"),
        "awp" => i(Sniper, 200.0, 4750, "AWP"),
        "ssg08" => i(Sniper, 230.0, 1700, "SSG 08"),
        "scar20" => i(Sniper, 215.0, 5000, "SCAR-20"),
        "g3sg1" => i(Sniper, 215.0, 5000, "G3SG1"),
        "mp9" => i(Smg, 240.0, 1250, "MP9"),
        "mac10" => i(Smg, 240.0, 1050, "MAC-10"),
        "mp7" => i(Smg, 220.0, 1500, "MP7"),
        "mp5sd" => i(Smg, 235.0, 1500, "MP5-SD"),
        "ump45" => i(Smg, 230.0, 1200, "UMP-45"),
        "p90" => i(Smg, 230.0, 2350, "P90"),
        "bizon" | "ppbizon" => i(Smg, 240.0, 1400, "PP-Bizon"),
        "nova" => i(Shotgun, 220.0, 1050, "Nova"),
        "xm1014" => i(Shotgun, 215.0, 2000, "XM1014"),
        "sawedoff" => i(Shotgun, 210.0, 1100, "Sawed-Off"),
        "mag7" => i(Shotgun, 225.0, 1300, "MAG-7"),
        "m249" => i(Mg, 195.0, 5200, "M249"),
        "negev" => i(Mg, 150.0, 1700, "Negev"),
        "glock" | "glock18" => i(Pistol, 240.0, 200, "Glock-18"),
        "hkp2000" | "p2000" => i(Pistol, 240.0, 200, "P2000"),
        "usp_silencer" | "usps" | "uspsilencer" => i(Pistol, 240.0, 200, "USP-S"),
        "p250" => i(Pistol, 240.0, 300, "P250"),
        "fiveseven" => i(Pistol, 240.0, 500, "Five-SeveN"),
        "tec9" => i(Pistol, 240.0, 500, "Tec-9"),
        "cz75a" | "cz75auto" => i(Pistol, 240.0, 500, "CZ75-Auto"),
        "deagle" | "deserteagle" => i(Pistol, 230.0, 700, "Desert Eagle"),
        "revolver" | "r8revolver" => i(Pistol, 220.0, 600, "R8"),
        "elite" | "dualberettas" => i(Pistol, 240.0, 300, "Dual Berettas"),
        "hegrenade" | "hegrenadeprojectile" | "highexplosivegrenade" => i(Grenade, 245.0, 300, "HE"),
        "flashbang" => i(Grenade, 245.0, 200, "Флешка"),
        "smokegrenade" => i(Grenade, 245.0, 300, "Смок"),
        "molotov" | "inferno" => i(Grenade, 245.0, 400, "Молотов"),
        "incgrenade" | "incendiarygrenade" => i(Grenade, 245.0, 500, "Зажигалка"),
        "decoy" | "decoygrenade" => i(Grenade, 245.0, 50, "Декой"),
        "taser" | "zeus" | "zeusx27" => i(Other, 220.0, 200, "Zeus"),
        "c4" | "c4explosive" => i(Other, 250.0, 0, "C4"),
        "planted_c4" => i(Other, 250.0, 0, "взрыв бомбы"),
        "world" | "worldspawn" | "worldent" => i(Other, 250.0, 0, "падение"),
        k if k.contains("knife") || k.contains("bayonet") || k.contains("karambit") || k.contains("dagger") => {
            i(Knife, 250.0, 0, "Нож")
        }
        _ => i(Other, 250.0, 0, "?"),
    }
}

/// Weapon family as `player_hurt` reports it: alternates come under their base weapon
/// (M4A1-S → m4a1, USP-S → hkp2000, CZ75 → p250, R8 → deagle, MP5-SD → mp7), every knife is "knife",
/// and display names ("AK-47", "High Explosive Grenade") map to the same keys as event names.
pub fn hit_key(name: &str) -> String {
    let k = key(name);
    let fam = match k.as_str() {
        "m4a1silencer" | "m4a1_silencer" | "m4a1s" | "m4a1_silencer_off" | "m4a4" => "m4a1",
        "usp_silencer" | "usps" | "uspsilencer" | "usp_silencer_off" | "p2000" => "hkp2000",
        "cz75a" | "cz75auto" => "p250",
        "revolver" | "r8revolver" | "deserteagle" => "deagle",
        "mp5sd" => "mp7",
        "highexplosivegrenade" | "hegrenadeprojectile" => "hegrenade",
        "incendiarygrenade" => "incgrenade",
        "decoygrenade" => "decoy",
        "glock18" => "glock",
        "galil" => "galilar",
        "sg553" => "sg556",
        "ppbizon" => "bizon",
        "dualberettas" => "elite",
        "zeus" | "zeusx27" => "taser",
        _ if info(&k).class == Class::Knife => "knife",
        _ => return k,
    };
    fam.to_string()
}

/// Weapons whose first bullet is only accurate when standing still (counter-strafe metrics use these).
pub fn needs_stop(name: &str) -> bool {
    match info(name).class {
        Class::Rifle | Class::Sniper | Class::Smg | Class::Mg => true,
        Class::Pistol => hit_key(name) == "deagle",
        _ => false,
    }
}

pub fn display(name: &str) -> String {
    let inf = info(name);
    if inf.display == "?" { name.trim_start_matches("weapon_").to_string() } else { inf.display.to_string() }
}

pub fn is_grenade_item(name: &str) -> bool {
    info(name).class == Class::Grenade
}

/// Accuracy threshold: moving slower than this, the first bullet is as accurate as standing.
pub fn accurate_speed(name: &str, scoped: bool) -> f32 {
    let inf = info(name);
    let max = if scoped && inf.class == Class::Sniper && key(name) == "awp" { 100.0 } else { inf.max_speed };
    max * 0.34
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn families_match_across_sources() {
        // weapon_fire, player_hurt and the held-weapon prop name the same gun differently
        for (fire, hurt, held) in [
            ("weapon_m4a1_silencer", "m4a1", "M4A1-S"),
            ("weapon_m4a1", "m4a1", "M4A4"),
            ("weapon_usp_silencer", "hkp2000", "USP-S"),
            ("weapon_hkp2000", "hkp2000", "P2000"),
            ("weapon_cz75a", "p250", "CZ75-Auto"),
            ("weapon_revolver", "deagle", "R8 Revolver"),
            ("weapon_ak47", "ak47", "AK-47"),
            ("weapon_knife_skeleton", "knife", "Skeleton Knife"),
        ] {
            assert_eq!(hit_key(fire), hit_key(hurt), "{fire}");
            assert_eq!(hit_key(held), hit_key(hurt), "{held}");
        }
        assert_ne!(hit_key("inferno"), hit_key("Molotov"));
        assert_eq!(display("High Explosive Grenade"), "HE");
        assert!(needs_stop("weapon_ak47") && needs_stop("weapon_deagle") && !needs_stop("weapon_glock") && !needs_stop("weapon_nova"));
    }
}
