pub(crate) const REWARD: i64 = 5;

pub(crate) fn claim(
    now_ms: Option<i64>,
    last_day: Option<i64>,
    balance: i64,
) -> Result<(i64, i64), &'static str> {
    let day = now_ms
        .filter(|ms| *ms > 0)
        .and_then(|ms| ms.checked_add(8 * 3_600_000))
        .ok_or("服务器时间不可用，请稍后再试。")?
        / 86_400_000;
    if last_day == Some(day) {
        return Err("今天已签到，北京时间明天零点后再来吧。");
    }
    if last_day.is_some_and(|last| last > day) {
        return Err("服务器时间早于上次签到，请稍后再试。");
    }
    let next = balance
        .checked_add(REWARD)
        .ok_or("余额已达上限，未签到。")?;
    Ok((day, next))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn midnight_in_beijing() {
        let (day, coins) = claim(Some(57_599_999), None, 100).unwrap();
        assert_eq!((day, coins), (0, 105));
        assert_eq!(claim(Some(57_600_000), Some(day), coins), Ok((1, 110)));
        assert!(claim(Some(86_400_000), Some(1), 110).is_err());
        assert_eq!(claim(Some(864_000_000), Some(1), 110), Ok((10, 115)));
    }

    #[test]
    fn reject_bad_clock_and_full_wallet() {
        for time in [None, Some(-1), Some(0), Some(i64::MAX)] {
            assert!(claim(time, None, 100).is_err());
        }
        assert!(claim(Some(57_599_999), Some(1), 110).is_err());
        assert!(claim(Some(57_600_000), None, i64::MAX).is_err());
    }
}
