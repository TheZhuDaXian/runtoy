# Runtoy — 团队章程与工作分解

> 本文件由 lead（根代理）维护。所有人开工前先读这里；写入边界以本文件为准。
> 生成日期：2026-12-01

## 1. 目标

用 Rust 重写 Microsoft PowerToys 的 **Command Palette**（Win+Alt+Space 那种聚光灯式命令面板，PowerToys 0.90+ 用来取代 PowerToys Run）。

约束三条，不得违反：

1. **本机不装 Rust**。本机没有 cargo / rustc，也没有 gh CLI。所有编译验证都在 **GitHub Actions 的 windows-latest** 上完成。本地只写代码。
2. **本机不能跑 cargo**，所以任何「我本地编译通过了」的说法都不算数。子代理必须靠仔细读代码 + 单人份自检清单来保证质量，并在交付说明里写清楚哪些地方**没能**被编译器验证。
3. **写入边界互不重叠**。每个子代理只写自己名下的目录，越界即为违规。共享类型 crate 归 lead 所有。

## 2. 已确定的产品决策（用户拍板，不要再问）

| 项 | 决定 |
| --- | --- |
| 插件模型 | **sidecar 子进程 + JSON-RPC over stdio**（进程隔离，崩了不拖垮主程序） |
| UI 技术栈 | **Tauri 2.x（2.13.0）+ WebView2**，前端放 `ui/**`。逃生口 egui/eframe 0.37.0（只需重写 `runtoy-app`）|
| UI 核心技术理由 | 中文 IME 是唯一一票否决项，WebView2 的 Chromium IME 最成熟。详见 `docs/01-rust-tech-selection.md` |
| MVP 范围 | 核心面板 + 应用启动器 + 内建命令 + 设置界面/持久化/别名前缀 |
| 一期不做 | 文件索引（USN Journal）、Window Walker、亚克力主题打磨 —— 留二期 |
| CI 产物 | windows-latest / x64 单架构：便携 exe + 安装包 |
| 仓库 | https://github.com/TheZhuDaXian/runtoy （main 分支） |

## 3. Crate 图（谁依赖谁，不许反向）

```
runtoy-types        <- 唯一共享词汇，零依赖（std only）。lead 拥有。
  ^       ^       ^       ^       ^
  |       |       |       |       |
  |       |       |       |       +-- runtoy-commands   内建命令（计算器/时间/网页搜索/系统命令）
  |       |       |       +---------- runtoy-indexer    开始菜单应用扫描 + 模糊排序
  |       |       +------------------ runtoy-plugin-host sidecar 插件宿主 + JSON-RPC
  |       +-------------------------- runtoy-config     配置结构 + TOML 持久化 + notify 热重载
  +---------------------------------- runtoy-hotkey     全局热键 / runtoy-window 窗口与监视器
                                       ^
                                       |
                                   runtoy-app         应用壳：装配以上一切 + UI
```

依赖方向只允许从下往上。**任何 crate 都不许依赖 runtoy-app**。

### crate 归属表

| crate | 负责人 | 说明 |
| --- | --- | --- |
| `runtoy-types` | **lead** | Item / Icon / Query / Provider trait / Action / score 模块。已写完，禁止改签名，需要改先找 lead |
| `runtoy-hotkey` | infra-core | RegisterHotKey 全局热键，可配置组合键 |
| `runtoy-window` | infra-core | 监视器工作区、窗口置顶/居中/DWM 效果 |
| `runtoy-config` | infra-core | serde 结构体、默认值、TOML 读写、notify 热重载、别名与前缀规则 |
| `runtoy-indexer` | search-index | 扫描开始菜单 `.lnk` / UWP，建立内存索引，实现 Provider |
| `runtoy-commands` | builtin-commands | 计算器表达式求值、时间日期、网页搜索、系统命令 |
| `runtoy-plugin-sdk` | plugin-host | 给插件作者用的轻量 SDK（协议消息定义 + 客户端） |
| `runtoy-plugin-host` | plugin-host | 拉起 sidecar、JSON-RPC 收发、超时/崩溃隔离、聚合为 Provider |
| `runtoy-app` | app-shell | 应用壳 + UI + 全部装配 |

