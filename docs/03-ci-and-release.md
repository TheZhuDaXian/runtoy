# 03 — CI 与发布

> 维护者：ci-release
> 适用仓库：<https://github.com/TheZhuDaXian/runtoy>
> 相关文件：`.github/workflows/ci.yml`、`.github/workflows/release.yml`、`scripts/`、`installer/`

---

## 1. 为什么 CI 在这个项目里特别重要

这台开发机上**没有 cargo、没有 rustc、没有 gh**。所以：

- 「我本地编译通过了」这句话在本项目里**不算数**，因为根本编不了。
- **GitHub Actions 是唯一的编译真相。** 一个人写的代码能不能过，只有 CI 说了算。
- 相应地，CI 本身的质量直接决定项目能不能出包 —— 这也是为什么这份文档写这么长。

与之配套的纪律：**推送前先看第 6 节的自查清单**，别把 CI 当免费编译器用。CI 回合很贵（Windows runner 尤其贵），而且一个格式错误会把你真正的编译错误盖住。

---

## 2. 现状速览

| 项 | 值 |
| --- | --- |
| 仓库 | <https://github.com/TheZhuDaXian/runtoy> |
| 默认分支 | `main` |
| 远端已有内容 | 1 个初始提交 `8e1c9f6 Initial commit`，只含 `LICENSE` |
| 构建平台 | GitHub Actions `windows-latest` |
| 目标架构 | x64 单架构（不做 matrix） |
| UI 技术栈 | Tauri 2.x（前端 + WebView2） |
| CI 工作流 | `.github/workflows/ci.yml`，push / PR / 手动 |
| 发布工作流 | `.github/workflows/release.yml`，`v*` tag / 手动 |
| 产物 | 便携 zip + NSIS 安装包 + SHA256SUMS |

> 注意：`docs/PLAN.md` 第 7 节里提到的文件名是 `build.yml`，**实际落地的是 `ci.yml`**。以本文件为准。

---

## 3. 仓库与首次推送

### 3.1 仓库已经建好了，不要再去建

用户已经在 GitHub 上建好仓库并 clone 到本地了。本节只讲**怎么把工作区里的东西推上去**，不讲建仓库。

### 3.2 本机网络排查（先看这一节，否则 push 一定失败）

**现象**：任何 `git fetch` / `git push` 都报

`@
Failed to connect to 127.0.0.1 port 7897
`@

**原因**：这台机器的**全局** git 配置里设了

`@
http.proxy  = http://127.0.0.1:7897
https.proxy = http://127.0.0.1:7897
`@

但那个本地代理端口（Clash / Mihomo 之类的代理软件）**当前没在运行**，于是 git 把所有网络请求发给一个没人监听的端口。

**修法 A（推荐，只对本仓库生效，不动全局）**

`@powershell
cd E:\Documents\Code\Runtoy
git config --local http.proxy ''
git config --local https.proxy ''
`@

这两条只写进 `.git/config`，不影响这台机器上任何别的仓库。lead 已经对本仓库做过这个覆盖。

**修法 B（如果你之后长期用代理）**
把代理软件启动起来，让 127.0.0.1:7897 真的在监听；或者确认代理软件的真实端口，然后改正配置。

> ⚠️ **不要用 `git config --global` 去动用户的全局代理设置。** 那是用户的机器级配置，改坏了会影响所有项目，也不在本次任务的授权范围内。

**顺带一提**：这个坑只影响 **git 的网络操作**。GitHub Actions 跑在 GitHub 自己的机器上，跟本机代理毫无关系。

### 3.3 首次推送完整命令序列

`@powershell
# 0) 先确认环境：在仓库根目录、在 main 分支、远端指向正确
cd E:\Documents\Code\Runtoy
git status
git branch --show-current          # 期望输出 main
git remote -v                      # 期望 origin 指向 https://github.com/TheZhuDaXian/runtoy.git

# 1) 如果上面第 0 步报代理错，先执行 3.2 的修法 A
git config --local http.proxy ''
git config --local https.proxy ''

# 2) 看看这次到底会提交哪些文件（重要！见下方警告）
git add -A
git status --short

# 3) 提交
git commit -m "chore: workspace skeleton, CI and release pipeline"

# 4) 推送并建立跟踪关系
git push -u origin main
`@

