use super::{Action, Button, Icon, Page, command, form, page, show};
use crate::{
    chat_style, persistence,
    title_shop::{self, Action as Choice},
};
use mod_api::{PlayerRef, ServerHost, Text};

pub(super) fn hint(action: Choice) -> &'static str {
    match action {
        Choice::Review(_) => "查看价格和余额，暂不扣款",
        Choice::Buy(_) => "确认后扣款并佩戴，永久绑定本角色",
        Choice::Wear(_) => "免费切换已购称号",
        Choice::Reset => "卸下商店称号，保留购买记录",
    }
}

fn button(label: String, action: Choice) -> Button {
    Button {
        label,
        icon: Icon::Shop,
        action: Action::Shop(action),
    }
}

pub(super) fn catalog(host: &dyn ServerHost, player: PlayerRef) -> Page {
    let id = player.uuid();
    persistence::read(host, |s| {
        let mut buttons = Vec::new();
        for offer in title_shop::OFFERS {
            let title = offer.title;
            if s.worn_title(id) == Some(title) {
                buttons.push(Button {
                    label: format!("已佩戴 · {title}"),
                    icon: Icon::Player,
                    action: Action::ReadOnly,
                });
            } else if s.owns_title(id, offer.key) {
                buttons.push(button(format!("免费佩戴 · {title}"), Choice::Wear(offer)));
            } else {
                buttons.push(button(
                    format!("{title} · {} 金币", offer.price),
                    Choice::Review(offer),
                ));
            }
        }
        if s.worn_title(id).is_some() {
            buttons.push(button("卸下商店称号".into(), Choice::Reset));
        }
        buttons.push(command(
            &format!("每日签到 · +{} 金币", crate::daily::REWARD),
            "/daily",
        ));
        page(
            &format!("渡口商店 · 余额 {} 金币", s.balance(id)),
            "称号永久绑定，聊天和头顶同步显示，已购可免费切换。",
            buttons,
        )
    })
    .unwrap_or_else(|_| page("渡口商店 · 暂不可用", "存档读取失败，未扣款。", vec![]))
}

fn apply(host: &dyn ServerHost, player: PlayerRef, choice: Choice) -> Result<String, String> {
    let id = player.uuid();
    if !matches!(choice, Choice::Reset) {
        chat_style::ensure_loaded(host)?;
        let name = player.name(host).ok_or("玩家信息不可用。")?;
        if !chat_style::get(&name).title.is_empty() {
            return Err("当前有管理员设置的称号，无法替换，未扣款。".into());
        }
    }
    persistence::change(host, |s| match choice {
        Choice::Buy(o) => {
            let remaining = title_shop::debit(o, s.owns_title(id, o.key), s.balance(id))?;
            s.balances.insert(id, remaining);
            s.bought_titles.entry(id).or_default().insert(o.key.into());
            s.worn_titles.insert(id, o.key.into());
            Ok(format!(
                "已购买并佩戴「{}」，扣除 {} 金币，余额 {remaining} 金币。",
                o.title, o.price
            ))
        }
        Choice::Wear(o) if s.owns_title(id, o.key) => {
            s.worn_titles.insert(id, o.key.into());
            Ok(format!("已免费佩戴「{}」。", o.title))
        }
        Choice::Reset => {
            s.worn_titles.remove(&id);
            Ok("已卸下商店称号，已购称号可随时重新佩戴。".into())
        }
        _ => Err("选择已失效，请重新打开商店。".into()),
    })
}

pub(super) fn click(host: &mut dyn ServerHost, player: PlayerRef, choice: Choice) {
    if let Choice::Review(o) = choice {
        let mut confirm = form(
            &format!("购买「{}」？", o.title),
            "确认后立即佩戴，聊天和头顶同步显示。",
            vec![command("取消并返回商店", "/menu shop")],
        );
        // Never put confirmation under a catalog item (slots 0..=2).
        confirm.buttons.resize_with(6, || None);
        confirm.buttons.push(Some(button(
            format!("确认购买 · {} 金币", o.price),
            Choice::Buy(o),
        )));
        show(host, player, confirm, "shop_confirm");
        return;
    }
    host.close_menu(player.uuid());
    let message = apply(host, player, choice).unwrap_or_else(|e| e);
    let _ = player.tell(host, Text::literal(message));
}
