# Sidebar 字形试验（独立离线候选）

基点：线上合并源码 `fecc7f7b04d5ad0e2f6d91a55984926f9f088e1e`，锁定 Horizon 官方 SDK `7ec3f5b46c2cd06bff377e8080bffef3e7edff19`。没有修改线上原 v10/Readable ZIP、生产配置、世界、FRPC 或已上线功能。这里不提供也不承诺原版客户端整块记分板背景替换。

## 能做与做不到

锁定 SDK 的 `crates/horizon-mod-vocab/src/entity/types.rs` 中 `Sidebar.title`、`SidebarLine.text` 与右侧可选值均是 SDK 自带的 `Text`；`src/host/players.rs` 的 `player_set_sidebar` 接收这些结构；`src/text/mod.rs` 的 `TextStyle.font` 可指定客户端加载的字体标识。候选只是给这些文本添加独立字体的少量行内字形，同时保留全部普通标签与原右值。要确认原版 Java/iPhone 看到的像素，仍须在加载该资源包后的真实客户端做画面验收；本分支的纯逻辑测试和受控包状态不等于已通过真实画面。没有可从此 API 设置任意 Sidebar 绘制矩形背景的字段。

## 定制纹理与配置

仅当审核批准后，才把美术 overlay 的 `assets/horizon_sidebar/font/ui.json` 和图集合入经验证的材质包。新命名空间字体 `horizon_sidebar:ui` 独立于 `horizon_menu` 的标题/传送/底栏等原字形。新图标可以在对应字形槽重绘，不改角色语义或点击动作：

| 字形 | 用途 | 保留的原生文字 |
| --- | --- | --- |
| U+E400 | 独立题签徽记 | 保留配置标题 |
| U+E401 | 细分隔；占一行 | 纯文字回退时没有装饰空行 |
| U+E402 | 在线双人图标 | 保留「在线」及右值 |
| U+E403 | 金币图标 | 保留「金币」及右值 |
| U+E404 | 延迟图标 | 保留「延迟」及毫秒值 |
| U+E405 | 快捷九宫格图标 | 保留「快捷」及原文字 |

示例仅用于后续受控验收，**不要**把占位 SHA 或此次旧 SHA 塞进生产：

```ini
# 在已通过的 sidebar_custom=true 及原四行之后追加
sidebar_art_sha1=<实际包含上述字体的已核准公开 ZIP SHA-1>
sidebar_badge=true
sidebar_separator=true
sidebar_icon_1=online
sidebar_icon_2=gold
sidebar_icon_3=ping
sidebar_icon_4=shortcut
```

- 全部装饰是默认关闭。开关或图标一旦启用，必须有 40 位精确 SHA-1；行图标编号要求对应已有行。总行数含分隔严格不超过 15。纯文字模板另拒绝直接塞入私用区字符，避免绕过材质包门槛。
- 对每一个旁观者单独判断：只有当前配置中该 ZIP 已经收到 APPLIED/成功状态且 SHA 完全匹配才发送新字形。接受、下载、有新邀请、拒绝、失败、断线重连和旧包均保留原文字。已有 `/sb` 开关、玩家隐藏状态、命令和余额不变。
- 暂不放到生产或独立试验服。先评审本分支并以项目锁定的官方 CI 构建，另核对 overlay 的 SHA 和条目；之后如单独授权，使用现有一次热重载方案。同一时间两位客户端（应用/拒绝）确认 UI 行名、右值、缩放、换包与重连；Chrome/PNG 离线预览不能代替 iPhone 画面。旧菜单/Sidebar 不因本实验扩大默认宽度。
