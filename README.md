# MyBatis Log for OpenIDEA

参照 JetBrains 的 **MyBatis Log Free** 插件：把 MyBatis 运行时打到控制台里的
`Preparing: ...` / `Parameters: ...` 日志还原成可直接执行的 SQL，显示在底部工具窗里。

## 功能

- 运行/调试 MyBatis 应用时自动捕获 `run-output`，一边跑一边还原 SQL
- `?` 占位符按 `Parameters:` 顺序替换；`String` / `Date` 等类型自动加单引号并转义 `'`
- 每条 SQL 带彩色动词徽章（SELECT / INSERT / UPDATE / DELETE …）与 Mapper 前缀，一键复制
- 列表卡片支持**右键菜单**：复制 SQL / 复制原始 SQL / 复制前缀与 SQL / 删除此条；空白处或空态右键也有通用菜单（粘贴剪贴板 / 粘贴文本… / 清空全部 / 刷新）。键盘选中卡片后按 `Menu` 键或 `Shift+F10` 也能打开
- 搜索框按 SQL / 表名 / Mapper 过滤；「美化」按关键字断行缩进
- 降级路径：控制台输出未授权（或历史日志已滚掉）时，可「粘贴剪贴板」或「粘贴文本…」手动解析
- 设置：`formatSql`（默认美化）、`ignoreKeywords`（命中即丢弃等待中的 Preparing）、`maxEntries`（保留条数上限，默认 300）
- 配色可自定义（Settings › Plugins › MyBatis Log）：`selectColor` 绿 `#7ee787`、`insertColor` 蓝 `#79c0ff`、`updateColor` 琥珀 `#e3b341`、`deleteColor` 红 `#f85149`、`otherColor`（REPLACE/MERGE/其它）紫 `#a371f7`；控制**语句正文（SQL 文本）的字体颜色**（动词徽章同色）。每项是 `presentation: "color"` 的取色器，点色块选颜色或填 `#RRGGBB`
- 状态持久化在插件 storage，重开 IDE 还在；工具窗徽章显示当前条数（>99 显示 `99+`）

## 安装 / 开发

```bash
export CARGO_HOME=/Users/suhaoran/projects/.cargo-home PATH=~/.cargo/bin:$PATH

cargo test                      # 26 个单元测试
openidea-plugin build           # 编译 wasm 并校验清单 → dist/plugin.wasm
openidea-plugin link .          # 链接进 IDE：Settings › Plugins 打开即加载
openidea-plugin pack            # 打包 → suhaoran.mybatis-log-0.1.1.oiplugin
```

`link` 之后在 OpenIDEA 的 **Settings › Plugins** 打开一次即可加载；改动代码后重新
`openidea-plugin build`，再在插件页重载。

### 权限

| 能力            | 类型     | 用途                                   |
| --------------- | -------- | -------------------------------------- |
| `storage`       | required | 保存已还原的 SQL                       |
| `run.output`    | optional | 读取 Run/Debug 控制台的 stdout/stderr  |
| `clipboard`     | optional | 工具窗页面写剪贴板（复制 SQL 走宿主）  |
| `clipboard.read`| optional | 「粘贴剪贴板」命令读取剪贴板文本       |
| `events`        | optional | 接收设置变更（`settings-changed`），改配色后工具窗即时刷新 |

`run.output` 是 optional：未授权（或项目未信任）时插件仍可用，只是没有实时捕获，走手动粘贴。
在可信项目里首次运行时会提示授予。
`events` 同样是 optional（低风险）：升级后首次重载/使用时若提示新增权限，允许即可；
未授权时改配色仍可通过重新打开工具窗或重新加载插件看到效果。

## 使用

1. 运行/调试 MyBatis 应用（日志级别需打出 `Preparing:` / `Parameters:`，MyBatis 默认 DEBUG 已包含）
2. 菜单 **Tools › MyBatis Log: 打开日志还原**，或命令面板 `MyBatis Log: 打开日志还原`
3. 底部工具窗 **MyBatis Log** 实时出现还原后的 SQL；点每条右上角「复制」即可整条复制；在卡片上点右键弹出菜单（复制 SQL / 复制原始 SQL / 复制前缀与 SQL / 删除此条）
4. `Meta+Alt+L`（⌘⌥L，Windows/Linux `Ctrl+Alt+L`）= 从剪贴板解析

## 结构

```
plugin.toml          清单：命令、快捷键、工具窗（底部 web view）、菜单、设置 schema
settings.schema.json 设置项定义
src/parse.rs         日志解析 + 参数替换 + SQL 美化（纯函数，带单测）
src/lib.rs           Plugin / Views 实现：订阅 run-output、状态、工具窗消息协议
web/index.html       工具窗页面（无框架单文件）：搜索、美化、复制、粘贴弹层、列表右键菜单
```

工具窗消息协议（页面 → 插件 `{op}`）：`state` / `refresh` / `copy{text}` /
`paste` / `parse{text}` / `delete{id}` / `clear` / `openSettings`；
插件 → 页面：`state{entries,format,pending}` / `toast{message}` / `error{message}`。
