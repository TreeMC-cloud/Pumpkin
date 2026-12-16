# 精致生存服 · 可选右侧信息栏

这是独立于称号 UI 的候选分支。它复用现有的 Horizon Sidebar 和 `/sb`，不增加记分板系统、不修改玩家持久化结构，不改服务端引擎、传送落点、资源包或默认生产配置。默认继续显示原版六行模板；仅明确配置才启用新样式。两种样式均使用每玩家每更新周期的一次值快照。

## 可选示例

在这批候选完成 SDK CI、独立复核并部署之后，备份生产的 `horizon_server/server/config/horizon_essentials_cn/menu.conf`。保留现有键，以下为可追加的示例，不包含自动生效的生产更改：

```ini
sidebar_custom=true
sidebar_title=旅行者手册 · 生存
sidebar_line=玩家 | %player_name%
sidebar_line=在线 | %server_online%/%server_max_players%
sidebar_line=金币 | %eco_balance% 币
sidebar_line=延迟 | %player_ping% ms
sidebar_line=快捷 | /menu
```

- `sidebar_title`最多 48 个字符；`sidebar_line` 可以重复，最多 15 行、每行最多 100 个输入字符。无竖线时只有左值；一个竖线把标签与右值分开。右列为原版 Sidebar 的可选固定数字位置，不是手工补空格。
- 支持 `%player_name%`、`%player_ping%`、`%player_x%`、`%player_y%`、`%player_z%`、`%server_online%`、`%server_max_players%`、`%eco_balance%` 及旧兼容名 `%vault_balance%`；最后一项是本插件金币，不代表安装了 Vault。普通百分号写 `%%`。未知变量、缺半个百分号、非法控制字符或无法完整启用的配置会被拒绝，保留之前的活动配置。
- 左列雾白，右列浅薄荷，标题为金色粗体，采用原版 Text 样式；不需要下载材质包。它只显示文字，不运行字段里出现的指令。
- 改为 `sidebar_custom=false` 会回到之前固定模板，不会把玩家原先已隐藏的侧边栏打开。移除所有上述键同样回到固定模板。如果降级到不支持本批配置的旧插件，先恢复旧菜单配置或删掉所有 `sidebar_*` 键再热重载。

## 上线验收

1. 通过锁定官方 SDK 的 CI。先装候选但不添加配置，老玩家和新账号仍看到原来六行；用 `/sb` 验证隐藏与持久化未变。
2. 使用既有 `horizon_server/reload-essentials-menu.ps1`，确认日志显示应用；侧边栏随下一次正常刷新变化，panel-v10 URL/SHA-1 不变，客户端没有重新弹素材包邀请。
3. 用两位配置不同余额的 Java 26.3 玩家核验右侧值不会串人；测一次没有材质包、长 ID、中文与手机 GUI 大缩放，确认列宽不过长、不遮主要生存视野。
4. 加一个错误变量，热重载必须报对应行而不切换；删掉错误后复验。把开关设成 false 检查旧样式恢复，再验证一个原本隐藏的账户不亮。
5. Bossbar 和新手导航不属于本提交；不改变任何可见信息或玩家资料，除非管理员主动启用上述定制样式。
