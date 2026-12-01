# Runtoy Rust 技术选型

> 由 arch-research 子代理生成，2026-12-01。
> crate 版本号于 2026-12-01 从 docs.rs 实际抓取（✅ 已验证）；平台行为类结论标注证据等级。

## 证据等级

| 标记 | 含义 |
| --- | --- |
| ✅ **VERIFIED** | 本次实际抓取到证据（docs.rs / 官方文档 / 源码），给出出处 |
| 🟡 **INFERENCE** | 由已验证事实推导，未直接观测 |
| ⚠️ **UNVERIFIED** | 凭经验/常识，**本机无 Rust 工具链，无法实测**。上线前必须在 CI 或 spike 分支验证 |

> 重要前提：本机**没有 cargo/rustc**，本文件中所有「性能/延迟」数字都是**量级估计**，不是实测值。凡涉及实测的结论，一律标 ⚠️。

---

## 0. 结论速览（给 lead 的决策卡）

| 决策项 | 结论 |
| --- | --- |
| **UI 技术栈** | **Tauri 2.x**（2.13.0）+ WebView2 前端，Rust 侧只做窗口/热键/索引/评分 |
| **UI 逃生口** | 若 IME spike 失败 → 切 **egui/eframe 0.37.0**，核心 crate 不动（`runtoy-types` 零 UI 依赖，天然可换） |
| **插件模型** | **主：(b) JSON-RPC sidecar over stdio**；**逃生口：(a) 原生 trait object 编译进主程序** |
| **搜索** | 内存模糊排序用 **自己实现的 `score::field`（已有）**，二期上量后再引 **nucleo-matcher 0.3.1**；文件索引走 **USN Journal**，**不用 tantivy** |
| **配置** | **serde + toml**，`notify` **6.1**（工作区已 pin）热重载；**不用 RON** |
| **CI** | GitHub Actions `windows-latest` 可跑通，无需本地工具链（见第 8 节清单） |

与 `docs/PLAN.md` 的一致性：插件模型、crate 图、`ui/**` 目录归属均**完全吻合**，本文件不改变既有决策，只补充论证与版本锁定。

---

## 1. 评估维度与权重

| # | 维度 | 权重 | 说明 | 一票否决？ |
| --- | --- | --- | --- | --- |
| D1 | spotlight 启动/唤起延迟 | 高 | 热键按下 → 窗口可见可输入 | 否（常驻进程可摊薄） |
| D2 | Acrylic/模糊 + 逐像素透明 | 高 | PowerToys 默认 Acrylic，另有 Transparent/Mica | 否 |
| D3 | **IME / 中文输入正确性** | **最高** | 候选窗定位、行内组合串、光标跟随 | **是** |
| D4 | HiDPI / 多显示器 | 中 | 125%/150%/200% 缩放、跨屏 | 否 |
| D5 | 无障碍（UIA） | 中 | Narrator / 键盘可达 | 否 |
| D6 | 二进制体积 | 中 | 便携 exe 目标 | 否 |
| D7 | 开发速度 | 高 | 团队要在有限时间内出可用面板 | 否 |
| D8 | **windows-latest 无本地工具链可构建** | **最高** | 本机无 Rust，CI 是唯一真相 | **是** |

评分：**5 = 最优，1 = 最差**。

---

## 2. UI 方案决策表

