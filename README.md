# Runtoy

一个用 Rust 重写的 Windows 聚光灯式命令面板（对标 PowerToys Command Palette /
PowerToys Run），由一个全局热键唤起，搜索应用、内建命令与 sidecar 插件提供的条目。

## 重要：本机没有 Rust 工具链

开发机是原生 Windows，**没有安装 cargo / rustc / gh**。因此：

- 本地无法编译、无法运行、无法测试。仓库里的每一行 Rust 代码都是「未经过编译器
  验证」的，只能在评审阶段靠逐行自查保证质量。
- **唯一的编译真相是 GitHub Actions**（`windows-latest`，见
  `.github/workflows/`）。任何「我本地编译过了」的说法都不作数。
- 想本地编译请在装有 Rust **1.92** 的机器上 `cargo build`；确切版本由
  `rust-toolchain.toml` 固定。

## 工具链与 MSRV

| 项 | 值 | 原因 |
| --- | --- | --- |
| MSRV（`rust-version`） | **1.92** | Tauri 2.13 要求 1.92，是全仓最严的约束 |
| 固定工具链 | **1.92.0**（写死在 `rust-toolchain.toml`） | 避免 CI 跟随最新 stable 漂移 |
| Tauri | 2.x | UI 技术栈：Tauri 2 + WebView2 |
| windows crate | 0.62 | 见下 |

关于 `windows` 的版本有一个硬约束：**全仓只能有一个**。两个不同的 `windows`
大版本会把整套 Win32 元数据编译两遍，而且 `HWND` 之类的句柄类型跨 crate
**不互通**，传参会直接编译失败。当前锁定 `0.62`，它是写这份代码时逐条核对过
签名的那一代（`SetWindowPos` / `DwmSetWindowAttribute` 返回
`windows_core::Result<()>`，输入模块叫 `KeyboardAndMouse`）。降级到 0.58 需要
重写所有 `use windows::...` 路径。

同理，**不要引入 `windows-registry`**：它依赖 windows 0.101，会直接破坏上面的
单一版本约束。需要读注册表时用 `windows` 自带的 `Win32_System_Registry`
feature（`runtoy-hotkey` 的自启动功能就是这么做的，手写 `RegSetValueExW`）。

## 常用命令

装了 Rust 的机器 / CI 上：

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release
```

## 目录结构

| 路径 | 作用 | 负责人 |
| --- | --- | --- |
| `Cargo.toml` | workspace 根：members、`[workspace.package]`、`[workspace.dependencies]` | infra-core |
| `rust-toolchain.toml` | 固定 1.92.0 + rustfmt / clippy | infra-core |
| `rustfmt.toml` / `clippy.toml` | 格式与 lint 配置 | infra-core |
| `crates/runtoy-types` | 全队共享词汇：`Item` / `Icon` / `Query` / `Provider` / `Action` / `score`。零依赖 | lead |
| `crates/runtoy-hotkey` | 全局热键：字符串解析 + 专用线程消息循环 + Run 键自启动 | infra-core |
| `crates/runtoy-window` | 监视器枚举、工作区居中、置顶、DPI、DWM 背景材质、Tauri HWND 互操作 | infra-core |
| `crates/runtoy-config` | 配置结构、TOML 持久化、notify 热重载、别名与前缀 | infra-core |
| `crates/runtoy-indexer` | 开始菜单 `.lnk` / UWP 应用索引 + 模糊排序 | search-index |
| `crates/runtoy-commands` | 内建命令：计算器、时间、网页搜索、系统命令 | builtin-commands |
| `crates/runtoy-plugin-sdk` | sidecar 插件作者用的协议类型 + run 辅助函数 | plugin-host |
| `crates/runtoy-plugin-host` | 拉起 sidecar、JSON-RPC、超时与崩溃隔离 | plugin-host |
| `crates/runtoy-app` | 应用壳：Provider 聚合、状态机、Action 执行、Tauri UI | app-shell |
| `ui/` | Tauri 前端工程（WebView2） | app-shell |
| `plugins/` | 示例 sidecar 插件（独立 crate，**不在** 根 members 里） | plugin-host |
| `docs/PLAN.md` | 团队章程、crate 图、写入边界、质量门禁 | lead |
| `docs/00-*.md` / `docs/01-*.md` | 调研结论 | arch-research |
| `docs/02-plugin-protocol.md` | sidecar 插件协议规范 | plugin-host |
| `docs/03-ci-and-release.md` | 构建与发布流水线说明 | ci-release |
| `.github/workflows/` | CI 与 release 流水线 | ci-release |
| `scripts/` | 本地验证脚本 | ci-release |

## 依赖方向

`runtoy-types` 在最底层，只被依赖，不依赖任何其他 crate。
上层顺序：`runtoy-hotkey` / `runtoy-window` / `runtoy-config` →
`runtoy-indexer` / `runtoy-commands` / `runtoy-plugin-host` → `runtoy-app`。
**任何 crate 都不允许依赖 `runtoy-app`。**

## 配置模型里两个容易搞混的概念

- **面板形态**（`panel.mode`）：`full_palette` 或 `compact_search_box`，指的是
  热键唤起的那个窗口长什么样。
- **Dock**（`dock.position`）：`hidden` / `left` / `top` / `bottom` / `right`，
  是**另一个独立的边缘工具栏窗口**，和面板形态无关。

别名同样有两种语义：`is_direct = true` 的别名（`>`）敲完立即生效；
`is_direct = false` 的别名（`file `）必须跟一个空格才触发。

## 版本固定

所有共用依赖的版本只写在根 `Cargo.toml` 的 `[workspace.dependencies]` 里，各 crate
用 `dep = { workspace = true, ... }` 继承。

## License

MIT
