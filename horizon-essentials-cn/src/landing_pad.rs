//! Conservative player entry pad inspection: only exact, known full blocks and literal air.
//! Never force a chunk into memory. Do not sample the callback player's world instead of the target.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Cell {
    Air,
    SafeFloor,
    Other,
}
pub(super) fn classify(state: &str) -> Cell {
    // A block carrying nonempty state properties is not an audited full floor.
    let state = state.strip_suffix("[]").unwrap_or(state);
    if matches!(state, "minecraft:air" | "minecraft:cave_air") {
        return Cell::Air;
    }
    if matches!(
        state,
        "minecraft:stone"
            | "minecraft:cobblestone"
            | "minecraft:stone_bricks"
            | "minecraft:andesite"
            | "minecraft:polished_andesite"
            | "minecraft:bricks"
            | "minecraft:deepslate_bricks"
            | "minecraft:smooth_stone"
            | "minecraft:oak_planks"
            | "minecraft:spruce_planks"
            | "minecraft:dark_oak_planks"
            | "minecraft:grass_block[snowy=false]"
            | "minecraft:dirt"
    ) {
        return Cell::SafeFloor;
    }
    Cell::Other
}
pub(super) fn accepts(pos: [f64; 3], mut read: impl FnMut([i32; 3]) -> Option<Cell>) -> bool {
    let [x, y, z] = pos;
    // Do not round a floating OP to a fabricated Y. Land only on a full, stable floor at foot height.
    if !pos.iter().all(|v| v.is_finite())
        || x.abs() >= 29_999_999.0
        || z.abs() >= 29_999_999.0
        || !(-2031.0..=2030.0).contains(&y)
        || y.fract() != 0.0
    {
        return false;
    }
    let (x, y, z) = (x.floor() as i32, y as i32, z.floor() as i32);
    // An adjacent hole, fence or lava strip fails even when the centre block alone looks safe.
    for dx in -1..=1 {
        for dz in -1..=1 {
            if read([x + dx, y - 1, z + dz]) != Some(Cell::SafeFloor)
                || read([x + dx, y, z + dz]) != Some(Cell::Air)
                || read([x + dx, y + 1, z + dz]) != Some(Cell::Air)
            {
                return false;
            }
        }
    }
    true
}
#[cfg(test)]
mod tests {
    use super::*;
    fn flat(p: [i32; 3]) -> Option<Cell> {
        Some(if p[1] == 63 {
            Cell::SafeFloor
        } else {
            Cell::Air
        })
    }
    #[test]
    fn pad_passes_only_with_all_27_reads() {
        let mut n = 0;
        assert!(accepts([15.9, 64., -0.1], |p| {
            n += 1;
            flat(p)
        }));
        assert_eq!(n, 27);
    }
    #[test]
    fn missing_from_neighbor_chunk_rejects_not_air() {
        assert!(!accepts([15.9, 64., 0.5], |p| if p[0] >= 16 {
            None
        } else {
            flat(p)
        }));
    }
    #[test]
    fn head_foot_and_neighbor_hazard_rejected() {
        for bad in [[0, 65, 0], [0, 64, 0], [1, 63, 1]] {
            assert!(!accepts([0.5, 64., 0.5], |p| if p == bad {
                Some(Cell::Other)
            } else {
                flat(p)
            }));
        }
    }
    #[test]
    fn floor_and_altitude() {
        for y in [63.8, f64::INFINITY, f64::NAN, -2032., 2031.] {
            assert!(!accepts([0.5, y, 0.5], |_| panic!(
                "invalid coordinate must not fetch a block"
            )));
        }
    }
    #[test]
    fn hazardous_unknown_states_denied() {
        for id in [
            "minecraft:lava",
            "minecraft:fire",
            "minecraft:magma_block",
            "minecraft:powder_snow",
            "minecraft:water",
            "minecraft:scaffolding",
            "minecraft:oak_slab[type=bottom]",
            "other:stone",
            "minecraft:moving_piston",
            "minecraft:void_air",
        ] {
            assert_eq!(classify(id), Cell::Other);
        }
    }
    #[test]
    fn negative_edge_must_check_other_chunk() {
        let mut seen = false;
        assert!(accepts([-0.01, 64., 0.5], |p| {
            if p[0] == -2 {
                seen = true;
            }
            flat(p)
        }));
        assert!(seen);
    }
    #[test]
    fn accepted_floor_ids_and_air() {
        assert_eq!(classify("minecraft:stone_bricks"), Cell::SafeFloor);
        assert_eq!(classify("minecraft:cave_air[]"), Cell::Air);
        assert_eq!(classify("minecraft:oak_planks[bogus=true]"), Cell::Other);
    }
}
pub(super) fn within_border(pos: [f64; 3], [min_x, min_z, max_x, max_z]: [f64; 4]) -> bool {
    if ![min_x, min_z, max_x, max_z, pos[0], pos[2]]
        .iter()
        .all(|v| v.is_finite())
    {
        return false;
    }
    let (x, z) = (pos[0].floor(), pos[2].floor());
    x - 1.0 >= min_x && z - 1.0 >= min_z && x + 2.0 <= max_x && z + 2.0 <= max_z
}
#[test]
fn pad_not_just_center_must_be_in_world_border() {
    assert!(!within_border([0.5, 64., 0.5], [-0.5, -3., 3., 3.]));
    assert!(within_border([0.5, 64., 0.5], [-4., -3., 3., 3.]));
    assert!(!within_border([0.5, 64., 0.5], [f64::NAN, -3., 3., 3.]));
}
