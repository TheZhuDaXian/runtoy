#Requires -Version 7.0
<#
.SYNOPSIS
    在本地跑一遍和 GitHub Actions CI 等价的门禁检查。

.DESCRIPTION
    对应 .github/workflows/ci.yml 的四个 Gate，顺序一模一样：

        Gate 1  cargo fmt --all -- --check
        Gate 2  cargo clippy --workspace --all-targets -- -D warnings
        Gate 3  cargo test --workspace --all-targets
        Gate 4  cargo build --workspace --release

    重要：这台开发机上默认**没有** cargo / rustc。脚本会先探测，探测不到就打印
    一段清晰的说明并以**退出码 0** 结束 —— 这不是错误，只是本机跑不了。真正的
    编译结果只有 GitHub Actions 说了算。

    探测到 cargo 时，四道门禁全跑一遍，最后打印汇总表；任何一道红了，退出码就是 1。

.PARAMETER SkipFmt
    跳过 Gate 1（格式检查）。

.PARAMETER SkipClippy
    跳过 Gate 2（clippy）。

.PARAMETER SkipTest
    跳过 Gate 3（单元测试）。

.PARAMETER SkipBuild
    跳过 Gate 4（release 构建）。只想过一遍快速门禁时用。

.PARAMETER FailFast
    第一道门禁失败就立刻停下，不跑后面的。

.EXAMPLE
    pwsh -NoProfile -File .\scripts\check.ps1

.EXAMPLE
    pwsh -NoProfile -File .\scripts\check.ps1 -SkipBuild -FailFast

.NOTES
    维护者：ci-release。改命令行参数时同步改 docs/03-ci-and-release.md。