| 维度 | Tauri 2.x<br>`2.13.0` | egui/eframe<br>`0.37.0` | iced<br>`0.14.0` | Slint<br>`1.19.1` | WinUI 3 via windows-rs<br>（最新 `0.101.0`，**非**工作区 pin） | dioxus / freya |
| --- | --- | --- | --- | --- | --- | --- |
| **D1 唤起延迟** | **4**<br>常驻进程内 WebView2 已建好，`ShowWindow`+`SetForegroundWindow` 即出；冷启 ~300ms ⚠️ | **5**<br>立即模式，无 webview，首帧最快 ⚠️ | **4**<br>wgpu 管线预热后流畅 ⚠️ | **4**<br>原生渲染器，启动快 ⚠️ | **2**<br>XAML 冷启慢，且 Rust 侧要走原始 COM | **2~3**<br>freya/Skia 首帧偏慢 |
| **D2 Acrylic/透明** | **4**<br>`transparent:true` + `window-vibrancy`(apply_acrylic/apply_mica)；逐像素 alpha 可用 | **4**<br>透明窗口 + `window-vibrancy`，OS 负责模糊 | **3**<br>透明可行，vibrancy 需自己贴 HWND 🟡 | **4**<br>透明窗口 + vibrancy 🟡 | **5**<br>Mica/Acrylic 原生一等公民 | **2**<br>freya 无内建 vibrancy；webview 版同 Tauri |
| **D3 IME/中文** | **4**<br>Chromium/WebView2 的 IME 是最成熟的实现；**风险在无边框+置顶窗口下候选窗定位** ⚠️ | **2**<br>egui 的 IME 支持薄弱，行内组合串与候选窗定位历史问题多 ⚠️ | **3**<br>0.13+ 改善明显，但中文实战样本仍少 ⚠️ | **3**<br>有 IME 处理，Windows 后端细节未核实 ⚠️ | **5**<br>原生 TSF，最正确 | **2**<br>freya/自绘 IME 基本没有 |
| **D4 HiDPI** | **5**<br>Chromium 处理 devicePixelRatio | **4**<br>`pixels_per_point` 明确 | **4** | **4** | **5** | **3** |
| **D5 无障碍** | **4**<br>DOM 映射到 UIA | **1~2**<br>需 accesskit 集成，覆盖有限 | **2** | **3**<br>官方宣传 AccessKit 支持 🟡 | **5** | **2** |
| **D6 二进制体积** | **4**<br>exe ~3–10MB，依赖系统 WebView2（Win11 自带） | **5**<br>~5–15MB，零运行时依赖 | **4** | **5**<br>较小 | **1**<br>Windows App SDK 自包含可达 50–100MB | **2**<br>Skia 静态链接体积大 |
| **D7 开发速度** | **5**<br>HTML/CSS 直接复刻 PowerToys 观感 | **3**<br>样式要手搓，复杂列表费时 | **3**<br>Elm 架构状态穿透多 | **4**<br>.slint 声明式，需学 DSL + **许可证需确认** ⚠️ | **1**<br>Rust + XAML 组合几乎无人走通 | **4**<br>熟悉 React 就快，但生态不稳 |
| **D8 CI 可构建** | **4**<br>需 Node（windows-latest 预装）+ cargo；`tauri-action` 成熟 | **5**<br>纯 cargo，最省心 | **5**<br>纯 cargo | **5**<br>纯 cargo | **1**<br>需 Windows App SDK + XAML 编译器，Rust 侧无成熟路径 | **1~2**<br>freya 需从源码构建 Skia（需 Python/ninja，CI 极慢）⚠️ |
| **加权结论** | **✅ 采用** | 🟡 **逃生口** | 备选 | 观察 | ❌ 否决 | ❌ 否决 |

### 2.1 否决 / 降级理由

| 方案 | 结论 | 理由 |
| --- | --- | --- |
| **WinUI 3 via windows-rs** | ❌ 否决 | PowerToys 自己就是 WinUI 3（`MainWindow.xaml.cs` 用 `AppWindow`/`DisplayArea`/XAML，✅ 已验证）。但要用 **Rust** 复刻：`windows-rs` 生成的是 WinRT/COM 投影，**不含 XAML 的可用高层封装**；XAML 类型注册、`IXamlMetadataProvider`、资源字典、控件模板都得手写 COM 互操作。再加上 Windows App SDK 运行时与 XAML 编译器（C#/C++ 工具链），**在本机无工具链的前提下 D8 直接归零**。工程上等价于「用 Rust 重写一遍 WinUI」，不是本项目应做的事。 |
| **dioxus / freya** | ❌ 否决 | 两条路都痛：webview 路线 = Tauri 的弱化版（生态与文档更薄）；freya 路线依赖 `skia-safe`，**默认从源码编译 Skia**，需要 Python/ninja/长时间构建，在 windows-latest 上会显著拖慢甚至拖垮 CI（D8）。且 IME 与无障碍都弱。 |
| **iced** | 降级备选 | 纯 Rust、纯 cargo、CI 友好，架构干净。输在 **IME 实战样本少** 与 **无障碍弱**，且 Elm 架构下「大量异步 provider 结果 + 虚拟列表」的状态管理会比较啰嗦。若 Tauri 与 egui 都出局，它是第三顺位。 |
| **Slint** | 观察 | 体积小、声明式、有无障碍宣传。但**许可证模型必须由 lead 确认**（GPLv3 / 商业 / royalty-free 条款 ⚠️ UNVERIFIED），这会直接影响能否闭源分发；且 IME 未核实。 |

### 2.2 为什么是 Tauri

1. **D3 是唯一一票否决项，而 WebView2 的 IME 是候选里最成熟的**。Chromium 处理中文组合输入（行内 preedit、候选窗跟随、`.value` 组合期语义）经过十几年打磨。egui/iced/Slint 的 IME 都要靠自绘 + IMM32/TSF 对接，风险高得多。
2. **常驻进程把 D1 的短板抹平**。PowerToys 本身就是常驻托盘应用（✅ 已验证 `TrayIconService`），Runtoy 同样常驻：WebView2 在启动时建好并隐藏，热键触发时只做「显示 + 抢焦点」，与原生窗口无异。
3. **D7 最高**。要用有限时间做出接近原版的面板（分组列表、Do 徽章、右键上下文菜单、Acrylic 背板、深浅色双图标的图标），CSS 是最快的路径。
4. **D8 可满足**。windows-latest 预装 Node.js，`tauri-action` 是官方维护的 GH Action，产物（便携 exe + NSIS 安装包）开箱即用。
5. **与 PLAN.md 的 `ui/**` 归属吻合**：前端资源放 `ui/` 本来就暗示 webview 方案。

