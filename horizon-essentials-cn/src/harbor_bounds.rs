//! The plaza spans block indices -15..=15. Use block centers on both sides.
pub(crate) const GATE: [f64; 3] = [0.5, -59., 0.5];
const RADIUS: f64 = 15.;

fn inside([x, y, z]: [f64; 3]) -> bool {
    (x - GATE[0]).abs() <= RADIUS && (z - GATE[2]).abs() <= RADIUS && y >= GATE[1]
}

pub(crate) fn leaving(from: [f64; 3], to: [f64; 3]) -> bool {
    // A player saved outside the corrected boundary can still walk back in.
    inside(from) && !inside(to)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_wall_centers_are_reachable_but_not_crossable() {
        for axis in [0, 2] {
            for (edge, beyond) in [(-14.5, -14.68), (15.5, 15.68)] {
                let mut wall = [0.5, -57., 0.5];
                wall[axis] = edge;
                let mut outside = wall;
                outside[axis] = beyond;
                assert!(!leaving(GATE, wall));
                assert!(leaving(wall, outside));
                assert!(!leaving(outside, wall));
                assert!(!leaving(wall, GATE));
            }
        }
    }

    #[test]
    fn corners_and_ground() {
        for x in [-14.5, 15.5] {
            for z in [-14.5, 15.5] {
                assert!(!leaving(GATE, [x, -59., z]));
                assert!(leaving(GATE, [x, -59.01, z]));
            }
        }
    }
}