#>
[CmdletBinding()]
param(
    [switch]$SkipFmt,
    [switch]$SkipClippy,
    [switch]$SkipTest,
    [switch]$SkipBuild,
    [switch]$FailFast
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$repoRoot = Split-Path -Parent $PSScriptRoot
if (-not $repoRoot) { $repoRoot = (Get-Location).Path }
$manifest = Join-Path $repoRoot 'Cargo.toml'

function Write-Section {
    param([string]$Text)
    Write-Host ''
    Write-Host ('=' * 74) -ForegroundColor DarkGray
    Write-Host $Text -ForegroundColor Cyan
    Write-Host ('=' * 74) -ForegroundColor DarkGray
}

# ---------------------------------------------------------------------------
# 0. 前置检查：cargo 在不在
# ---------------------------------------------------------------------------
$cargo = Get-Command 'cargo' -CommandType Application -ErrorAction SilentlyContinue
if (-not $cargo) {
    Write-Host ''
    Write-Host '  ############################################################' -ForegroundColor Yellow
    Write-Host '  #                                                          #' -ForegroundColor Yellow
    Write-Host '  #   本机没有找到 cargo，本地门禁检查跳过。                 #' -ForegroundColor Yellow
    Write-Host '  #   这不是失败，退出码 0。                                 #' -ForegroundColor Yellow
    Write-Host '  #                                                          #' -ForegroundColor Yellow
    Write-Host '  ############################################################' -ForegroundColor Yellow
    Write-Host ''
    Write-Host '  这台机器按项目约定不安装 Rust 工具链（docs/PLAN.md 约束 1）。' -ForegroundColor Gray
    Write-Host '  编译 / 测试 / 格式 / clippy 的唯一真相在 GitHub Actions：' -ForegroundColor Gray
    Write-Host ''
    Write-Host '      https://github.com/TheZhuDaXian/runtoy/actions' -ForegroundColor White
    Write-Host ''
    Write-Host '  推送之后到上面那个页面看 CI 结果就行。' -ForegroundColor Gray
    Write-Host ''
    Write-Host '  如果你确实想在本机跑（另一台机器 / 新装的开发机）：' -ForegroundColor Gray
    Write-Host '      1. 装 rustup:  https://rustup.rs' -ForegroundColor Gray
    Write-Host '      2. rustup default stable' -ForegroundColor Gray
    Write-Host '      3. rustup component add rustfmt clippy' -ForegroundColor Gray
    Write-Host '      4. 重新执行本脚本' -ForegroundColor Gray
    Write-Host ''
    exit 0
}

if (-not (Test-Path -LiteralPath $manifest)) {
    Write-Host ''
    Write-Host "找不到根 Cargo.toml：$manifest" -ForegroundColor Red
    Write-Host '如果你在错误的目录下运行脚本，请改用 -File <仓库路径>\scripts\check.ps1。' -ForegroundColor Red
    Write-Host '如果根 Cargo.toml 还没落地（infra-core 负责），等它写完再跑。' -ForegroundColor Yellow
    exit 1
}

Write-Section "Runtoy 本地门禁检查  (仓库: $repoRoot)"
foreach ($probe in @(@('cargo', 'cargo -V'), @('rustc', 'rustc -Vv'))) {
    $exe = Get-Command $probe[0] -CommandType Application -ErrorAction SilentlyContinue
    if ($exe) {
        $ver = & $exe.Source --version
        Write-Host ("  {0,-8} {1}" -f $probe[0], $ver) -ForegroundColor DarkGray
    }
}

# rustfmt / clippy 是 rustup 的组件，漏装的话 Gate 1/2 会报 "no such command"，
# 那种报错很难看出根因，所以先单独探一次。
$missingComponents = @()
foreach ($pair in @(@('rustfmt', @('fmt', '--version')), @('clippy', @('clippy', '--version')))) {
    $componentName = $pair[0]
    $componentArgs = $pair[1]
    # $args 是 PowerShell 的自动变量，不能当普通变量用，所以叫 componentArgs。
    & cargo @componentArgs 6> $null
    if ($LASTEXITCODE -ne 0) { $missingComponents += $componentName }
}
if ($missingComponents.Count -gt 0) {
    Write-Host ''
    Write-Host "  缺少 rustup 组件：$($missingComponents -join ', ')" -ForegroundColor Yellow
    Write-Host "  修法：rustup component add $($missingComponents -join ' ')" -ForegroundColor Yellow
}

# ---------------------------------------------------------------------------
# 门禁
# ---------------------------------------------------------------------------
$results = [System.Collections.Generic.List[object]]::new()

function Invoke-Gate {
    param(
        [string]$Name,
        [string]$Display,
        [string[]]$CommandArgs,
        [switch]$Optional
    )
    Write-Section "Gate: $Name"
    Write-Host "  > cargo $($CommandArgs -join ' ')" -ForegroundColor DarkGray
    Write-Host ''

    $started = Get-Date
    Push-Location -LiteralPath $repoRoot
    try {
        # 关键：用 Out-Host，不要让它落到管道里。
        # 否则 cargo 的每一行输出都会变成这个函数的返回值，$ok 变成一个数组，
        # `if (-not $ok)` 永远不成立，失败就检测不出来。
        & cargo @CommandArgs | Out-Host
        $code = $LASTEXITCODE
    }
    finally {
        Pop-Location
    }
    $elapsed = (Get-Date) - $started

    $ok = ($code -eq 0)
    $results.Add([pscustomobject]@{
        Gate    = $Name
        Command = "cargo $($CommandArgs -join ' ')"
        Result  = if ($ok) { 'PASS' } else { 'FAIL' }
        Seconds = [math]::Round($elapsed.TotalSeconds, 1)
    }) | Out-Null

    if ($ok) {
        Write-Host ''
        Write-Host "  PASS  $Display" -ForegroundColor Green
    }
    else {
        Write-Host ''
        if ($Optional) {
            Write-Host "  FAIL（非阻断）  $Display  (exit $code)" -ForegroundColor Yellow
        }
        else {
            Write-Host "  FAIL  $Display  (exit $code)" -ForegroundColor Red
        }
    }
    return $ok
}

$failed = 0
$stages = @(
    @{ Name = 'Gate 1 / fmt';    Display = 'cargo fmt --all -- --check';                             Args = @('fmt', '--all', '--', '--check'); Skip = $SkipFmt }
    @{ Name = 'Gate 2 / clippy'; Display = 'cargo clippy --workspace --all-targets -- -D warnings';  Args = @('clippy', '--workspace', '--all-targets', '--', '-D', 'warnings'); Skip = $SkipClippy }
    @{ Name = 'Gate 3 / test';   Display = 'cargo test --workspace --all-targets';                   Args = @('test', '--workspace', '--all-targets'); Skip = $SkipTest }
    @{ Name = 'Gate 4 / build';  Display = 'cargo build --workspace --release';                      Args = @('build', '--workspace', '--release'); Skip = $SkipBuild }
)

foreach ($stage in $stages) {
    if ($stage.Skip) {
        Write-Host ''
        Write-Host "  跳过 $($stage.Name)（命令行参数要求）" -ForegroundColor DarkGray
        $results.Add([pscustomobject]@{ Gate = $stage.Name; Command = $stage.Display; Result = 'SKIP'; Seconds = 0 }) | Out-Null
        continue
    }
    $ok = Invoke-Gate -Name $stage.Name -Display $stage.Display -CommandArgs $stage.Args
    if (-not $ok) {
        $failed++
        if ($FailFast) {
            Write-Host ''
            Write-Host '  -FailFast 生效，后面不再跑。' -ForegroundColor Yellow
            break
        }
    }
}

# ---------------------------------------------------------------------------
# 汇总
# ---------------------------------------------------------------------------
Write-Section '汇总'
$results | Format-Table -AutoSize | Out-String -Width 200 | Write-Host

if ($failed -eq 0) {
    Write-Host '  全部门禁通过。推上去 CI 大概率也会绿。' -ForegroundColor Green
    exit 0
}

Write-Host "  有 $failed 道门禁没过。CI 一定会红，先修再推。" -ForegroundColor Red
Write-Host ''
Write-Host '  常见修法：' -ForegroundColor Gray
Write-Host '    Gate 1 红 -> 在所有 crate 目录里跑 cargo fmt --all' -ForegroundColor Gray
Write-Host '    Gate 2 红 -> 按 clippy 指出的 文件:行号 逐条改，详见 docs/03-ci-and-release.md 6.2' -ForegroundColor Gray
Write-Host '    Gate 3 红 -> 测试里有真实桌面依赖（窗口/热键），改成纯逻辑测试' -ForegroundColor Gray
Write-Host '    Gate 4 红 -> 编译错误，看第一条 error' -ForegroundColor Gray
exit 1