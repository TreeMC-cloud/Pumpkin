//! Block coordinates of the five inner hanging lanterns, in clockwise order.
pub(crate) const LIGHTS: [(i32, i32, &str); 5] = [
    (3, -8, "小渡亭东南角"),
    (8, -3, "公告亭西南角"),
    (8, 3, "驿站西北角"),
    (-8, 3, "钱庄东北角"),
    (-8, -3, "码头东南角"),
];

pub(crate) fn advance(step: u8, [x, y, z]: [f64; 3]) -> bool {
    let Some(&(bx, bz, _)) = LIGHTS.get(usize::from(step)) else {
        return false;
    };
    (y + 59.).abs() <= 0.25
        && (x - f64::from(bx) - 0.5).abs() <= 0.75
        && (z - f64::from(bz) - 0.5).abs() <= 0.75
}

// Leave the regular visitor bar in place before the first stop and after the story.
pub(crate) fn active_bar(step: u8) -> Option<(i32, String)> {
    if step == 0 {
        return None;
    }
    let &(x, z, name) = LIGHTS.get(usize::from(step))?;
    Some((
        i32::from(step),
        format!("雾港巡灯 {step}/5 · {name} ({x}, {z}) · /lantern"),
    ))
}

pub(crate) fn hint(step: u8) -> String {
    if step == 5 {
        return "【雾港巡灯 5/5】五盏灯连成了归航的路。雾里传来两声短笛，小渡接住最后一班船抛来的缆绳。再用 /lantern 可重读结局。".into();
    }
    match LIGHTS.get(usize::from(step)) {
        Some((x, z, name)) => format!(
            "【雾港巡灯 {step}/5】下一盏在{name}（X {x}，Z {z}）。站在灯下输入 /lantern，或点公告栏的活动。"
        ),
        None => "巡灯记录异常，请联系管理员。".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bar_tracks_the_next_light_only_during_the_walk() {
        for step in [0, 5, 6, 255] {
            assert_eq!(active_bar(step), None);
        }
        for step in 1..=4 {
            let (value, line) = active_bar(step).unwrap();
            let (x, z, name) = LIGHTS[usize::from(step)];
            assert_eq!(value, i32::from(step));
            assert!(line.contains(&format!("{name} ({x}, {z})")));
            assert!(line.contains("/lantern"));
        }
    }
    #[test]
    fn ordered_route_and_replay() {
        for (i, &(x, z, _)) in LIGHTS.iter().enumerate() {
            let pos = [f64::from(x) + 0.5, -59., f64::from(z) + 0.5];
            for step in 0..=5 {
                assert_eq!(advance(step, pos), usize::from(step) == i);
            }
            assert!(hint(i as u8).contains("/lantern"));
        }
        assert!(hint(5).contains("5/5"));
        assert!(!advance(255, [3.5, -59., -7.5]));
    }
    #[test]
    fn rejects_wrong_height_and_invalid_coordinates() {
        assert!(!advance(0, [3.5, -58., -7.5]));
        assert!(!advance(0, [f64::NAN, -59., -7.5]));
        assert!(!advance(0, [0.5, -59., 0.5]));
    }
}
