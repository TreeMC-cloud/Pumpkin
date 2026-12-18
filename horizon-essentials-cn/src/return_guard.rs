//! Distinct protection rules for the public harbor and the survival landing pad.
pub(crate) const RETURN: [f64; 3] = [12.5, 63., 76.5];

pub(crate) fn hostile(kind: &str) -> bool {
    matches!(
        kind,
        "minecraft:spider"
            | "minecraft:cave_spider"
            | "minecraft:skeleton"
            | "minecraft:zombie"
            | "minecraft:zombie_villager"
            | "minecraft:husk"
            | "minecraft:creeper"
            | "minecraft:witch"
            | "minecraft:drowned"
            | "minecraft:slime"
            | "minecraft:stray"
            | "minecraft:bogged"
            | "minecraft:phantom"
            | "minecraft:pillager"
            | "minecraft:enderman"
    )
}

pub(crate) fn sheltered(kind: &str) -> bool {
    matches!(kind, "minecraft:player" | "minecraft:villager")
}

pub(crate) fn harbor_hit(cause: &str) -> bool {
    matches!(
        cause,
        "minecraft:mob_attack"
            | "minecraft:mob_attack_no_aggro"
            | "minecraft:arrow"
            | "minecraft:mob_projectile"
            | "minecraft:trident"
    )
}

pub(crate) fn protects(kind: &str, cause: &str, [x, y, z]: [f64; 3]) -> bool {
    kind == "minecraft:player"
        && matches!(
            cause,
            "minecraft:mob_attack" | "minecraft:mob_attack_no_aggro"
        )
        && (RETURN[0] - 1.5..RETURN[0] + 1.5).contains(&x)
        && (RETURN[2] - 1.5..RETURN[2] + 1.5).contains(&z)
        && (RETURN[1]..RETURN[1] + 2.).contains(&y)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn harbor_scope() {
        assert!(sheltered("minecraft:player"));
        assert!(sheltered("minecraft:villager"));
        assert!(!sheltered("minecraft:iron_golem"));
        assert!(!sheltered("minecraft:zombie"));
        for kind in [
            "minecraft:spider",
            "minecraft:skeleton",
            "minecraft:creeper",
        ] {
            assert!(hostile(kind));
        }
        for kind in ["minecraft:villager", "minecraft:player", "minecraft:cat"] {
            assert!(!hostile(kind));
        }
        assert!(harbor_hit("minecraft:arrow"));
        assert!(harbor_hit("minecraft:mob_attack"));
        assert!(!harbor_hit("minecraft:fall"));
    }
    #[test]
    fn scope() {
        let hit = |p| protects("minecraft:player", "minecraft:mob_attack", p);
        assert!(hit(RETURN));
        assert!(hit([11., 63., 75.]));
        assert!(hit([13.99, 64.99, 77.99]));
        for p in [
            [14., 63., 76.],
            [12., 63., 78.],
            [12., 62.9, 76.],
            [12., 65., 76.],
            [f64::NAN, 63., 76.],
        ] {
            assert!(!hit(p));
        }
        for cause in [
            "minecraft:player_attack",
            "minecraft:fall",
            "minecraft:lava",
            "minecraft:arrow",
        ] {
            assert!(!protects("minecraft:player", cause, RETURN));
        }
        assert!(!protects(
            "minecraft:zombie",
            "minecraft:mob_attack",
            RETURN
        ));
    }
}