## 4. 写入边界（硬性）

| 路径 | 独占写入者 |
| --- | --- |
| `Cargo.toml`（根工作区）、`rust-toolchain.toml`、`.gitignore`、`rustfmt.toml`、`clippy.toml` | infra-core |
| `crates/runtoy-types/**` | lead |
| `crates/runtoy-hotkey/**`、`crates/runtoy-window/**`、`crates/runtoy-config/**` | infra-core |
| `crates/runtoy-indexer/**` | search-index |
| `crates/runtoy-commands/**` | builtin-commands |
| `crates/runtoy-plugin-sdk/**`、`crates/runtoy-plugin-host/**`、`plugins/**`、`docs/02-plugin-protocol.md` | plugin-host |
| `crates/runtoy-app/**`、`ui/**` | app-shell |
| `.github/**`、`scripts/**`、`installer/**`、`docs/03-ci-and-release.md` | ci-release |
| `docs/00-*.md`、`docs/01-*.md` | arch-research |
| `docs/PLAN.md`（本文件） | lead |

**所有人都不许 `git add` / `git commit` / `git push`，也不许改别人的 crate。** 版本控制归 lead。

## 5. 全局技术约定

- edition 2021，`rust-version` 不低于 1.78。
- 每个 crate 的 `Cargo.toml` 自行创建，但**根 `Cargo.toml` 的 members 列表只由 infra-core 改**。新 crate 落地后给 infra-core 发消息让它加进去。
- **激活前缀以 PowerToys 实证表为准**（`AliasManager.cs` 核对）：`>` `=` `$` `:` `<` `??` `)` 以及 `file`（需跟空格）。
  **不要用 `?`** —— 那是 PowerToys Run 时代的，不是 Command Palette 的默认别名，保留它会变成新增行为而非复刻。
- **别名有 direct 语义**：`IsDirect=false` 的别名必须跟一个空格才触发（如 `file `）；`IsDirect=true` 的敲完立即触发（如 `>`）。`runtoy-config` 要照此建模。
- **面板形态与 Dock 是两件事**，不许混为一谈：面板本体只有 Full palette / Compact search box 两种形态；Dock 是独立的 AppBar 边缘工具栏（Left/Top/Right/Bottom），要实现为独立窗口对象。
- **依赖约束（重要）**：`windows` crate 全工作区锁 **`0.62`**（已由 lead 定稿，不要改回 0.58）。任何传递依赖若要求不兼容的 `windows` 版本，cargo 会同时编译两份完整 Win32 元数据，CI 时间成倍增长，且 `HWND` 等类型互不互通导致跨 crate 传参**直接编译失败**。
  - **0.62 的三个硬事实**（已对 windows-docs-rs 0.62 核验）：输入模块叫 `Win32::UI::Input::KeyboardAndMouse`（**不是** `Keyboard`，那是 0.58 时代的）；`SetWindowPos` / `RegisterHotKey` / `DwmSetWindowAttribute` 返回 `windows_core::Result<()>`（**不是** `BOOL`）；`windows` 0.62 要求 rustc ≥ 1.82。
  - ❌ 禁用 `windows-registry`（它拉 0.101），读注册表改用 `windows` 0.58 的 `Win32_System_Registry` feature。
  - 🟡 `auto-launch` / `global-hotkey` / `tray-icon` 引入前必须先 `cargo tree -i windows` 确认只有一份。
  - 自启动建议手写 `RegSetWindowExW`（几行代码，零额外依赖）。