**关于第 4 步的认证**：本机装了 Git Credential Manager。第一次 `git push` 会弹出浏览器让你登录 GitHub；登录一次之后凭据会被缓存，后面就不用再登了。**不要**手工往 `.git/config` 里塞 token，也不要写成 `https://user:token@github.com/...` 这种形式。

**⚠️ 第 2 步必须真的看一眼 `git status --short` 的输出。** 工作区里有不该进版本库的东西，至少包括：

| 路径 | 说明 |
| --- | --- |
| `target/` | Rust 构建产物，几百 MB，绝对不能提交 |
| `dist/` | 打包产物（便携 zip / 安装包），不能提交 |
| `node_modules/` | 前端依赖 |
| `research-tmp/` | arch-research 的调研素材，内容很多，是否入库由 lead 定 |
| `*.log`、`.env` | 日志与本地配置 |

这些东西要靠根 `.gitignore` 挡住，而 `.gitignore` 归 **infra-core** 维护（见 `docs/PLAN.md` 第 4 节）。**如果 `git status` 里看到了 `target/` 或 `dist/`，先停下来找 infra-core 补 `.gitignore`，别 `git add -A` 直接推。** 一旦把 `target/` 推上去，git 历史会被撑爆，清理起来很麻烦。

### 3.4 之后的日常推送

`@powershell
git add -A
git commit -m "feat(indexer): scan UWP packages"
git push
`@

推上去之后 CI 自动跑。分支连着推多次时，`concurrency` 会取消掉上一次还没跑完的运行，不浪费额度。

---

## 4. 仓库权限设置

在 GitHub 网页上确认这几项：

| 位置 | 设置 | 为什么 |
| --- | --- | --- |
| Settings → Actions → General → Actions permissions | **Allow all actions and reusable workflows** | 要用 `actions/checkout`、`dtolnay/rust-toolchain`、`Swatinem/rust-cache`、`tauri-apps/tauri-action`、`softprops/action-gh-release` |
| Settings → Actions → General → Workflow permissions | 保持 **Read repository contents**（推荐） | 发布权限由 workflow 文件自己声明，见下 |
| Settings → Actions → General → Workflow permissions | ☐ Allow GitHub Actions to create and approve pull requests | 本项目当前不需要 |
| Settings → Branches → Branch protection rules | 建议给 `main` 开启，required status check 勾 **CI / rust gates** | 防止 red 的代码直接进 main |

**关于 Workflow permissions**：`release.yml` 里已经写了

`@yaml
permissions:
  contents: write
`@

工作流里声明的权限会覆盖仓库的默认设置，所以**即使仓库默认是 Read-only，发布也能成功**。推荐就保持 Read-only 默认值 —— 工作流自己声明需要什么，比给所有工作流都开写权限更安全。

> 如果发布那一步报 `403 Resource not accessible by integration`，基本就是这个环节的问题：检查 `release.yml` 的 `permissions:` 块还在不在、有没有被误删。

不需要在任何地方配置 secrets：`GH${{ secrets.GITHUB_TOKEN }}` 由 GitHub 自动注入。

---

## 5. CI 流水线（`ci.yml`）

### 5.1 触发

| 事件 | 说明 |
| --- | --- |
| `push` 到 `main` | 主分支每次提交都跑 |
| `pull_request` | 所有 PR 都跑 |
| `workflow_dispatch` | 网页上手动点 Run workflow |

### 5.2 分两段跑，以及为什么

| Job | 内容 | 是否必须绿 |
| --- | --- | --- |
| `rust` | 编译 + 格式 + clippy + 测试 + release 构建 | **必须绿** |
| `plugins` | 逐个编译 `plugins/*/Cargo.toml` | 否（`continue-on-error: true`） |
| `frontend` | 前端构建 | 仅在 `tauri_found == 'true'` 时跑 |

**第一段（`rust`）的顺序是刻意排的：**

`@
Gate 0  cargo check --workspace --all-targets
Gate 1  cargo fmt --all -- --check
Gate 2  cargo clippy --workspace --all-targets -- -D warnings
Gate 3  cargo test --workspace --all-targets
Gate 4  cargo build --workspace --release
`@

把 `cargo check` 放在**最前面**，是因为本机没有 Rust、CI 回合很贵：真正的类型错误 / 依赖错误应该第一个暴露，而不是先花两分钟报一个缩进不对。同理 `fmt` 放在 `clippy` 前面 —— 格式问题一眼能改，clippy 问题要逐个看。

