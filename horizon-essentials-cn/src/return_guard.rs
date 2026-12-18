//! Only the three-by-three landing surface, not the surrounding survival area.
pub(crate) const RETURN: [f64; 3] = [12.5, 63., 76.5];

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