> ⚠️ **必须做 spike 验证的点（阻塞级）**：Tauri 的 `transparent: true` + `alwaysOnTop` + `decorations: false` 窗口里，**中文输入法的候选窗是否定位正确、组合串是否行内可见**。这是唯一可能推翻结论的风险。建议 `runtoy-app` 的第一版就只做「一个透明置顶窗口 + 一个输入框」，在 CI 出包后由用户本机试中文输入，通过后再往上叠功能。

### 2.3 UI 逃生口：egui/eframe

若 spike 失败，切换成本被刻意压到最低：

| 设计约束 | 作用 |
| --- | --- |
| `runtoy-types` 零依赖、**不含任何 UI 类型**（✅ 已核对 `crates/runtoy-types/src/lib.rs`：`Item/Icon/Action/Query/Provider` 全是纯数据） | 换 UI 不动契约 |
| 窗口/热键独立在 `runtoy-window`、`runtoy-hotkey` | 只有 `runtoy-app` 需要重写 |
| `Provider` trait 是同步、拉取式（`search(&Query, limit) -> Vec<Item>`） | 与立即模式渲染天然契合 |

代价：egui 的 IME 与无障碍明显更弱，只作为「Tauri 不可用时」的兜底，不作为首选。

---

## 3. Windows 集成 crate