**第二段（`frontend` / Tauri）可能整段跳过。** `ui/` 和 `tauri.conf.json` 由 app-shell 负责，还没落地的时候：

- `scripts/detect-tauri.ps1` 输出 `tauri_found=false`
- `frontend` job 的 `if` 不成立，直接 skipped
- 第一段的 `rust` 照常跑，**不会因为「还没有 UI」而变红**

这是有意设计的：项目现在是**边写边集成**的状态，不能因为一个子系统没写完就让所有人的 CI 红成一片。

### 5.3 Tauri 的前端为什么必须先构建

Tauri 的 build script（`tauri-build`）在**编译期**就会检查 `tauri.conf.json` 里 `build.frontendDist` 指向的目录是否存在，不存在直接编译失败。而 `tauri.conf.json` 里的 `beforeBuildCommand` 是在 `tauri build` 那个阶段才跑的 —— 它救不了 `cargo check`。

所以流水线里显式跑 `scripts/prepare-frontend.ps1`：探测前端目录 → 找到 `package.json` → 按锁文件选 `npm ci` / `pnpm` / `yarn` → `npm run build`。没有前端项目时它是个空操作，退出码 0。

### 5.4 产物在哪看

`rust` job 跑完，网页上直接能看：

- **构建日志**：Actions → 选一次运行 → 左侧点 job 名 → 展开每一步
- **`target/release` 里有什么**：最后一步 `What got built` 会打一张表
- **摘要**：这次运行页面最上方的 `Summary`

`ci.yml` **不上传产物** —— 每次 push 都存一份几百 MB 的 exe 太浪费。要产物请走发布流程（第 7 节）。

---

## 6. 本地怎么自查（没有编译器的情况下）

### 6.1 `scripts/check.ps1`

和 CI 等价的本地门禁检查：

`@powershell
pwsh -NoProfile -File .\scripts\check.ps1
`@

行为：

- **先探测 `cargo`。探测不到就打印一段说明并 `exit 0`** —— 本机没装 Rust 是**预期状态，不是错误**，所以不会给你一个红的退出码。
- 探测到了就按 Gate 1~4 全跑一遍，最后打一张汇总表；任何一道红了退出码 1。
- 可选参数：`-SkipFmt` / `-SkipClippy` / `-SkipTest` / `-SkipBuild` / `-FailFast`

`@powershell
# 只关心能不能编过，别浪费时间跑测试
pwsh -NoProfile -File .\scripts\check.ps1 -SkipTest -FailFast
`@

### 6.2 `clippy -D warnings` 团队自查清单

`-D warnings` 把**任何** warning 变成 error。下面这些是最常见的，写代码时顺手避开，能省掉一整轮 CI。

**必须先看的几类**

| 警告 | 典型场景 | 怎么修 |
| --- | --- | --- |
| `unused_imports` | `use` 了但没用 | 删掉；如果只为 trait 生效，改用 `use ... as _;` |
| `unused_variables` | 参数没用上 | 改成 `_name` |
| `dead_code` | 私有函数/字段没人用 | 删掉，或加 `#[allow(dead_code)]` 并写明理由 |
| `needless_return` | 函数末尾的 `return x;` | 改成 `x` |
| `let_and_return` | `let y = f(); y` | 直接 `f()` |
| `clone_on_copy` | 对 `Copy` 类型调 `.clone()` | 直接复制 |
| `redundant_clone` | 克隆了却没再用原值 | 去掉 `.clone()` |
| `needless_borrow` | 多写了一层 `&` | 去掉 `&` |
| `redundant_field_names` | `Foo { a: a }` | 写成 `Foo { a }` |
| `single_char_pattern` | `split("a")` | 改成 `split('a')` |

**容易忽略的几类**

| 警告 | 怎么修 |
| --- | --- |
| `derivable_impls` | 手写 `impl Default` 能换成 `#[derive(Default)]` 就换掉 |
| `manual_strip` | `if s.starts_with(x) { &s[x.len()..] }` → `s.strip_prefix(x)` |
| `needless_range_loop` | `for i in 0..v.len() { v[i] }` → `for x in &v` |
| `ptr_arg` | `&Vec<T>` → `&[T]`；`&String` → `&str` |
| `len_zero` | `x.len() == 0` → `x.is_empty()` |
| `new_without_default` | 有 `new()` 没 `Default`，补一个 |
| `collapsible_if` / `collapsible_else_if` | 合并嵌套 `if` |
| `too_many_arguments` | 参数超过 7 个，收成一个结构体 |
| `doc_markdown` | 文档注释里的类型名要加反引号 |
| `missing_safety_doc` | `unsafe fn` 必须写 `# Safety` 段 |
| `uninlined_format_args` | `format!("{}", x)` → `format!("{x}")` |
| `redundant_closure` | `.map(|x| f(x))` → `.map(f)` |
| `field_reassign_with_default` | 先 `Default::default()` 再逐字段赋值 → 改成结构体字面量 |

