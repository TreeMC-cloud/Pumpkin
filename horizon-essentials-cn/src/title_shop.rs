//! Stable ownership keys are independent of the display order and translated labels.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Offer {
    pub key: &'static str,
    pub title: &'static str,
    pub price: i64,
}

pub(crate) const OFFERS: [Offer; 3] = [
    Offer {
        key: "shell",
        title: "拾贝人",
        price: 25,
    },
    Offer {
        key: "tide",
        title: "听潮客",
        price: 45,
    },
    Offer {
        key: "beacon",
        title: "守灯人",
        price: 70,
    },
];

#[derive(Clone, Copy)]
pub(crate) enum Action {
    Review(Offer),
    Buy(Offer),
    Wear(Offer),
    Reset,
}

pub(crate) fn label(key: &str) -> Option<&'static str> {
    OFFERS.iter().find(|o| o.key == key).map(|o| o.title)
}

// Recheck the quote, ownership and current funds inside the same save transaction.
pub(crate) fn debit(offer: Offer, owned: bool, balance: i64) -> Result<i64, String> {
    if !OFFERS
        .iter()
        .any(|o| o.key == offer.key && o.price == offer.price && o.title == offer.title)
    {
        return Err("商品已变更，请重新打开商店。".into());
    }
    if owned {
        return Err("已有该称号，无需重复购买。".into());
    }
    if balance < offer.price {
        return Err(format!(
            "余额不足，需要 {} 金币，当前有 {balance} 金币。",
            offer.price
        ));
    }
    Ok(balance - offer.price)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_prices_only() {
        for o in OFFERS {
            assert!(o.price > 0);
            assert_eq!(label(o.key), Some(o.title));
            assert_eq!(OFFERS.iter().filter(|p| p.key == o.key).count(), 1);
            assert!(debit(Offer { price: 0, ..o }, false, 100).is_err());
            assert!(debit(Offer { key: "admin", ..o }, false, 100).is_err());
        }
        assert_eq!(label("admin"), None);
    }

    #[test]
    fn exact_balance_repeat_and_low_funds() {
        for o in OFFERS {
            assert_eq!(debit(o, false, o.price), Ok(0));
            assert_eq!(debit(o, false, 100), Ok(100 - o.price));
            assert!(debit(o, true, 100).is_err());
            assert!(debit(o, false, o.price - 1).is_err());
            assert!(debit(o, false, i64::MIN).is_err());
        }
    }
}