| 能力 | 推荐 | 版本（✅ docs.rs 实抓） | 说明 |
| --- | --- | --- | --- |
| **全局热键** | `windows`（`RegisterHotKey`/`UnregisterHotKey`）直接调用 | **`0.58`**（工作区 pin） | PowerToys 同时提供 **低级键盘钩子**（`SetWindowsHookEx(WH_KEYBOARD_LL)`）作为备选，因为 `RegisterHotKey` 在**管理员权限窗口获得焦点时会失效**（✅ settings 文档明述）。Runtoy 一期先做 RegisterHotKey |
| 热键高层封装（可选） | `global-hotkey` | `0.10.0` | ⚠️ **慎用**：先核对它的 `windows` 依赖是否兼容 0.58，否则引入第二份 `windows`（见 7.3）。它同样只封装 RegisterHotKey，不能解决管理员窗口失效问题 |
| **窗口置顶/位置** | `windows`：`SetWindowPos(HWND_TOPMOST)`、`GetMonitorInfoW`/`MonitorFromWindow` | **`0.58`** | 原版实现（✅ 已验证）：`SetWindowPos(hwnd, HWND_TOPMOST, 0,0,0,0, SWP_NOMOVE\|SWP_NOSIZE\|SWP_FRAMECHANGED)` + `SetForegroundWindow` + `WS_EX_TOOLWINDOW`（不进 Alt+Tab）+ `DisplayArea.WorkArea` 居中 |
| **监视器工作区** | `windows`：`MonitorFromPoint`/`MonitorFromWindow` + `GetMonitorInfoW`（`rcWork` vs `rcMonitor`） | **`0.58`** | 用 `rcWork` 排除任务栏；多屏要枚举 `EnumDisplayMonitors`。对应原版设置「Open Command Palette on: 跟随鼠标/主屏/焦点窗口所在屏/不移动/上次位置」（✅ 已验证） |
| **Acrylic / Mica / DWM** | `window-vibrancy`（`apply_acrylic` / `apply_mica` / `apply_blur`）；底层是 `DwmSetWindowAttribute(DWMWA_SYSTEMBACKDROP_TYPE)` + `SetWindowCompositionAttribute` | ⚠️ 未抓版本 | Tauri 官方插件家族，配合 `transparent:true` 使用。**Transparent 档**则不需要 vibrancy，直接逐像素 alpha。⚠️ DirectComposition 手写是备选，但成本远高于用 vibrancy |
| **托盘图标** | `tray-icon` | `0.27.0` | Tauri 同源。原版有「Show Command Palette in system tray」「Quit with Alt+F4」（✅ settings） |
| **单实例** | `single-instance` | `0.3.3` | 二次启动应唤起已有实例的面板，而不是开新进程 |
| **开机自启** | 手写 `RegSetValueExW` | **`0.58`** | 写 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`。🟡 `auto-launch` 0.6.0 走 `windows-registry`，会引入第二份 `windows`；只有几行代码，建议自己写 |
| **注册表读写** | `windows` 的 `Win32_System_Registry` feature | **`0.58`** | ❌ **不要**用 `windows-registry` 0.101（会引入第二份 `windows`，见 7.3） |
| **图标提取** | `windows`：`SHGetFileInfoW` / `IShellItemImageFactory` | **`0.58`** | 从 `.lnk`/`.exe` 提 32×32 图标给条目用；与 `runtoy-types::Icon::File` 对应 |

> **约定（与 PLAN.md 一致）**：所有 Win32 一律走 `windows` crate，**不要手写 `extern "system"`**。

---

## 4. 插件 / 进程模型

### 4.1 四个选项对打

| 维度 | (a) 原生 trait object 编译进主程序 | **(b) JSON-RPC sidecar over stdio** | (c) WASM via wasmtime | (d) 命名管道 + WinRT 互操作（真 PowerToys 扩展） |
| --- | --- | --- | --- | --- |
| 崩溃隔离 | ❌ 插件 panic 可能拖垮主进程（`catch_unwind` 只能兜一部分） | ✅ **进程隔离，崩了只死一个 sidecar** | ✅ 沙箱内 | ✅ COM 进程外 |
| 语言自由度 | ❌ 只能 Rust，且 ABI 必须与主程序一致（`-Z` 无关但 trait object 跨 crate 版本脆弱） | ✅ **任何语言**，只要会写 JSON | 🟡 需编译到 wasm32 | 🟡 任何能实现 WinRT 接口的语言（实际只有 C#/C++/Rust 勉强） |
| 每次调用延迟 | ✅ 纳秒级 | 🟡 一次往返 ~0.1–1ms ⚠️（管道 IPC + 序列化） | 🟡 冷启动实例化贵，热调用便宜 | 🟡 COM 跨进程封送，最贵 |
| 开发体验 | 🟡 改插件要重编主程序 | ✅ 独立仓库、独立发布 | 🟡 工具链受限（文件/网络要 host 函数） | ❌ 必须 **MSIX 打包 + Developer Mode + Deploy**（✅ 官方文档明述） |
| 热更新 | ❌ 不支持 | ✅ 杀进程重启即可 | 🟡 可 | ✅ 面板内 `Reload` |
| 一期落地成本 | 低 | **中** | 高 | **极高** |
| 对上架/分发友好 | ❌ | ✅ 单 exe 丢进去就行 | ✅ | ❌ 走 WinGet + MSIX |

### 4.2 推荐：**(b) 主 + (a) 逃生口**

**主选 (b) JSON-RPC sidecar over stdio**（与 `docs/PLAN.md` 第 2 节「用户拍板」一致，此处只补论证）：

- 与 PowerToys 的产品语义一致——**扩展是独立进程**（✅ extensibility-overview 原文：「Each extension runs in its own process」）。我们在行为上对齐，而不是在二进制上对齐。
- 崩溃隔离是启动器的**刚需**：一个烂插件不能把用户的面板搞挂。PowerToys 为此专门有 `ProviderCrashSentinel.cs`、`ProviderLoadGuard.cs`（✅ 文件存在）。
- 语言无关 = 扩展生态能长大。Rust 写插件反而提高了门槛。
- stdio 比命名管道简单一个数量级：不用做 ACL、不用做句柄继承、跨平台可测。

**逃生口 (a) 原生 trait object**，仅在以下条件触发：

| 触发条件 | 说明 |
| --- | --- |
| 热路径延迟不达标 | 每敲一个字符都要问一遍 sidecar，若实测单次往返 > 2ms 且条目数多，就会出现输入卡顿。此时把**高频 provider**（应用索引、计算器）做成 in-process。 |
| 需要共享内存中的大索引 | 一次性把 5 万条开始菜单项序列化给每个 sidecar 不现实；索引留在主进程。 |

> 现实是：**这个逃生口已经在用了**。PLAN.md 的 `runtoy-indexer`、`runtoy-commands` 是编译进主程序的 crate，只有第三方扩展走 sidecar。这正是「(a) + (b) 混合」的正确形态：**内建 = in-process，第三方 = sidecar**。文档在此明确记录这个分层，避免后来者以为是遗漏。

**(c) WASM 为什么不做**：`wasmtime`（`51.0.0`）能提供沙箱，但插件要访问文件系统/注册表/启动进程就得写大量 host 函数；编译目标、调试体验、依赖体积都劣于 sidecar。收益（更细的沙箱）在「本机效率工具」场景里不值这个价。

**(d) WinRT 互操作为什么不做**：技术上 `windows` crate 能用 `implement` 宏实现 COM 接口，理论上可写一个 Rust 的 `IExtension`/`ICommandProvider`。但要真正被 PowerToys 加载，还差三座山：

1. 必须是 **MSIX 打包应用**带来应用身份（✅ 文档要求 `.appxmanifest`）；
2. 必须注册 **out-of-proc COM exe server**（`-RegisterProcessAsComServer`）并正确封送整套 WinRT 对象图；
3. 必须**完整实现 40+ 个接口**的 IDL 契约（见 `00` 文档第 3.3 节）。

工程量以「人月」计，且换来的只是「能装进 PowerToys」。**明确列为非目标**。

### 4.3 sidecar 协议的设计约束（供 plugin-host 参考）

从 PowerToys 契约里抄两条最值得抄的：

| 抄什么 | 为什么 |
| --- | --- |
| **接口版本后缀式演进**（`ICommandProvider → 2 → 3 → 4`，宿主 QueryInterface 探测，老扩展不破） ✅ IDL | Runtoy 的 JSON-RPC 应「只加方法/只加字段，不改老语义」，并在 `initialize` 里用 capability flags 协商版本 |
| **首次请求超时 + 后台放宽**：`CommandLoadTimeout = 10s`、`BackgroundCommandLoadTimeout = 60s` ✅ `TopLevelCommandManager.cs` | 插件首次启动（.NET/解释器冷启）确实慢；不能因为 500ms 没响应就判定插件死了 |
| **输入取代（supersede）**：新查询必须让旧查询的结果失效 ✅（`SupersedingAsyncGate.cs`、`FallbackSnapshotLease.cs`） | 快速连打时不能让旧结果覆盖新结果；RPC 需要 request id + 丢弃策略 |
| **状态消息回传** `IExtensionHost.ShowStatus/HideStatus/LogMessage` ✅ IDL | 插件要能把「正在加载」显示在面板状态栏 |

---

## 5. 搜索

### 5.1 内存模糊匹配：nucleo vs fuzzy-matcher/skim

| 维度 | `nucleo-matcher` `0.3.1` | `fuzzy-matcher`（skim / `SkimMatcherV2`） |
| --- | --- | --- |
| 定位 | Helix 编辑器的匹配核心，为「海量候选 + 交互式」设计 | skim 的核心，成熟稳定 |
| 多线程 | ✅ `nucleo` 提供 worker pool，匹配可并行 | ❌ 单线程 |
| 增量/取消 | ✅ 支持「新查询打断旧查询」 | ❌ |
| 打分模型 | 基于 fzf 的 v2 算法（bonus：连续、边界、camelCase、首字符） | 类似（SKIM v2） |
| 中文/Unicode | 🟡 按 char 处理，无拼音 | 🟡 同 |
| 与已有实现的关系 | 会**替换** `runtoy-types::score` | 同 |

**推荐**：**一期继续用仓库里已有的 `runtoy_types::score::field`**，不引外部匹配库。理由：

1. 它是**契约的一部分**（`Provider` 返回带 `score: i32` 的 `Item`，跨 provider 可比），换库会破坏可比性；
2. 一期候选集只有开始菜单（典型 1k–5k 条），手写评分完全够；
3. 它已经实现了 exact/prefix/boundary/substring/acronym/subsequence 六档，语义上覆盖了 fzf 的主要加分项。

**二期触发条件**：候选集 > 2 万条（引入文件搜索后）或出现输入卡顿 → 在 `runtoy-indexer` 内部替换为 `nucleo-matcher`，**但对外仍归一化到 `score: i32`**，契约不变。这是「实现可换、契约不换」的正确切法。

> 与 PowerToys 的差异要记录：原版是「单串加权 DP，允许跨 token 子序列」（✅ `PrecomputedFuzzyMatcher`），而 `score::field` 是「逐 token 必须命中」。前者能匹配 `vsc` → `visual studio code`（acronym 档已覆盖），但 `vs code`（两 token）在后者需要每个 token 独立命中——`vs` 与 `code` 都能各自命中，所以仍然 OK。**实测中两者差异不大，暂不改。**

### 5.2 文件索引：USN Journal，不要 tantivy

| 方案 | 结论 | 理由 |
| --- | --- | --- |
| **USN Journal**（`FSCTL_ENUM_USN_DATA` / `DeviceIoControl`，走 `windows` crate） | ✅ **推荐（二期）** | NTFS 的变更日志，**全盘文件名的一次性 + 增量枚举**，正是「按文件名搜」要的东西。Windows Search 索引本质也是这类东西（✅ PowerToys 用的是 `ISearchQueryHelper`，见 00 文档 4.1） |
| `tantivy` `0.27.0` | ❌ 不推荐 | 它是**全文检索引擎**（倒排索引 + BM25 + 分词）。我们只要「文件名包含/前缀/子序列」，几十万条内存里线性扫 + 模糊打分就够；上 tantivy 意味着自建索引目录、增量提交、段合并，复杂度与磁盘占用都不划算，而且**对中文文件名还要自己接分词器** |
| 直接遍历目录 | 🟡 兜底 | 冷启动几秒，且没有增量能力；可作为 USN 不可用（非 NTFS/无权限）时的降级路径 |

> 注意：二期做 USN 时，`CreateFileW` 打开卷句柄需要**管理员权限**。原版 PowerToys 因为走 Windows Search 服务而**不需要**提权，这是我们要接受的体验差异，需在二期设计时正面处理（例如首次全盘扫描提权一次 + 之后用 `ReadDirectoryChangesW` 维护增量）。

---

## 6. 配置

| 项 | 选择 | 理由 |
| --- | --- | --- |
| 序列化 | `serde` `1.0.229` + `serde_json`（RPC 用） | 事实标准 |
| 格式 | **TOML**（`toml` crate） | 用户要手改；TOML 有注释、层级清晰、错误信息可读。**不用 RON**：RON 更适合「由 Rust 程序生成又由 Rust 程序读」，对手写不友好，且生态小 |
| 写入策略 | 原子写（`tempfile` + `rename`），避免半截文件 | 原版有 `Settings` 热重载（✅ `UpdateSettings(..., hotReload:)`） |
| 热重载 | `notify` **`6.1`**（工作区 pin，`RecommendedWatcher`） | 监听配置目录；**注意防抖**（编辑器中转保存会触发多次）。原版有 `ThrottledDebouncedAction.cs`（✅ 文件存在），同一思路 |
| 配置位置 | `%LOCALAPPDATA%\Runtoy\config.toml` | 与便携 exe 并存时以 exe 同目录的 `config.toml` 优先 🟡 |
| 别名/热键 | 与 `CommandAlias` 同构：`{ alias: String, target: CommandId, direct: bool }` | 直接对齐原版语义（✅ `CommandAlias.cs`）：`direct=false` 需要跟一个空格 |

---

## 7. crate 清单

> ⚠️ **以仓库现状为准**：`Cargo.toml` 的 `[workspace.dependencies]` 已由 **infra-core 落地并锁定**版本。本表**不覆盖**这些 pin —— 它们是有意的兼容性选择。表中「最新」列仅用于说明「我们落后多少个版本」，**不要**据此升级。
>
> 实测快照（2026-12-01 读取 `E:\Documents\Code\Runtoy\Cargo.toml`）：`rust-version = "1.78"`、`edition = "2021"`、`resolver = "2"`、`windows = "0.58"`、`notify = "6.1"`、`toml = "0.8"`；`members` 为 9 个 crate，与第 8 节布局一致。

### 7.1 已锁定（`[workspace.dependencies]`，infra-core 拥有）

| crate | 工作区 pin | crates.io 最新（✅ 2026-12-01 实抓） | 用途 | 备注 |
| --- | --- | --- | --- | --- |
| `windows` | **`0.58`** | `0.101.0` | 全部 Win32/WinRT 原生调用 | **全树的锚点**，见 7.3 |
| `tokio` | `1.38` | ⚠️ 未抓 | 异步，multi-thread | PLAN.md 已定 |
| `serde` | `1.0` | `1.0.229` | 序列化 `derive` | |
| `serde_json` | `1.0` | ⚠️ | RPC 载荷 | |
| `thiserror` | `1.0` | ⚠️ | 库层错误 | PLAN.md 已定 |
| `anyhow` | `1.0` | ⚠️ | 应用层错误 | PLAN.md 已定 |
| `tracing` / `tracing-subscriber` | `0.1` / `0.3` | ⚠️ | 日志 | `env-filter` |
| `notify` | **`6.1`** | `9.0.0` | 配置文件热重载 | 见 7.2：**不要升到 9** |
| `toml` | `0.8` | ⚠️ | 配置格式 | |
| `chrono` | `0.4` | ⚠️ | TimeDate 命令 | `default-features=false` |

### 7.2 仍需新增的依赖（建议写进 `[workspace.dependencies]`）

| crate | 建议版本 | 用途 | 关键约束 |
| --- | --- | --- | --- |
| `tauri` + `tauri-build` | `2.13.0` | 应用壳 | **只允许 `runtoy-app` 依赖** |
| `window-vibrancy` | ⚠️ 未抓 | Acrylic / Mica | 与 `transparent:true` 配套 |
| `tray-icon` | `0.27.0` | 托盘图标 | ⚠️ 先核对它实际依赖的 `windows` 版本（见 7.3） |
| `single-instance` | `0.3.3` | 单实例 | 轻量 |
| `nucleo-matcher` | `0.3.1` | **二期**模糊匹配 | 一期不引，见第 5 节 |

### 7.3 ⚠️ 最高优先级的落地陷阱：`windows` crate 的双份拷贝

工作区把 `windows = "0.58"` 锚定了。任何**依赖 `windows` 且版本不兼容 0.58 的传递依赖**，都会让 cargo 同时编译 **两份完整 Win32 元数据**，直接后果是：

- CI 编译时间成倍增加（`windows` 是全树最重的依赖之一）⚠️；
- 类型不互通：`windows 0.58` 的 `HWND` 与 `windows 0.101` 的 `HWND` 是**不同的类型**，跨 crate 传参会编译失败；
- 二进制体积膨胀。

**因此**：

| 反模式 | 建议做法 |
| --- | --- |
| 用 `windows-registry` `0.101.0` 读注册表 | ❌ 会引入第二份 `windows`。改用 `windows` 0.58 自身的 `Win32_System_Registry` feature ✅ |
| 用 `auto-launch` 写自启项 | 🟡 它走 `windows-registry`。小到可以手写：直接 `RegSetValueExW` 写 `HKCU\...\CurrentVersion\Run`，零新依赖 |
| 用 `global-hotkey` | 🟡 先核对它的 `windows` 依赖版本；`RegisterHotKey` 本身只有几行，建议直接调 `windows` 0.58 |
| 引入任何带 `windows`/`webview2-com` 依赖的 crate | 落地前先 `cargo tree -i windows` 确认**只有一份** |

> 这条规则比「用哪个版本新」重要得多。请把它写进 `infra-core` 的依赖评审清单。

### 7.4 `windows` feature 裁剪

`windows` 0.58 的 feature 必须按需开，**禁止全开**。一期大致需要：

```
Win32_Foundation
Win32_UI_WindowsAndMessaging     # RegisterHotKey / SetWindowPos / SetForegroundWindow
Win32_UI_Shell                   # SHGetFileInfoW / 图标提取
Win32_Graphics_Dwm               # DWM 效果（若不用 window-vibrancy）
Win32_Graphics_Gdi               # 图标位图
Win32_System_Registry            # 注册表
Win32_System_Com                 # COM 初始化
Win32_System_Threading           # 句柄/进程
```

全开会让 `cargo build` 在 CI 上变成十几分钟的编译 ⚠️，且大量 feature 互相牵连。**每加一个 Win32 API 就加一个最小 feature，并在 PR 里说明**。

---

## 8. Cargo workspace 布局（与 `docs/PLAN.md` 第 3 节逐字对齐）

```
runtoy/
├── Cargo.toml                 # [workspace] members = [...]   (infra-core 拥有)
├── rust-toolchain.toml        # 锁定 channel，CI 可复现        (infra-core)
├── .github/workflows/build.yml# CI 唯一编译真相                 (ci-release)
├── ui/                        # Tauri 前端静态资源 + JS          (app-shell)
├── crates/
│   ├── runtoy-types/          # 共享词汇，std only，零依赖      (lead)
│   ├── runtoy-hotkey/         # RegisterHotKey 全局热键
│   ├── runtoy-window/         # 监视器工作区 / 置顶 / 居中 / 效果
│   ├── runtoy-config/         # serde + TOML + notify + 别名
│   ├── runtoy-indexer/        # 开始菜单扫描 + 模糊排序
│   ├── runtoy-commands/       # 计算器/时间/网页/系统命令
│   ├── runtoy-plugin-sdk/     # 插件作者 SDK（协议 + 客户端）
│   ├── runtoy-plugin-host/    # sidecar 拉起 + JSON-RPC + 隔离
│   └── runtoy-app/            # 壳 + Tauri + 装配
└── plugins/                   # 示例 sidecar 插件           (plugin-host)
```

### 依赖方向（只允许自下而上）

```
              runtoy-types  (leaf, std only)
                    ^
      +------+------+------+------+------+------+
      |      |      |      |      |      |      |
   hotkey window config indexer commands plugin-  (plugin-sdk 同样只依赖 types)
      ^      ^      ^      ^             sdk
      |      |      |      |             ^
      |      |      |      |             |
      +------+------+------+-----+-------+ 
                    |
               plugin-host
                    ^
                    |
                runtoy-app   (只被 bin 依赖，不被任何库 crate 依赖)