**`#[allow(...)]` 的使用纪律**：不禁止用，但**必须在同一行或上一行写清楚为什么**，例如

`@rust
// 这个字段由 serde 反序列化写入，代码里读不到，clippy 看不出来。
#[allow(dead_code)]
#[serde(default)]
pub theme: Theme,
`@

没有理由的 `#[allow]` 会在 review 时被打回。

### 6.3 格式（`fmt`）

`cargo fmt --all -- --check` 会因为**任何一个人**写的代码没格式化而失败。这是**预期内**的 —— CI 本来就用来暴露问题。

本地修法（有 cargo 的机器上）：

`@powershell
cargo fmt --all
`@

**本机没有 cargo**，所以推之前只能：读 CI 报错里的 `文件:行号`，手动对照 `rustfmt.toml` 改。常见的几条：

- 4 空格缩进，不用 Tab
- 行宽上限（看 `rustfmt.toml` 里的 `max_width`，默认 100）
- 行尾不留空格
- `use` 分组排序
- 函数参数跨行时最后一个后面加尾逗号
- `{` 不换行，`}` 单独一行

实在拿不准就**先推**，让 CI 用 Gate 1 告诉你要改哪儿 —— 反正 Gate 0（编译）会先跑，如果编译过了只是格式问题，那就只是格式问题。

### 6.4 便携包本地试打

`@powershell
pwsh -NoProfile -File .\scripts\build-portable.ps1
`@

同样先探测 `cargo`，没有就提示并 `exit 0`（不产包、不报错）。有 cargo 时会 `cargo build --workspace --release`，再到 `target/release` 里找主程序 exe，铺 `dist/Runtoy-<version>-x64-portable/`，压 zip，**最后解压回来验一遍里面确实有那个 exe** —— 绝不会静默产出一个空壳 zip。

---

## 7. 发布流水线（`release.yml`）

### 7.1 触发

| 事件 | 行为 |
| --- | --- |
| `push` tag `v*`（如 `v0.1.0`） | 自动构建 + 自动发布 Release |
| `workflow_dispatch` 手动 | 同样出包；`version` 留空则用根 `Cargo.toml` 的版本，tag 不存在时在**当前 commit** 上建 Release |

同一个 ref 不会并发发布（`cancel-in-progress: false`），免得两半产物互相覆盖。

### 7.2 流程

`@
package  job（windows-latest）
  checkout (fetch-depth: 0)
  → 装 Rust stable + rustfmt + clippy
  → setup-node
  → 解析版本号（scripts/resolve-version.ps1）
  → 探测 Tauri 布局（scripts/detect-tauri.ps1）
  → 前端构建（scripts/prepare-frontend.ps1）
  → cargo build --workspace --release
  → tauri-apps/tauri-action@v1   args: --bundles nsis
  → 收集产物（scripts/collect-tauri-artifacts.ps1）
  → 生成 SHA256SUMS.txt
  → upload-artifact

publish  job（ubuntu-latest）
  download-artifact
  → softprops/action-gh-release@v2
`@

**版本号解析优先级**（全部在 `scripts/resolve-version.ps1` 里，本地和 CI 用同一份逻辑）：

1. `workflow_dispatch` 手填的 `version`
2. `v*` tag 名
3. 根 `Cargo.toml` 的 `[workspace.package] version`（其次 `[package] version`）
4. `cargo metadata`
5. 全都没有 → **直接报错**，绝不给一个编出来的版本号

### 7.3 产物命名

| 文件 | 说明 |
| --- | --- |
| `Runtoy-<version>-x64-portable.zip` | 便携版，exe + `PORTABLE-README.txt`，解压即用 |
| `Runtoy-<version>-x64-setup.exe` | NSIS 安装包 |
| `SHA256SUMS.txt` | 上面两个的 SHA256 |