- **`?rust` 歧义裁决（lead 拍板）**：`runtoy_types::Query::parse` 会把 `?` 解析成单字符 `prefix`，而别名表里没有 `?`（那不是 PowerToys 的别名）。
  规则：**前缀优先**。即 `Query.prefix` 命中了某个 provider 的 `prefixes()` 时，直接路由给该 provider，不再回退到别名匹配。
  理由：前缀是用户显式打出来的路由意图，比别名更明确；且避免两层机制同时命中导致同一输入有两种解释。
  **推论（对 provider 作者的约束）**：因为前缀优先会「吃掉」该字符的所有查询、跳过别名展开，**provider 不应轻率声明前缀**。
  例如 `AppProvider` 故意返回 `prefixes() = &[]`，就是为了不让 `@` 抢走别名语义。声明前缀前先想清楚是否真的需要独占。
  **实测教训（lead 亲自踩过）**：`Query::parse` **只认 `>`、`?`、`@` 三个字符**。`=` `$` `:` `<` `??` `)` `file` 全部是**别名**，由 `runtoy-config` 的 `AliasTable` 匹配，走完全不同的代码路径。
  给 provider 声明 `prefixes() = &['=']` 是**永远走不到的死代码**——`Query::parse` 根本不会产出 `Some('=')`。计算器靠别名 `Alias::new("=", true, "calculator")` 激活，到达 provider 时 `=` 已被剥掉。
  **声明前缀前先确认该字符在 `Query::parse` 的白名单里，否则不要写。**
- **依赖继承规则的例外**：`runtoy-plugin-sdk` 被 workspace **之外**的插件 crate 依赖，它的元数据**不能**改成纯 `version.workspace = true` 继承，否则插件那边解析失败。这个 crate 的 `[package]` 字段保留显式版本号。
- **workspace 外 crate 清单**（`cargo --workspace` 碰不到，由 CI 的独立 job 单独编译）：`plugins/**` 与 `crates/**/tests/fixtures/**`。新增这类 crate 时不需要改 CI，扫描是通配的。
- 命名：类型 `UpperCamel`，函数 `snake_case`，常量 `SCREAMING_SNAKE`。
- 错误处理：库 crate 用 `thiserror` 定义 `enum XxxError`；应用层用 `anyhow`。**禁止 `unwrap()` / `expect()` 出现在非测试代码里**（除非在同一行写了 `// SAFETY` 或 `// INVARIANT` 注释说明为什么不可能失败）。
- 日志：`tracing` + `tracing-subscriber`，不用 `println!` 做运行期日志。
- 异步：`tokio`（multi-thread）。CPU/IO 密集任务 `spawn_blocking`。
- 每个公开项写 `///` 文档注释；每个 crate 顶层写 `//!` 说明它负责什么、不负责什么。
- Windows API 一律走 `windows` crate（windows-rs），**不要**自己手写 `extern "system"` FFI。
- 中文字符串一律 UTF-8 源码直写，不用 `\u` 转义。

## 6. 质量门禁

因为本机没有编译器，每人交付前必须逐条自查并在交付说明里给出结论：

1. 所有 `use` 都指向真实存在的路径；跨 crate 引用与 PLAN 的 crate 图一致。
2. `runtoy-types` 里的类型签名与实际调用完全对得上（逐字比对，别凭记忆）。
3. 每个 `match` 覆盖所有分支，或显式写了 `_ =>`。
4. 没有借用冲突的低级错误：不要把 `&mut self` 的方法在持有可能冲突的不可变借用时调用。
5. `Cargo.toml` 里的依赖名与代码里的 `use` 名一致（注意 `-` 与 `_` 的差别）。
6. 有 `#[cfg(test)]` 单元测试，且测试只依赖 std（不要写需要真实 Windows 桌面才能跑的测试）。
7. 交付说明里明确列出「没被编译器验证过的地方」。

## 7. 验证方式

CI 是唯一的编译真相。由 ci-release 提供两个 workflow：

- `.github/workflows/ci.yml` —— push@main / PR / 手动触发，跑 `cargo fmt --check` / `cargo clippy -D warnings` / `cargo test` / `cargo build --release`。**编译错误优先暴露**：`cargo check` 排在最前。
- `.github/workflows/release.yml` —— `v*` tag / 手动触发，产出便携 zip + 安装包并上传 Release。

注意：release.yml 在 `ui/` 与 `tauri.conf.json` 尚未落地时会**拒绝发布**（只留 workflow artifact），这是刻意设计，避免发出半个应用的 Release。

## 8. 协作规则

- 用共享任务板（team task）认领工作，开工前 `claim`，完工 `complete`。
- 发现别人的接口有问题：给对方发消息，不要自己动手改别人的文件。
- 发现契约（`runtoy-types`）不够用：发给 lead，由 lead 改。
