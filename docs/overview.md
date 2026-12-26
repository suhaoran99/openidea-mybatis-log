# MyBatis Log

把 MyBatis 控制台里的 `Preparing:` / `Parameters:` 日志还原成可执行的 SQL，在底部工具窗里实时查看并复制。

运行或调试 MyBatis 应用时，MyBatis Log 自动读取 Run/Debug 控制台输出，按参数顺序替换 `?`，把每条语句展示成可以直接复制执行的 SQL。

## 能做什么

- **自动捕获**：运行 / 调试 MyBatis 应用时自动读取控制台，实时还原 SQL
- **参数还原**：按 `Parameters:` 顺序替换 `?`；`String` / `Date` 等类型自动加单引号，并转义 `'`
- **SQL 卡片**：带彩色动词徽章（SELECT / INSERT / UPDATE / DELETE …）与 Mapper 前缀，一键复制
- **右键菜单**：复制 SQL / 复制原始 SQL / 复制前缀与 SQL / 删除此条；列表空白处和空态也有粘贴、清空全部、刷新等操作
- **搜索与美化**：按 SQL、表名或 Mapper 过滤；「美化」按关键字断行缩进
- **手动降级路径**：控制台输出未授权或历史日志已滚掉时，可以「粘贴剪贴板」或「粘贴文本…」手动解析
- **外观设置**：可自定义 SELECT / INSERT / UPDATE / DELETE / 其他语句的语法高亮颜色
- **持久化**：还原结果保存在插件 storage 中，重开 IDE 还在；工具窗徽章显示当前条数

## 怎么用

1. 确认应用运行时控制台会输出 `Preparing:` 与 `Parameters:`（MyBatis 默认 DEBUG 日志级别已包含）
2. 运行 / 调试 MyBatis 应用，打开 **Tools › MyBatis Log: 打开日志还原**（也可以在命令面板里执行）
3. 底部 **MyBatis Log** 工具窗实时出现还原后的 SQL；点卡片上的「复制」即可整条复制
4. 也可以按 `⌘⌥L`（macOS）/ `Ctrl+Alt+L`（Windows / Linux）从剪贴板解析

| 命令 | 快捷键 |
| --- | --- |
| `MyBatis Log: 从剪贴板解析日志` | macOS `Meta+Alt+L`（`⌘⌥L`）；Windows / Linux `Ctrl+Alt+L` |

其他命令：`MyBatis Log: 打开日志还原`、`MyBatis Log: 清空`；快捷键可在 **Settings › Keymap** 修改。

## 设置

在 **Settings › Plugins › MyBatis Log** 可配置：

- `formatSql`：是否默认美化 SQL，默认开启
- `ignoreKeywords`：在等待中的 `Preparing:` 日志命中该词时不生成条目
- `maxEntries`：保留的最大条数，默认 300
- `selectColor` / `insertColor` / `updateColor` / `deleteColor` / `otherColor`：设置 SQL 正文与动词徽章的颜色，支持取色器或 `#RRGGBB`

## 权限与隐私

- 必需：`storage`（保存还原的 SQL）
- 可选：`run.output`（读取 Run/Debug 控制台 stdout/stderr）、`clipboard`（复制）、`clipboard.read`（读取剪贴板）、`events`（设置变更即时刷新界面）

`run.output` 被拒绝时插件仍可使用，只是没有实时捕获，需要手动粘贴日志。所有解析的 SQL 只保存在本机插件 storage 中；插件不声明网络权限，也不会执行 SQL。

## 说明

- 只解析控制台中的 MyBatis `Preparing:` / `Parameters:` 日志；日志级别未打开或日志被控制台滚动丢失时无法还原该条，请改用手动粘贴
- `Parameters:` 还没出现时，对应条目会等待；命中 `ignoreKeywords` 的 `Preparing:` 会被丢弃
- 还原结果是日志的可读 SQL，不会代替数据库执行权限或校验
- 需要 OpenIDEA 插件 API `^1.21`