全部带版本号。`softprops/action-gh-release` 配了 `fail_on_unmatched_files: true`：三个文件少任何一个，**这一步直接红**，不会发出一个缺胳膊少腿的 Release。

### 7.4 打 tag 发版（完整命令）

`@powershell
cd E:\Documents\Code\Runtoy

# 1) 确认工作区干净、在 main 上、和远端同步
git status
git branch --show-current
git pull

# 2) 确认根 Cargo.toml 里的版本号就是你要发的版本
#    例如 [workspace.package] version = "0.1.0"
#    这里必须是 0.1.0，tag 也必须是 v0.1.0，两者要一致

# 3) 打 tag（附注 tag，带说明）
git tag -a v0.1.0 -m "Runtoy 0.1.0"

# 4) 推 tag —— 必须显式推，git push 默认不推 tag
git push origin v0.1.0

# 5) 到网页上看进度：
#    https://github.com/TheZhuDaXian/runtoy/actions
#    跑完之后 Release 在：
#    https://github.com/TheZhuDaXian/runtoy/releases
`@

**打错了想重来**：

`@powershell
# 删本地 tag
git tag -d v0.1.0
# 删远端 tag（发布流程会因此重新跑）
git push origin :refs/tags/v0.1.0
`@

> 已经发出去的 Release 要先在网页上删掉，否则重建时会往里追加资产。

**预发布版本**：tag 写成 `v0.2.0-rc1`，`release.yml` 会自动把它标成 **prerelease**（判断逻辑是版本号里有没有 `-`）。

### 7.5 手动触发（不打 tag 也能出包）

网页 → Actions → 左侧选 **Release** → 右上 **Run workflow** → 分支选 `main` → `version` 可以留空（用 `Cargo.toml` 的版本），也可以填 `0.1.0` → Run。

适合：tag 还没想好、想先看看能不能出包、或者验证打包链路。手动触发的运行同样会创建/更新 Release。

---

## 8. Actions 产物在哪下载

**方式一：从 Release 下载（用户视角，推荐）**

<https://github.com/TheZhuDaXian/runtoy/releases> → 点开对应版本 → 拉到下面 **Assets** → 点文件名。

**方式二：从某一次运行下载（开发视角）**

Actions → 点开某次运行 → 页面**最下方**的 **Artifacts** 区域 → `runtoy-dist`。

- 下载下来是个 zip，解开里面是 `Runtoy-<version>-x64-portable.zip` / `Runtoy-<version>-x64-setup.exe` / `SHA256SUMS.txt`
- 保留 **14 天**（`retention-days: 14`），过期就没了，要长期保存请走 Release
- 需要登录 GitHub 才能下载（私有仓库还要有读权限）

`ci.yml` 不上传产物，所以**不是每次 push 都有 artifacts** —— 只有发 tag 或手动跑 Release 才有。

---

## 9. 安装包方案：为什么是 NSIS

### 9.1 候选对比

| 方案 | 依赖 | 优点 | 缺点 | 结论 |
| --- | --- | --- | --- | --- |
| **Tauri 内置 NSIS**（`--bundles nsis`） | Tauri CLI 自动下载 makensis，**无需 choco** | 与 Tauri 一体、零额外配置、逐用户安装不弹 UAC | 定制能力弱于手写 .nsi | ✅ **采用** |
| Tauri 内置 WiX（`--bundles msi`） | 要额外拉 WiX 工具链 | 企业环境 MSI 更受青睐 | 多一套下载，逐用户安装体验差，体积大 | ❌ 不做（一期只要一个安装包） |
| 手写 WiX（candle/light） | 要自己写 `.wxs`，手维护组件 ID | 完全可控 | XML 冗长、组件 ID 要手工维护、容易漏文件 | ❌ 太重 |
| cargo-wix | 要 **本地有 cargo** | 与 cargo 集成 | **本机没有 cargo**，直接出局 | ❌ 不适用 |
| Inno Setup（`choco install innosetup`） | choco + 网络 | 脚本简单、中文支持好 | 多一个 choco 依赖 | 🔶 兜底，见 9.3 |

### 9.2 为什么选 NSIS