```

| 规则 | 说明 |
| --- | --- |
| ❌ 任何 crate 不得依赖 `runtoy-app` | PLAN.md 明文 |
| `runtoy-types` 必须保持 **std only** | 它是一切的基础；加任何依赖都会污染全树（✅ 已核对 lib.rs 顶部注释） |
| `runtoy-hotkey` / `runtoy-window` 可以依赖 `windows` | 但**不应**依赖 tauri，否则 UI 换不掉 |
| `runtoy-app` 是唯一允许依赖 `tauri` 的 crate | 保住「UI 可替换」这条逃生口 |
| `runtoy-plugin-sdk` 只依赖 `serde` + `runtoy-types` | 它会被**外部插件作者**依赖，必须轻 |

> 若最终选 egui 而非 Tauri：把 `tauri` 依赖限制在 `runtoy-app` 一条规则让切换只需重写 `runtoy-app` 一个 crate（约 1–2 个文件的窗口层）。**这是本次选型里最重要的架构约束，请在 review 时守住。**

---

## 9. GitHub Actions `windows-latest` 检查清单（本机无 Rust）

逐条勾选后再宣称「可发布」：

### 工具链
- [ ] `rust-toolchain.toml` 锁定 channel（如 `stable` + 明确版本），CI 用 `dtolnay/rust-toolchain` 安装，**不依赖 runner 预装版本**
- [ ] **MSRV 与依赖冲突已核对**：工作区现为 `rust-version = "1.78"` + `windows = "0.58"`，这套组合是自洽的 ✅。但**任何升级都会打破它**：`iced 0.14` 需 **1.88**、`windows 0.101` 更高 ⚠️。**Tauri 2.13 的 MSRV 需在落地时核对**（⚠️ 未验证，若 > 1.78 则必须上调 `rust-version`）
- [ ] `cargo fmt --check` 通过
- [ ] `cargo clippy --all-targets -- -D warnings` 通过
- [ ] `cargo test --workspace` 通过（测试不得依赖真实桌面会话，见 PLAN.md 质量门禁 6）
- [ ] `cargo build --release --workspace` 通过
- [ ] **`windows` crate feature 清单已裁剪**（否则编译时间爆炸）

### Tauri 特有
- [ ] 前端依赖安装（`npm ci` / `pnpm install --frozen-lockfile`），且 **lockfile 已提交**
- [ ] `tauri-action` 或 `cargo tauri build` 能出 **便携 exe** 与 **安装包（NSIS）**
- [ ] WebView2 采用 **Evergreen 引导**（`webview2-com`/bootstrapper），而非打包完整运行时（体积）
- [ ] 产物 `target/release/runtoy.exe` 与 `ui` 资源路径在**非开发目录**下也能找到（Tauri 默认内嵌，确认 `frontendDist` 配置）
- [ ] 构建缓存：`Swatinem/rust-cache`（否则每次全量编译）

### 集成与冒烟
- [ ] `RegisterHotKey` 的**冒烟测试不能进 CI**（无交互桌面会话），只做单元测试；功能验证由用户本机进行
- [ ] 产物上传（`actions/upload-artifact`），并记录 commit SHA
- [ ] **首次跑通后记录实际耗时**，尤其是 `windows` crate + Tauri 的编译时间，用于判断是否要拆 CI 缓存

### 已知不可在 CI 验证的东西（必须明说）
| 项 | 原因 |
| --- | --- |
| 中文 IME 输入 | 需要真实输入法与交互桌面 |
| Acrylic 实际观感 | 需要 DWM 合成器 |
| 热键与前台窗口抢焦点 | 需要真实用户会话 |
| 多显示器工作区计算 | 需要多屏环境 |
| 托盘图标 | 需要 Explorer shell |

> 这些必须由用户在本机跑 CI 产物验证，**不能因为「CI 绿了」就宣称功能完成**。

---

## 10. 风险（按严重度排序）

| # | 风险 | 影响 | 缓解 |
| --- | --- | --- | --- |
| **R1** | **Tauri 透明置顶无边框窗口下中文 IME 候选窗定位/组合串渲染有问题** | 中文用户无法输入 → 产品不可用 | 第一版只做「透明窗口 + 输入框」spike，用户本机确认；失败则切 egui（逃生口已就位） |
| **R2** | 本机无 Rust，**所有编译正确性只能靠 CI 回合**，反馈周期长 | 交付速度与信心 | 严格按 PLAN.md 质量门禁自查；CI 先跑 `cargo check` 再跑全量，缩短单轮时间 |
| **R3** | **MSRV 冲突**：工作区 `rust-version = "1.78"` 与 `windows = "0.58"` 现自洽 ✅，但**引入 Tauri 2.13 后可能被打破**（其 MSRV ⚠️ 未验证） | CI 直接解析失败 | 加 Tauri 的第一件事就是核对它的 MSRV；必要时上调 `rust-version` 并在 PLAN.md 记录 |
| R4 | sidecar 每键往返导致输入延迟 | 手感差 | 高频 provider（索引/计算）留在 in-process；sidecar 只跑第三方，且加 request-id 丢弃策略 |
| R5 | `windows` crate feature 全开、或出现**第二份 `windows`**（传递依赖版本不兼容 0.58）导致编译时间成倍增加 | CI 频繁失败 / 类型不互通编译报错 | 显式 feature 列表 + `cargo tree -i windows` 守卫 + rust-cache（见 7.3/7.4） |
| R6 | Tauri 引入 Node 工具链，前后端两套构建 | CI 复杂度上升 | lockfile 提交 + `npm ci`；只保留一个前端包 |
| R7 | 二期 USN 索引需要管理员权限 | 体验倒退（原版不需要） | 二期设计时正面处理：一次性提权全盘扫描 + `ReadDirectoryChangesW` 维护增量 |

---

## 11. 待办 / 需要 lead 拍板的开放问题

| # | 问题 | 我的建议 |
| --- | --- | --- |
| 1 | 是否接受 Tauri（= 引入 Node 工具链）作为主选 | 接受。D3+D7 的收益远大于 D8 的额外成本 |
| 2 | `rust-version` 是否可从 1.78 上调 | **暂不动**：当前 1.78 + `windows 0.58` 自洽 ✅。等 Tauri 落地、核对其 MSRV 后再决定，届时一并更新 PLAN.md |
| 3 | 一期是否实现 fallback 查询 | 建议**协议留口、UI 后置**；sidecar 协议里预留 method，避免二期改协议 |
| 4 | 别名是否照抄 `> = $ : < ?? )` + `file ` | 建议照抄（✅ 已验证的官方默认表），并**额外**支持用户自定义 |
| 5 | 是否保留 `?` help 前缀 | 建议**不保留**——它不是 Command Palette 的默认别名（见 `00` 文档 6.2 的修正说明） |
