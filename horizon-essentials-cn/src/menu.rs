use mod_api::{Compound, PlayerRef, ServerHost, Tag, Text};

fn s(value: &str) -> Tag {
    Tag::String(value.into())
}

fn button(label: &str, kind: &str, field: &str, value: &str) -> Tag {
    Tag::compound([
        ("label", s(label)),
        ("width", Tag::Int(280)),
        (
            "action",
            Tag::compound([("type", s(kind)), (field, s(value))]),
        ),
    ])
}

fn command(label: &str, line: &str) -> Tag {
    button(label, "minecraft:run_command", "command", line)
}

fn submit(label: &str, template: &str) -> Tag {
    button(label, "minecraft:dynamic/run_command", "template", template)
}

fn input(key: &str, label: &str, max_length: i32) -> Tag {
    Tag::compound([
        ("type", s("minecraft:text")),
        ("key", s(key)),
        ("label", s(label)),
        ("width", Tag::Int(280)),
        ("max_length", Tag::Int(max_length)),
    ])
}

fn form(
    title: &str,
    description: &str,
    fields: &[(&str, &str, i32)],
    actions: Vec<Tag>,
) -> Compound {
    let mut dialog = Compound::from([
        ("type".into(), s("minecraft:multi_action")),
        ("title".into(), s(title)),
        ("columns".into(), Tag::Int(1)),
        ("can_close_with_escape".into(), Tag::Byte(1)),
        ("pause".into(), Tag::Byte(0)),
        ("after_action".into(), s("close")),
        (
            "body".into(),
            Tag::compound([
                ("type", s("minecraft:plain_message")),
                ("contents", s(description)),
                ("width", Tag::Int(280)),
            ]),
        ),
        ("actions".into(), Tag::List(actions)),
    ]);
    if !fields.is_empty() {
        dialog.insert(
            "inputs".into(),
            Tag::List(
                fields
                    .iter()
                    .map(|&(key, label, len)| input(key, label, len))
                    .collect(),
            ),
        );
    }
    dialog
}

fn page(title: &str, description: &str, mut actions: Vec<Tag>) -> Compound {
    actions.push(command("返回主菜单", "/menu"));
    form(title, description, &[], actions)
}

fn entry(
    title: &str,
    description: &str,
    fields: &[(&str, &str, i32)],
    action: Tag,
    back: &str,
) -> Compound {
    form(
        title,
        description,
        fields,
        vec![action, command("返回上一级", back)],
    )
}

pub(crate) fn open(host: &mut dyn ServerHost, player: PlayerRef, key: &str) {
    let admin = player
        .permission_level(host)
        .is_some_and(|level| level >= 2);
    let target = ("target", "在线玩家名称", 16);
    let amount = ("amount", "金额（整数）", 10);
    let name = ("name", "家的名称（一个词）", 32);
    let dialog = match key {
        "main" => {
            let mut actions = vec![
                command("回到主城", "/spawn"),
                command("我的家", "/menu homes"),
                command("玩家传送", "/menu teleport"),
                command("金币与转账", "/menu economy"),
                command("服务器与设置", "/menu info"),
            ];
            if admin {
                actions.push(command("管理工具", "/menu admin"));
            }
            form(
                "Horizon 服务菜单",
                "点击一项即可使用。按返回键关闭菜单。",
                &[],
                actions,
            )
        }
        "homes" => page(
            "我的家",
            "默认家与命名家可以分别保存。",
            vec![
                command("回到默认家", "/home"),
                command("在当前位置设置默认家", "/sethome"),
                command("前往命名家", "/menu home_go"),
                command("设置命名家", "/menu home_set"),
                command("删除一个家", "/menu home_remove"),
            ],
        ),
        "home_go" => entry(
            "前往命名家",
            "请输入之前保存的名字。",
            &[name],
            submit("确认传送", "/home $(name)"),
            "/menu homes",
        ),
        "home_set" => entry(
            "设置命名家",
            "将当前位置保存为这个名字。",
            &[name],
            submit("确认保存", "/sethome $(name)"),
            "/menu homes",
        ),
        "home_remove" => entry(
            "删除一个家",
            "删除后无法恢复。默认家的名字是 default。",
            &[name],
            submit("确认删除", "/delhome $(name)"),
            "/menu homes",
        ),
        "teleport" => page(
            "玩家传送",
            "传送请求需要对方同意。",
            vec![
                command("发起传送请求", "/menu tpa"),
                command("接受收到的请求", "/tpaccept"),
                command("拒绝收到的请求", "/tpdeny"),
            ],
        ),
        "tpa" => entry(
            "发起传送请求",
            "输入想前往的在线玩家。",
            &[target],
            submit("发送请求", "/tpa $(target)"),
            "/menu teleport",
        ),
        "economy" => page(
            "金币与转账",
            "查询自己的余额，或向在线玩家转账。",
            vec![
                command("查看金币余额", "/bal"),
                command("向玩家转账", "/menu pay"),
            ],
        ),
        "pay" => entry(
            "向玩家转账",
            "确认玩家和金额后再提交。",
            &[target, amount],
            submit("确认转账", "/pay $(target) $(amount)"),
            "/menu economy",
        ),
        "info" => page(
            "服务器与设置",
            "查看服务器信息，或调整个人显示。",
            vec![
                command("服务器与在线信息", "/serverinfo"),
                command("查看当前延迟", "/ping"),
                command("开启或关闭侧栏", "/sb"),
                command("中文指令帮助", "/help_cn"),
                command(
                    "预览个人变量",
                    "/papi %player_name% | %eco_balance% | %player_ping%ms",
                ),
            ],
        ),
        "admin" if admin => page(
            "管理工具",
            "此页操作需要管理员权限。",
            vec![
                command("将这里设为主城", "/menu spawn_set"),
                command("增加玩家金币", "/menu eco_give"),
                command("扣减玩家金币", "/menu eco_take"),
                command("设定玩家余额", "/menu eco_set"),
            ],
        ),
        "spawn_set" if admin => entry(
            "设置主城",
            "主城会改为你当前站立的位置。",
            &[],
            command("确认设置主城", "/setspawn"),
            "/menu admin",
        ),
        "eco_give" if admin => entry(
            "增加玩家金币",
            "输入在线玩家与金额。",
            &[target, amount],
            submit("确认增加", "/eco give $(target) $(amount)"),
            "/menu admin",
        ),
        "eco_take" if admin => entry(
            "扣减玩家金币",
            "输入在线玩家与金额。",
            &[target, amount],
            submit("确认扣减", "/eco take $(target) $(amount)"),
            "/menu admin",
        ),
        "eco_set" if admin => entry(
            "设定玩家余额",
            "此操作会替换该玩家的当前余额。",
            &[target, amount],
            submit("确认设定", "/eco set $(target) $(amount)"),
            "/menu admin",
        ),
        _ => {
            let _ = player.tell(
                host,
                Text::literal("这个菜单不存在，或你没有使用权限。输入 /menu 返回。"),
            );
            return;
        }
    };

    if !player.show_dialog(host, &dialog) {
        let _ = player.tell(
            host,
            Text::literal("菜单暂时打不开。输入 /help_cn 仍可使用基础指令。"),
        );
    }
}