1. **它是 Tauri 的官方路径。** `tauri build --bundles nsis` 直接产出安装包，官方 `tauri-apps/tauri-action@v1` 已经把这个流程包装好了。用户明确要求「不要自己手搓 Tauri 打包流程」，NSIS 正是最贴合这条要求的选择。
2. **不需要 `choco install`。** NSIS 的 `makensis` 由 Tauri CLI 自己下载，少一个可能失败的环节，也少一处需要做幂等的地方。
3. **逐用户安装，不弹 UAC。** 对一个用 Win+Alt+Space 唤起的小工具来说，装一次不应该要求管理员权限。
4. **和 `tauri.conf.json` 里的产品信息天然一致** —— 名字、版本、图标、发布者都在同一个地方配，不会出现「exe 叫这个、安装包叫那个」。

**只在 x64 上打 NSIS 包**：`tauri-action` 的 `args` 写 `--bundles nsis`，架构就是 runner 本身（x64），不做 matrix（用户拍板）。

### 9.3 兜底方案：Inno Setup（已经准备好了，但 CI 默认不用）

万一 NSIS 这条路走不通（典型情况：runner 下载 makensis 被网络卡住，或者需要更细的安装器定制），仓库里已经有一套**可以直接用的 Inno Setup 方案**：

| 文件 | 作用 |
| --- | --- |
| `installer/runtoy-setup.iss` | Inno Setup 脚本，参数从环境变量读（`RUNTOY_APP_VERSION` / `RUNTOY_STAGE_DIR` / `RUNTOY_OUTPUT_DIR` / `RUNTOY_APP_EXE`） |
| `scripts/build-installer.ps1` | 找 `ISCC.exe` → 找不到就 `choco install innosetup`（幂等）→ 编译 → 校验产物 |

**切过去的方法**：把 `release.yml` 里 `tauri-action` 那一步的 `args` 从 `'--bundles nsis'` 改成 `'--no-bundle'`（让 Tauri 只编 exe、不打包），然后在 `Collect release assets` 之前插一步：

`@yaml
- name: Build installer (Inno Setup fallback)
  run: ./scripts/build-installer.ps1 -Version '${{ steps.ver.outputs.version }}'
`@

这套方案**已经考虑了「工具没装成功」的情况**，每一条都会让 workflow 明确变红，不会静默产出一个空包：

- 找不到 `ISCC.exe` 且本机没有 choco → 抛错退出
- choco 装了但依然找不到 `ISCC.exe` → 抛错退出
- `ISCC` 返回 0 却没产出文件 → 抛错退出
- 产出的文件小于 100 KB → 抛错退出

.choco 那一步是幂等的：已经装过时 `choco install` 会直接返回成功，重复执行没有副作用。

---

## 10. 怎么验证 workflow 语法

本机没有 cargo，也没有 GitHub Actions 的运行环境，所以 workflow 的语法错误只能在推送前用下面三种办法兜。

### 10.1 人工 checklist（最快，推荐每次都过一遍）

**YAML 结构**

- [ ] 缩进**只用空格**，绝不用 Tab
- [ ] 顶层键顺序：`name` → `on` → `concurrency` → `permissions` → `env` → `jobs`
- [ ] 每个 job 都有 `runs-on`
- [ ] `steps` 每一项都以 `- name:` 或 `- uses:` 开头
- [ ] 多行 `run: |` 下面的内容**比 `run` 多缩进**
- [ ] `path: |` / `files: |` 这种多值块每行一个

**表达式**

- [ ] 所有 `${{ ... }}` 都在值的位置，且**没有**被单引号包住（`'${{ x }}'` 不会被展开）
- [ ] 需要上下文对象时写了 `${{ github.ref }}`，不是 `github.ref`
- [ ] `if:` 里比较字符串时两边都是单引号：`if: steps.x.outputs.y == 'true'`
- [ ] 没有把 `${{ }}` 和 shell 变量语法搞混（`$VAR` / `$env:VAR` 是 shell 的事，跟 Actions 表达式无关）

**PowerShell 步骤**

- [ ] 所有 PowerShell 步骤都用了 `shell: pwsh`（本文两个 workflow 都在 job 级写了 `defaults.run.shell: pwsh`）
- [ ] 访问环境变量用 `$env:NAME`，**不要**用 `$NAME`
- [ ] 往 `$GITHUB_OUTPUT` 写东西用 `>>` 追加，不要用 `>` 覆盖
- [ ] 反引号、`$`、括号在引号里没有歧义

**动作**

- [ ] 用到的 action 版本号真实存在（本文用：`checkout@v4`、`setup-node@v4`、`rust-cache@v2`、`upload-artifact@v4`、`download-artifact@v4`、`action-gh-release@v2`、`tauri-action@v1`、`dtolnay/rust-toolchain@stable`）
- [ ] `needs` 引用的 job 名拼写一致
- [ ] `steps.<id>.outputs.<name>` 里的 `id` 真的在**同一个 job** 里定义过

### 10.2 `act`（只能验证 Linux 部分，别抱太大期望）

`@powershell
choco install act-cli -y
act -l                      # 列出能跑的工作流
act pull_request -n         # 干跑，不实际执行
`@

**必须知道的限制**：`act` 用 Docker 跑 **Linux** 镜像，`runs-on: windows-latest` 它**根本不支持**。所以对本项目来说 `act` 只能：

- 帮你检查 YAML 能不能被解析
- 帮你检查 `needs` / `if` 这些静态结构
- **不能**验证 `cargo`、PowerShell、NSIS 那一步到底能不能跑通

真要用 `act`，也只用 `-n`（dry run），别指望它替代真 CI。

### 10.3 `actionlint`（最靠谱的静态检查，强烈推荐）

`@powershell
choco install actionlint -y
actionlint .github/workflows/ci.yml .github/workflows/release.yml
`@

`actionlint` 会检查 `${{ }}` 上下文是否合法、`needs` 依赖是否存在、`inputs` 拼写、shell 引用等一大堆 `act` 查不出来的问题。推之前跑一遍，能挡掉绝大部分低级错误。

> 如果 choco 不可用，直接下 `actionlint` 的 Windows release 二进制解压到 PATH 里也一样用。

### 10.4 最后一道：先推一个**空跑**的 PR

不放心的话，先建一个只改注释的分支推上去开 PR，看 CI 有没有正常触发、job 名对不对、skipped 的 job 是不是真的 skipped。这一步不花额外成本 —— CI 本来就会跑。

---

## 11. 常见 CI 失败排查表

| 报错 / 症状 | 根因 | 怎么修 |
| --- | --- | --- |
| `error: failed to load manifest for workspace member` | 根 `Cargo.toml` 的 `members` 里有个路径不存在 | 让 infra-core 核对 members；新 crate 要先落地再登记 |
| `no such command: fmt` 或 `no such command: clippy` | 没装 rustup 组件 | workflow 里已有 `rustup component add rustfmt clippy`；如果还报，说明 `rust-toolchain.toml` 换了工具链，检查那一步有没有跑 |
| `error: failed to parse manifest` / edition 相关 | 用了更新的 edition 或新语法 | 统一 edition 2021，见 `docs/PLAN.md` 第 5 节 |
| Gate 1 报 `Diff in ...` | 代码没格式化 | 有 cargo 的机器上 `cargo fmt --all`；没有就照 `文件:行号` 手改，见 6.3 |
| Gate 2 报一堆 warning | `-D warnings` 放大了所有警告 | 见 6.2 的自查清单 |
| `error: package ... requires rustc 1.92` | 工具链比 MSRV 旧 | `rust-toolchain.toml` 里钉的是 1.92.0；workflow 已用 `rustup show` 让它生效。如果还报，看 `rustup show active-toolchain` 的输出 |
| Gate 2 报 `unused_imports` | 跨 crate 改签名后 import 没跟着改 | 删掉或补上相应的 `use` |
| `link.exe not found` / MSVC 相关 | 工具链装成了 GNU ABI | `dtolnay/rust-toolchain@stable` 默认就是 MSVC；检查有没有被 `rust-toolchain.toml` 覆盖成别的 |
| `The frontendDist configuration is set to ... but this path doesn't exist` | 前端产物没构建，`tauri-build` 在编译期就报错 | 确认 `prepare-frontend.ps1` 那一步跑过了；检查 `ui/` 是否有 `package.json` 和 `build` 脚本 |
| `npm ERR! could not determine executable to run` / `npm ci` 失败 | 锁文件和 `package.json` 不一致 | 本地重新 `npm install` 生成锁文件再提交 |
| `Cannot find module '@tauri-apps/cli'` | 前端依赖没装 | 检查 `setup-node` 和安装那一步 |
| NSIS 打包失败 / 下载 makensis 超时 | 网络问题 | 重跑一次；多次失败就切 9.3 的 Inno Setup 兜底 |
| `Resource not accessible by integration` / `403` | 缺 `permissions: contents: write` | 检查 `release.yml` 顶部的 `permissions` 块；见第 4 节 |
| `fail_on_unmatched_files` 报红 | 三个资产没全产出来 | 手工跑一次 Release 工作流，看 `dist/` 里到底有什么 |
| 测试本地过、CI 挂 | 测试依赖真实桌面（建窗口 / 注册全局热键） | runner 没有交互式桌面；把测试改成纯逻辑，或挪到 windows 专属 feature 后面 |
| 整个 workflow 不触发 | `on:` 写错，或者改了 tag 触发却在推分支 | 检查 `on:` 块；tag 要用 `git push origin v0.1.0` 显式推 |
| `Unexpected value 'xxx'` / workflow 文件红叉 | YAML 语法错（常见：Tab 缩进） | 跑 10.3 的 `actionlint` |
| `Invalid workflow file ... unexpected end of the stream` | 缩进错位导致结构塌了 | 同上 |
| 本机 `git push` 超时 / `Failed to connect to 127.0.0.1 port 7897` | 全局代理指向没启动的本地端口 | 见 3.2，用 `git config --local http.proxy ''` |

---

## 12. 脚本清单

| 脚本 | 作用 | 没装 cargo 时 |
| --- | --- | --- |
| `scripts/check.ps1` | 本地跑 CI 等价门禁 | 提示后 `exit 0` |
| `scripts/build-portable.ps1` | 打便携 zip | 提示后 `exit 0` |
| `scripts/build-installer.ps1` | 打 Inno Setup 安装包（兜底方案） | 提示后 `exit 0` |
| `scripts/resolve-version.ps1` | 解析版本号，输出一行 | 正常工作（不依赖 cargo） |
| `scripts/detect-tauri.ps1` | 探测 Tauri 项目 / 前端目录位置 | 正常工作 |
| `scripts/prepare-frontend.ps1` | 装前端依赖 + 构建前端 | 正常工作（只看有没有 npm） |
| `scripts/collect-tauri-artifacts.ps1` | 收集 tauri-action 产物成 dist/ | 需要已有构建产物，否则报错 |

**为什么「没装 cargo 就 `exit 0`」而不是报错**：本机没 Rust 是这个项目的**既定事实**（`docs/PLAN.md` 约束 1），不是异常。让这些脚本在没有工具链时以 0 退出，用户和 CI 才能安全地在任何机器上无脑调用它们而不炸；同时它们会打印清晰的提示，不会让人误以为「打好了」。

---

## 13. 已知风险与未验证事项

写这份文档时，**没有任何一个 workflow 真正在 GitHub Actions 上跑过**（本机没 gh CLI，也没有执行过 push）。以下是明确没被验证过的部分：

1. **`.github/workflows/*.yml` 从未在真实 Actions 上执行过。** 语法靠人工 checklist + `actionlint` 保证，但没跑过就是没跑过。
2. **`tauri-action@v1` 的行为细节未验证。** 用的是官方 action 的官方参数（`projectPath` / `args` / `uploadUpdaterJson` / `uploadWorkflowArtifacts` / `workflowArtifactNamePattern` / `retryAttempts`），但它们的组合效果没有实测。
3. **`scripts/collect-tauri-artifacts.ps1` 里的产物路径是推测的。** 它按 `bundle/nsis/*.exe` 和 `release/*.exe` 搜索，这是 Tauri 2 的惯例路径，但没有一次真实构建验证过。第一次发布时如果这一步红了，先看它打印的候选列表再改搜索条件。
4. **`detect-tauri.ps1` 的探测顺序是推测的。** Tauri 项目最终落在 `crates/runtoy-app/` 还是 `src-tauri/` 还没定，脚本对两者都做了处理，但真正的落点要等 app-shell 交付。
5. **Tauri 的 MSRV 已经核实为 1.92**（Tauri 2.13 要求 1.92、windows 0.62 要求 1.82），根 `Cargo.toml` 的 `rust-version` 和 `rust-toolchain.toml` 都已按 1.92 落地。workflow 里没有写死版本号：`dtolnay/rust-toolchain@stable` 只负责装 rustup，真正生效的版本由 `rust-toolchain.toml` 决定。**如果以后 infra-core 再调 MSRV，workflow 不需要改。**
6. **`scripts/*.ps1` 没有在装了 cargo 的机器上跑过。** 它们的「没有 cargo」分支（`exit 0`）是在本机唯一验证过的路径；有 cargo 的分支完全没执行过。
7. **NSIS 的 makensis 下载在 GitHub runner 上会不会超时未验证。**