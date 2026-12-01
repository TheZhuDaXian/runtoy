# Command Palette 功能规格（Runtoy 目标行为参考）

> 由 arch-research 子代理生成，2026-12-01。
> 依据：Microsoft Learn 官方文档 + microsoft/PowerToys 仓库源码（GitHub API / raw 直读），抓取时间 2026-12-01。

## 证据等级图例

| 标记 | 含义 |
| --- | --- |
| ✅ **VERIFIED** | 本次实际抓取了源码或官方文档，并给出 URL。可以当作事实使用。 |
| 🟡 **INFERENCE** | 由已验证事实推导，未见文档直述。实现时需自行确认。 |
| ⚠️ **RECALLED-UNVERIFIED** | 来自我的既有知识，本次**没有**抓到证据。**不可**作为验收依据。 |

> 说明：本机 HTTPS 到 `api.github.com` 本次**可用**（早前环境的 SSL 故障未复现），因此大量条目从「凭记忆」升级为「已核对源码」。仍未能验证的条目集中在第 9 节。

---

## 1. 产品定位与调用

| 项 | 事实 | 级别 |
| --- | --- | --- |
| 名称 | PowerToys Command Palette | ✅ [overview](https://learn.microsoft.com/en-us/windows/powertoys/command-palette/overview) |
| 默认热键 | `Win`+`Alt`+`Space` | ✅ 同上 |
| 定位 | 启动应用、跑命令、搜文件、开网页、访问 Windows 工具的**单一入口**，keyboard-first | ✅ 同上 |
| 常驻形态 | 必须**启用并在后台运行**；可在 PowerToys 设置首页开关；激活快捷键在 Command Palette 设置里改 | ✅ 同上 |
| 与 Run 的关系 | PowerToys Run 页面原文：「PowerToys Run is getting an upgrade to v2! Check out the Command Palette, **PowerToys Run's evolution**.」 | ✅ [run](https://learn.microsoft.com/en-us/windows/powertoys/run) |
| 版本节点 | 0.90+ 起取代 PowerToys Run | ⚠️ RECALLED-UNVERIFIED（文档未写具体版本号，我未核对 PowerToys release notes） |
| Copilot 键 | 可在 Windows 设置里把 Copilot 键指向 Command Palette；运行时再按 Copilot 键或 `Win`+`C` 会隐藏面板（同一键 show/hide） | ✅ overview + [settings](https://learn.microsoft.com/en-us/windows/powertoys/command-palette/settings) |
| 独立进程 | 独立的托盘应用，可「Quit Command Palette with Alt+F4」（默认关） | ✅ settings |

**设计价值观**（仓库 `src/modules/cmdpal/doc/CmdPal-Values.md`）✅：核心五条 —— It should be fun / Start **anything** here / It is for everyone / 不该为了用 PC 而开浏览器 / **Success is measured in disengagement**（衡量指标是「帮用户多快离开面板」，而不是停留时长）。

---

## 2. 窗口行为：聚光灯、置顶、焦点、停靠

### 2.1 聚光灯形态

| 行为 | 事实 | 级别 |
| --- | --- | --- |
| 居中定位 | `PositionCentered(DisplayArea)`，按 `displayArea.WorkArea` 计算矩形，再 `MoveAndResizeDpiAware` | ✅ `src/modules/cmdpal/Microsoft.CmdPal.UI/MainWindow.xaml.cs` |
| DPI 感知 | `MoveAndResizeDpiAware(RectInt32)` → `AppWindow.MoveAndResize` | ✅ 同上 |
| 置顶 | `SetWindowPos(hwnd, HWND_TOPMOST, 0,0,0,0, SWP_NOMOVE\|SWP_NOSIZE\|SWP_FRAMECHANGED)` | ✅ 同上 |
| 抢焦点 | 显示时 `ShowWindow(hwnd, SW_SHOW)` + `SetForegroundWindow(hwnd)` | ✅ 同上 |
| 不进任务栏/Alt+Tab | `HiddenOwnerWindowBehavior` 施加 `WS_EX_TOOLWINDOW` | ✅ 同上 |
| 无标题栏 | `AppWindow.TitleBar.PreferredHeightOption = Collapsed`，`OverlappedPresenter.SetBorderAndTitleBar(showFrame, showFrame)`（默认 showFrame=false） | ✅ 同上 |
| 隐藏而非销毁 | 收到 `HideWindowMessage` 调 `HideWindow()`；用 `NativeEventWaiter` 等命名事件唤醒（`Local\PowerToysCmdPal-ShowEvent-<guid>`） | ✅ 同上 |

### 2.2 焦点与抑制规则（全部 ✅ settings）

| 设置 | 行为 |
| --- | --- |
| Use low-level keyboard hook | 用低级键盘钩子检测热键；可修复热键失灵，但**管理员权限窗口获得焦点时热键失效** |
| Ignore shortcut in fullscreen mode | 全屏应用时忽略激活热键 |
| Ignore shortcut when system heuristically detects fullscreen | 系统启发式判定全屏 / 演示模式时忽略；某些 overlay（如 NVIDIA）会误触发 |
| Press the shortcut 3 times within 2 seconds to override suppression | 2 秒内连按 3 次可绕过上述抑制 |
| Select search text when opened | 打开时选中上次搜索文本 |
| Keep search text when reopened | 重开时保留上次查询 |
| Return home after closing | Never / 立即 / 10,20,30,60,90,120,180 秒后回到 Home |
| Escape key behavior | clear-then-back / always back / always dismiss / always hide |
| Go back with Backspace when search is empty | 空查询下 Backspace 返回上一页 |
| Show Command Palette in system tray | 托盘图标开关 |

### 2.3 布局与「停靠」——⚠️ 对任务书的一处修正

任务书假设存在「floating / docked top / docked bottom」三种停靠模式。**实际产品把它们拆成了两个互相独立的东西**，实现时不要混为一谈：

**(A) 面板本体的形态**（✅ settings → Layout and positioning）

| 设置 | 取值 | 说明 |
| --- | --- | --- |
| How Command Palette opens | **Full palette**（默认）/ **Compact search box** | Compact 时只有一条搜索框，有结果或进入子页时才展开；此时按 `Down`/`Tab` 可展开浏览顶层命令 |
| Vertical search box position | 全屏拖拽取位；默认 **距底部 75%** | 仅 Compact 模式可用；界面上的斜线区域为任务栏/工具栏保留 |
| Quick access shelf | 开/关（默认关） | Compact 时在搜索框下方显示置顶+最近命令；整条 shelf 只在收起时出现 |
| Maximum pinned items | 0–99，默认 **9** | |
| Recent items（shelf） | Don't show（默认）/ After pinned | |

**(B) Dock：独立的屏幕边缘工具栏**（✅ [dock](https://learn.microsoft.com/en-us/windows/powertoys/command-palette/dock)）—— 这才是「docked top/bottom」

| 项 | 事实 |
| --- | --- |
| Position | **Left / Top（默认）/ Right / Bottom**，每台显示器可单独设 |
| 空间占用 | **使用 Windows AppBar API 预留屏幕空间**，其他窗口不会覆盖它 |
| Always stay on top | 开关：除全屏应用外始终置顶 |
| Auto-hide dock | 悬停边缘才展开；若该边缘已被任务栏或其他 app 占用 auto-hide，则回退为 pinned |
| 分区 | Start（左/上，默认 Home + WinGet 启动器）/ Center（中，初始空）/ End（右/下，默认 Performance Monitor、Network Speed、Date/Time band） |
| 多显示器 | **每台显示器一个独立 Dock 实例、独立 band 集合**；新显示器首次启用会复制主屏布局 |
| 键盘导航 | 默认 `Win`+`Alt`+`J` 聚焦 Dock，再按循环下一项，`Shift` 反序；`Enter`/`Space` 激活，`Ctrl`+`Enter` 次命令，`Ctrl`+`K` 上下文菜单，`Esc` 离开 |
| 抗 Explorer 重启 | Dock 在 Explorer 重启后自动恢复位置 |
| 不可拖拽/缩放 | 位置只由 Position 设置决定 |

> 🟡 INFERENCE：面板本体是 TOPMOST 的 tool window（已验证），Dock 是 AppBar（已验证）。二者是不同窗口类，Runtoy 应实现为两个独立窗口对象。

### 2.4 Home 与 Quick access shelf

| 概念 | 事实 | 级别 |
| --- | --- | --- |
| Home page | 首次打开所见；展示最相关命令、最近条目、**Pinned commands** 区 | ✅ overview |
| Pin to Home | 右键任意命令 → Pin to Home；与 Pin to Dock **互相独立** | ✅ overview |
| Recent items | 可在设置里设为在 Home 上「After pinned」显示，数量 1–10（默认 5） | ✅ settings |
| Shelf 操作 | `Alt`+1..9 运行；`Alt`+`Shift`+1..9 仅选中；拖拽重排/置顶/移除 | ✅ overview |

### 2.5 列表内键盘约定（✅ overview）

| 快捷键 | 行为 |
| --- | --- |
| `Alt`+1..9 | 运行第 n 项（可配置改为「选中」） |
| `Alt`+`Shift`+1..9 | 只选中不运行 |
| `Ctrl`+`Shift`+`Enter` | 以管理员身份运行（支持 Run / Windows Terminal / PowerToys / Bookmarks / 文件搜索；文件类限 `.exe .bat .cmd .msc .cpl`） |
| `Ctrl`+`Enter` | 运行该项的**次命令**（shelf/context 场景） |
| `Ctrl`+`K` | 打开上下文菜单 |

---

## 3. 扩展模型（核心章节）

### 3.1 一句话定义

> **扩展是独立的 out-of-process 应用**，通过 **COM exe server** 暴露 **WinRT** 接口，由 Windows Package Catalog 发现，由 Command Palette 主进程激活。✅ [extensibility-overview](https://learn.microsoft.com/en-us/windows/powertoys/command-palette/extensibility-overview)

### 3.2 发现与注册链（✅ 同上，官方 manifest 片段）

```xml
<com:Extension Category="windows.comServer">
  <com:ComServer>
    <com:ExeServer Executable="ExtensionName.exe" Arguments="-RegisterProcessAsComServer" ...>
      <com:Class Id="<CLSID>" .../>
    </com:ExeServer>
  </com:ComServer>
</com:Extension>
<uap3:Extension Category="windows.appExtension">
  <uap3:AppExtension Name="com.microsoft.commandpalette" Id="..." PublicFolder="Public" ...>
    <uap3:Properties>
      <CmdPalProvider>
        <Activation><CreateInstance ClassId="<CLSID>" /></Activation>
        <SupportedInterfaces><Commands /></SupportedInterfaces>
      </CmdPalProvider>
    </uap3:Properties>
  </uap3:AppExtension>
</uap3:Extension>
```

| 要点 | 事实 |
| --- | --- |
| 发现机制 | Windows **Package Catalog** 查找声明为 `windows.appExtension` 且 `Name="com.microsoft.commandpalette"` 的应用 |
| 通信层 | **out-of-process COM server**（`com:ExeServer`，启动参数 `-RegisterProcessAsComServer`） |
| CLSID 一致性 | 同一 CLSID 必须出现在 manifest 三个位置 |
| SupportedInterfaces | **当前只支持 `Commands`**（`ProviderType` 枚举仅 `Commands = 0`） |
| 语言约束 | 文档口径：扩展用 **C#** 写；但接口层文档明确说「These can be implemented however you'd like, **in any language that supports implementing WinRT interfaces**」 |

> 🟡 INFERENCE：这句「any language that supports implementing WinRT interfaces」是 **Runtoy 做 Rust 原生扩展兼容的唯一理论入口**（Rust 可用 `windows` crate 实现 COM/ WinRT 接口）。但见 `01-rust-tech-selection.md` 的风险评估——工程代价极高。

### 3.3 契约全量清单（权威来源：`.idl`）

以下**全部 ✅ VERIFIED**，直接取自
`src/modules/cmdpal/extensionsdk/Microsoft.CommandPalette.Extensions/Microsoft.CommandPalette.Extensions.idl`
（该文件由 `doc/initial-sdk-spec/initial-sdk-spec.md` 经 `generate-interface.ps1` 生成）。
命名空间：`Microsoft.CommandPalette.Extensions`，`[contractversion(1)]`，`apicontract ExtensionsContract`。

**Struct / Enum**

| 名称 | 内容 |
| --- | --- |
| `KeyChord` | `VirtualKeyModifiers Modifiers; Int32 Vkey; Int32 ScanCode;` |
| `Color` | `UInt8 R,G,B,A` |
| `OptionalColor` | `Boolean HasValue; Color Color;` |
| `ProviderType` | `Commands = 0`（唯一成员） |
| `CommandResultKind` | `Dismiss, GoHome, GoBack, Hide, KeepOpen, GoToPage, ShowToast, Confirm` |
| `NavigationMode` | `Push, GoBack, GoHome` |
| `ContentSize` | `Small=0, Medium=1, Large=2` |
| `MessageState` | `Info=0, Success, Warning, Error` |
| `StatusContext` | `Page, Extension` |
| `FontFamily` | `UserInterface, Monospace` |
| `HostMatchKind` | `None=0, Regex` |

**入口与 Provider**

| 接口 | 成员 |
| --- | --- |
| `IExtension` | `IInspectable GetProvider(ProviderType)`；`void Dispose()` |
| `ICommandProvider` : `IClosable, INotifyItemsChanged` | 属性 `Id, DisplayName, Icon:IIconInfo, Settings:ICommandSettings, Frozen:Boolean`；方法 `ICommandItem[] TopLevelCommands()`、`IFallbackCommandItem[] FallbackCommands()`、`ICommand GetCommand(String id)`、`void InitializeWithHost(IExtensionHost)` |
| `ICommandProvider2` : ICommandProvider | `Object[] GetApiExtensionStubs()` |
| `ICommandProvider3` : ICommandProvider2 | `ICommandItem[] GetDockBands()` |
| `ICommandProvider4` : ICommandProvider3 | `ICommandItem GetCommandItem(String id)` |
| `IExtendedAttributesProvider` | `IMap<String,Object> GetProperties()` |
| `IExtensionHost`（**由宿主实现，扩展不要实现**） | 属性 `HostingHwnd:UInt64`、`LanguageOverride:String`；方法 `ShowStatus(IStatusMessage, StatusContext)`、`HideStatus(IStatusMessage)`、`LogMessage(ILogMessage)` |

**命令与条目**

| 接口 | 成员 |
| --- | --- |
| `ICommand` : `INotifyPropChanged` | `Name, Id, Icon` |
| `IInvokableCommand` : ICommand | `ICommandResult Invoke(Object sender)` |
| `ICommandResult` | `Kind:CommandResultKind, Args:ICommandResultArgs` |
| `ICommandResultArgs`（基） | 空 |
| `IGoToPageArgs` : ICommandResultArgs | `PageId, NavigationMode` |
| `IToastArgs` / `IToastArgs2` | `Message, Result` / +`Icon, Command` |
| `IConfirmationArgs` | `Title, Description, PrimaryCommand, IsPrimaryCommandCritical` |
| `ICommandItem` : `INotifyPropChanged` | `Command:ICommand, MoreCommands:IContextItem[], Icon, Title, Subtitle` |
| `IListItem` : ICommandItem | +`Tags:ITag[], Details:IDetails, Section:String, TextToSuggest:String` |
| `IContextItem`（基） | 空 |
| `ICommandContextItem` : ICommandItem, IContextItem | `IsCritical:Boolean`（"make this red"）、`RequestedShortcut:KeyChord` |
| `ISeparatorContextItem` : IContextItem | 空 |
| `ICommandSettings` | `SettingsPage:IContentPage` |

**页面（IPage 子类型）**

| 接口 | 成员 |
| --- | --- |
| `IPage` : ICommand | `Title, IsLoading, AccentColor:OptionalColor` |
| `IListPage` : IPage, INotifyItemsChanged | `SearchText, PlaceholderText, ShowDetails, Filters:IFilters, GridProperties:IGridProperties, HasMoreItems, EmptyContent:ICommandItem`；`IListItem[] GetItems()`、`void LoadMore()` |
| `IDynamicListPage` : IListPage | `SearchText { set; }` —— **过滤责任交给扩展**（`IListPage` 注释：「DevPal will be responsible for filtering the list of items, **unless** the class implements IDynamicListPage」） |
| `IContentPage` : IPage, INotifyItemsChanged | `IContent[] GetContent()`、`Details`、`Commands:IContextItem[]` |
| `IParametersPage` : IPage | `Parameters:IParameterRun[]`、`Command:IListItem` |
| `IContent` : INotifyPropChanged（基） | 空 |
| └ `IFormContent` | `TemplateJson, DataJson, StateJson`，`ICommandResult SubmitForm(inputs, data)` |
| └ `IFormContent2` | +`SubmitAction(actionId, inputs, data)` |
| └ `IMarkdownContent` | `Body` |
| └ `IImageContent` | `Image:IIconInfo, MaxWidth, MaxHeight` |
| └ `IPlainTextContent` | `Text, FontFamily, WrapWords` |
| └ `ITreeContent` | `RootContent, IContent[] GetChildren()` |

**过滤 / 图标 / 详情 / 状态**

| 接口 | 成员 |
| --- | --- |
| `IFilter` : INotifyPropChanged, IFilterItem | `Id, Name, Icon` |
| `IFilters` | `CurrentFilterId { get; set; }`，`IFilterItem[] GetFilters()` |
| `IFilterItem` / `ISeparatorFilterItem` | 空标记接口 |
| `IIconInfo` | `Light:IIconData, Dark:IIconData` |
| `IIconData` | `String Icon`（字形/路径/URL/emoji）、`IRandomAccessStreamReference Data` |
| `IDetails` | `HeroImage, Title, Body, Metadata:IDetailsElement[]` |
| `IDetailsData` 家族 | `IDetailsTags{ITag[]}`、`IDetailsLink{Uri Link, Text}`、`IDetailsCommands{ICommand[]}`、`IDetailsSeparator` |
| `IDetails2` : IDetails | `IContent[] GetContent()` |
| `ITag` | `Icon, Text, Foreground:OptionalColor, Background:OptionalColor, ToolTip` |
| `IStatusMessage` : INotifyPropChanged | `State:MessageState, Progress:IProgressState, Message` |
| `IProgressState` | `IsIndeterminate, ProgressPercent` |
| `ILogMessage` | `State, Message` |
| `IGridProperties` 家族 | 空基类；`ISmallGridLayout`；`IMediumGridLayout{ShowTitle}`；`IGalleryGridLayout{ShowTitle, ShowSubtitle}` |

**变更通知（Watcher / 事件）**

| 接口 | 成员 |
| --- | --- |
| `INotifyItemsChanged` | `event TypedEventHandler<Object, IItemsChangedEventArgs> ItemsChanged` |
| `IItemsChangedEventArgs` | `Int32 TotalItems` |
| `INotifyPropChanged` | `event TypedEventHandler<Object, IPropChangedEventArgs> PropChanged` |
| `IPropChangedEventArgs` | `String PropertyName` |

**Fallback（第三代最完整）**

| 接口 | 成员 |
| --- | --- |
| `IFallbackHandler` | `void UpdateQuery(String query)` |
| `IFallbackCommandItem` : ICommandItem | `FallbackHandler:IFallbackHandler`、`DisplayTitle` |
| `IFallbackCommandItem2` : IFallbackCommandItem | +`Id` |
| `IFallbackCommandItem3` : IFallbackCommandItem2 | +`Name, TitleTemplate, SubtitleTemplate, MatchKind:HostMatchKind, MatchValue, QueryHandler:IFallbackQueryHandler`，`ICommand CreateCommand(IFallbackCommandInvocationArgs)` |
| `IFallbackQueryArgs` : IExtendedAttributesProvider | `Query, QueryId, RequestedItemCount, String[] LanguageTags` |
| `IFallbackQueryHandler` | `IAsyncOperationWithProgress<IFallbackCommandResult, IFallbackCommandResult> QueryAsync(IFallbackQueryArgs)` |
| `IFallbackCommandResult` | `Query, QueryId, IListItem[] Items, HasMoreItems`，`LoadMoreItemsAsync(UInt32)` |

**命令链接参数（`IParameterRun` 族，用于 Bookmark 的 `{query}` 占位符）**

`IParameterRun` → `ILabelRun{Text}` / `IParameterValueRun{PlaceholderText, NeedsValue}` → `IStringParameterRun{Text get;set;}` / `ICommandParameterRun{DisplayText, GetSelectValueCommand(UInt64 hostHwnd), Icon}`。

### 3.4 对任务书若干术语的**术语对齐**（重要）

任务书列出了一批 API 名称，其中部分在真实契约里**不存在**或名字不同。为避免 Runtoy 设计出并不存在的接口，逐条对照：

| 任务书用词 | 真实对应物 | 级别 |
| --- | --- | --- |
| `ICommandProvider` | ✅ 存在，同名 | ✅ IDL |
| `IListItem` | ✅ 存在，同名（继承 `ICommandItem`） | ✅ IDL |
| `IPage` | ✅ 存在，同名（继承 `ICommand`） | ✅ IDL |
| `ICommand` | ✅ 存在，同名 | ✅ IDL |
| `ICommandResult` | ✅ 存在，同名 | ✅ IDL |
| `IExtendedAttributesProvider` | ✅ 存在；`IMap<String,Object> GetProperties()`；被 `IFallbackQueryArgs` 继承用于携带 provider 元数据 | ✅ IDL |
| `IIconInfo` | ✅ 存在；另有 `IIconData`、`OptionalColor` | ✅ IDL |
| filters | ✅ `IFilter` / `IFilters` / `IFilterItem` / `ISeparatorFilterItem` | ✅ IDL |
| fallback commands | ✅ `IFallbackHandler` / `IFallbackCommandItem(2/3)` / `IFallbackQueryHandler` | ✅ IDL |
| aliases | ❌ **不在扩展契约里**。别名是**宿主功能**，存在宿主设置中（见 6.2） | ✅ IDL + `AliasManager.cs` |
| **`AddCommand`** | ❌ **IDL 中不存在该接口**。最接近的是 `ICommandProvider.TopLevelCommands()` 与 `ICommandProvider4.GetCommandItem(id)` | ✅ IDL |
| dynamic lists | ✅ `IDynamicListPage`（只多一个可写 `SearchText`，把过滤权交给扩展） | ✅ IDL |
| **Watcher / events** | ❌ 契约中没有名为 Watcher 的接口。对应能力 = `INotifyItemsChanged` / `INotifyPropChanged` 两个事件接口 + 宿主侧 `CommandProviderWrapper` | ✅ IDL |
| top-level commands | ✅ `ICommandProvider.TopLevelCommands()` 返回 `ICommandItem[]` | ✅ IDL |
| context items | ✅ `IContextItem` / `ICommandContextItem` / `ISeparatorContextItem`；挂在 `ICommandItem.MoreCommands` | ✅ IDL |
| **banded items** | ✅ 对应 **Dock bands**：`ICommandProvider3.GetDockBands()` 返回 `ICommandItem[]`；宿主侧 `DockBandsCollection`/`PinnedDockItem` | ✅ IDL + 源码目录 |
| **inline items** | ❌ 契约中未找到此概念。最接近的是 `IListItem.Section`（分组）与 `ITag`（行内标签） | ✅ IDL 反证 |
| status bar items | ✅ `IStatusMessage` + `IProgressState` + `IExtensionHost.ShowStatus(msg, StatusContext.Page\|Extension)` | ✅ IDL |

> 结论：Runtoy 若要「像 PowerToys」，应围绕上表**存在的**接口建模；`AddCommand`、Watcher、inline items 这三个词在本契约中**没有对应物**，不要据此设计 API。

### 3.5 页面类型（文档口径，✅ extensibility-overview）

| 页面类型 | 说明 | IDL 对应 |
| --- | --- | --- |
| List pages | 可搜索的可选列表 | `IListPage` / `IDynamicListPage` |
| Detail pages | 富内容：sections、tags、links | `IDetails` + `IContentPage` |
| Form pages | 用户输入表单 | `IFormContent` / `IFormContent2` / `IParametersPage` |
| Markdown pages | 渲染 markdown | `IMarkdownContent` |
| Grid pages | 画廊/网格布局 | `IGridProperties` 族 + `IListPage.GridProperties` |

扩展还可提供**自己的设置页**（`ICommandSettings.SettingsPage`）并**向 Dock 提供 band**（`GetDockBands`）。

### 3.6 Fallback 查询流（✅ IDL + `FallbackResultQueryManager.cs` 等宿主文件存在性）

```
用户输入未命中任何命令
  → 宿主收集各 provider 的 IFallbackCommandItem[]
  → 对每项调用 (IFallbackCommandItem3).QueryHandler.QueryAsync(
        new IFallbackQueryArgs { Query, QueryId, RequestedItemCount, LanguageTags })
  → 扩展返回 IFallbackCommandResult { Items, HasMoreItems }
  → 滚动到底 → LoadMoreItemsAsync(RequestedItemCount)
  → 用户回车 → CreateCommand(invocationArgs) 生成具体 ICommand 执行
```

宿主侧配套文件（✅ 目录存在）：`TopLevelFallbackViewModel.cs`、`FallbackResultQueryManager.cs`、`FallbackUpdateManager.cs`、`FallbackInvocationViewModel.cs`、`FallbackSnapshotLease.cs`、`FallbackResultListItem.cs`、`LoadMoreFallbackResultsCommand.cs`。

> 🟡 INFERENCE：`FallbackUpdateManager`/`FallbackSnapshotLease` 的存在说明 **fallback 结果是异步、可被快速输入取代（supersede）的**，且需要快照租约防抖。Runtoy 应实现同样的「新查询使旧结果失效」机制。

### 3.7 契约演进方式（值得 Runtoy 借鉴）✅ IDL

同一 `apicontract` 下用 **接口版本后缀** 逐代加能力，而不改老接口：

`ICommandProvider → 2 → 3 → 4`；`IFallbackCommandItem → 2 → 3`；`IToastArgs → 2`；`IFormContent → 2`；`IDetails → 2`。
宿主用 `QueryInterface` 探测扩展实现了第几代，**老扩展继续可用**。

> 🟡 INFERENCE：这是本项目 **最值得抄的一条设计**。Runtoy 的 sidecar 协议也应「只加字段/只加方法号，不改老消息语义」，并用能力位（capability flags）协商版本。

---

## 4. 内建（第一方）扩展清单

来源：GitHub 目录 `src/modules/cmdpal/ext/` 实际列举（✅ VERIFIED, 2026-12-01）。这比文档更权威——文档表格只列了能力，未给扩展名。

| 目录 | 用户可见能力 | 级别 |
| --- | --- | --- |
| `Microsoft.CmdPal.Ext.Apps` | 启动已安装应用（开始菜单扫描） | ✅ 目录 + overview「Launch apps」 |
| `Microsoft.CmdPal.Ext.Calc` | 计算器：`23*47`、`sqrt(256)`，支持 `rand()`、`randi(x)`、`sign(x)`、`sgn(x)`、`logn(x,base)`、`root(x,n)` | ✅ 目录 + overview |
| `Microsoft.CmdPal.Ext.Bookmark` | 书签：文件/文件夹/URL/shell 命令，支持 `{query}` 占位符内联填参 | ✅ 目录 + overview |
| `Microsoft.CmdPal.Ext.ClipboardHistory` | 剪贴板历史浏览与粘贴 | ✅ 目录 + overview |
| `Microsoft.CmdPal.Ext.Indexer` | **文件搜索**（走 Windows Search 索引）；见下文 | ✅ 目录 + overview + README |
| `Microsoft.CmdPal.Ext.PerformanceMonitor` | CPU/内存/网络/网速/磁盘/GPU/电池，可作为 Dock band | ✅ 目录 + overview + dock.md |
| `Microsoft.CmdPal.Ext.PowerToys` | 跳转其他 PowerToys 模块 | ✅ 目录 + overview |
| `Microsoft.CmdPal.Ext.Registry` | 查询 Windows 注册表（免开 regedit） | ✅ 目录 + overview |
| `Microsoft.CmdPal.Ext.RemoteDesktop` | 远程桌面：发现连接或直接输入主机名 | ✅ 目录 + overview |
| `Microsoft.CmdPal.Ext.Shell` | Run 语义：`> cmd`、`> Shell:startup` 等 | ✅ 目录 + overview |
| `Microsoft.CmdPal.Ext.System` | 系统命令：重启、清空回收站；有 Windows Update 待重启时出现「Update and restart / shut down」 | ✅ 目录 + overview |
| `Microsoft.CmdPal.Ext.TimeDate` | 时间日期、多时区时钟、通知中心 band | ✅ 目录 + overview + dock.md |
| `Microsoft.CmdPal.Ext.WebSearch` | 网页搜索（`??` 前缀） | ✅ 目录 + overview |
| `Microsoft.CmdPal.Ext.WinGet` | 用 WinGet 发现并安装应用（`Search WinGet`） | ✅ 目录 + overview |
| `Microsoft.CmdPal.Ext.WindowWalker` | **窗口切换**（替代 Alt+Tab），前缀 `<` | ✅ 目录 + `BuiltInCommandIds.WindowWalker` |
| `Microsoft.CmdPal.Ext.WindowsSettings` | 跳转 Windows 设置页（`$` 前缀），含 Windows Update 子页 | ✅ 目录 + overview |
| `Microsoft.CmdPal.Ext.WindowsServices` | 启动/停止/重启系统服务 | ✅ 目录 + overview |
| `Microsoft.CmdPal.Ext.WindowsTerminal` | 启动任意 Terminal profile | ✅ 目录 + overview |
| `Microsoft.CmdPal.Ext.WindowsPalettes` | 接入 **Windows.UI.Palettes**（Windows 自身贡献的 palette 源，如开始菜单/设置搜索结果合并） | ✅ 目录 + `WindowsPalettesCommandsProvider.cs` |
| `Microsoft.CmdPal.Ext.Actions` | 接入 **Windows.AI.Actions**（Windows Actions Framework，需 Windows build ≥ 26100） | ✅ 目录 + `ActionsCommandsProvider.cs` |
| `ProcessMonitorExtension` | 进程监视（开发/诊断用） | ✅ 目录 |
| `SamplePagesExtension` | 官方示例扩展，演示所有页面类型 | ✅ 目录 + [samples](https://learn.microsoft.com/en-us/windows/powertoys/command-palette/samples) |

**宿主自身（不是 ext/ 下）**：`Microsoft.CmdPal.UI`（XAML 前端）、`Microsoft.CmdPal.UI.ViewModels`（169 个文件的 MVVM 层）、`Microsoft.CmdPal.Common`、`CmdPalModuleInterface`、`ExtensionTemplate`。

### 4.1 文件搜索/索引器细节（✅ `Microsoft.CmdPal.Ext.Indexer/README.md`）

| 规则 | 内容 |
| --- | --- |
| 后端 | Windows Search（`ISearchQueryHelper.GenerateSQLFromUserQuery`） |
| **查询改写策略** | 简单自由文本会**拓宽**文件名匹配；看起来像 AQS/结构化语法的**原样透传** |
| 不改写的情况 | `name:report`、`kind:folder`、`kind:folder AND report`、`*report*`、`C:\Users`、`size>10MB`、`(report)` |
| 拓宽的两条限制 | ① `LIKE` on `System.FileName`（保字面量）② `CONTAINS(System.ItemNameDisplay, ...)`（走索引、能归一化分隔符）；主查询可两者并用，回退查询只用 `LIKE` |
| 有意的不对称 | `red` 能找到 `[red]`，但 `[red]` 基本保持字面量 |

> 🟡 INFERENCE：PowerToys 用的是 **Windows Search 索引**而不是自建 USN Journal 索引。Runtoy 若想「一期不做索引」是合理的（PLAN.md 已把 USN 推二期）。

---

## 5. 排序与评分模型

两处评分：**（A）列表内条目过滤排序**、**（B）模糊匹配内核**。两者都是 ✅ VERIFIED 源码。

### 5.1 列表条目排序（宿主侧）

`src/modules/cmdpal/Microsoft.CmdPal.UI.ViewModels/ListViewModel.cs`：

```csharp
private static int ScoreListItem(string query, CommandItemViewModel listItem)
{
    if (string.IsNullOrEmpty(query)) return 1;
    var nameMatch        = FuzzyStringMatcher.ScoreFuzzy(query, listItem.Title);
    var descriptionMatch = FuzzyStringMatcher.ScoreFuzzy(query, listItem.Subtitle);
    return new[] { nameMatch, (descriptionMatch - 4) / 2, 0 }.Max();
}
// FilterList: Where(!IsInErrorState) → Select(Score) → Where(Score > 0) → OrderByDescending(Score)
```

| 规则 | 值 | 含义 |
| --- | --- | --- |
| 空查询 | 全部得 **1** 分 | 保持 provider 原始顺序 |
| 标题得分 | `nameMatch` 全额 | 主键 |
| 副标题得分 | `(descriptionMatch - 4) / 2` | **先减 4 再砍半** —— 副标题命中被显著折价 |
| 过滤 | `Score > 0` 才保留 | 0 即不匹配 |
| 排序 | 稳定降序 | 同分保持原序 |
| 错误条目 | `IsInErrorState` 直接排除 | |

### 5.2 模糊匹配内核（`PrecomputedFuzzyMatcher`）

`Microsoft.CmdPal.Common/Text/PrecomputedFuzzyMatcher.cs` —— **加权、带连续加成、带边界加成的「非连续」DP 匹配**（注释称之为 `ScoreNonContiguous`）。
两个长度为 `tLen` 的滚动数组 `scores` / `seqLens`，`stackalloc`（阈值 512）或 `ArrayPool` 租用；`<= 512` 时零分配。

```
for qi in query:
    for ti in 0..(tLen - qEffectiveLen + qiEffective):   // 剪枝：剩余字符不够就提前收bound
        charScore = diagScore!=0 || qiEffective==0
                      ? ComputeCharScore(...) : 0
        candidate = diagScore + charScore
        if charScore != 0 && candidate >= leftScore:
            scores[ti] = candidate; seqLens[ti] = diagSeqLen + 1; leftScore = candidate
        else:
            scores[ti] = leftScore; seqLens[ti] = 0
        diagScore = upScore; diagSeqLen = upSeqLen
    if leftScore == 0: return NoMatchScore(0)     // 整行归零 → 直接放弃
    qiEffective++
    if qiEffective == qEffectiveLen: return leftScore   // 提前命中
return scores[tLen-1]
```

单字符加分 `ComputeCharScore`：

| 序 | 规则 | 常量（`PrecomputedFuzzyMatcherOptions.Default`）|
| --- | --- | --- |
| 0 | 基础命中 | `CharMatchBonus = 1` |
| 1 | 连续命中 `seqLen * k` | `ConsecutiveMultiplier = 5` |
| 2 | 同大小写 | `SameCaseBonus = 1` |
| 3 | 目标串起始 `ti==0` | `StartOfWordBonus = 8` |
| 4 | 前一个字符是 `PathSeparator` | `PathSeparatorBonus = 5` |
| 5 | 前一个字符是 `WordSeparator` | `WordSeparatorBonus = 4` |
| 6 | 查询侧分隔符与目标侧对齐 | `SeparatorAlignmentBonus = 2` |
| 7 | 两侧分隔符完全相同 | `ExactSeparatorBonus = 1` |
| 8 | camelCase 边界（`seqLen==0` 且当前目标字符是大写） | `CamelCaseBonus = 2` |

匹配开关（`Default`）：`RemoveDiacritics = true`、`SkipWordSeparators = true`（查询里的空格/分隔符**不参与**匹配，与目标侧的分隔符等价互换，如 `_` 可匹配 `-`）、`IgnoreSameCaseBonusIfQueryIsAllLowercase = true`。
无匹配返回 `0`；`MatchResult` 同时暴露 `Score`、`RawScore`、`MatchData:List<int>`、`SearchPrecision`。

### 5.3 精度阈值与 Pinyin

| 项 | 值 | 级别 |
| --- | --- | --- |
| `SearchPrecisionScore` 枚举 | `None=0`、`Low=20`、`Regular=50` | ✅ [SearchPrecisionScore](https://learn.microsoft.com/en-us/windows/powertoys/command-palette/microsoft-commandpalette-extensions-toolkit/searchprecisionscore) |
| 语义 | 分数越高相关性越强，`UserSettingSearchPrecision` 可被用户调 | ✅ [StringMatcher](https://learn.microsoft.com/en-us/windows/powertoys/command-palette/microsoft-commandpalette-extensions-toolkit/stringmatcher) |
| `MatchOption` | `IgnoreCase`、`Prefix`、`Suffix` | ✅ [MatchOption](https://learn.microsoft.com/en-us/windows/powertoys/command-palette/microsoft-commandpalette-extensions-toolkit/matchoption) |
| `MatchResult.IsSearchPrecisionScoreMet()` | 判断是否达到阈值 | ✅ [MatchResult](https://learn.microsoft.com/en-us/windows/powertoys/command-palette/microsoft-commandpalette-extensions-toolkit/matchresult) |
| **Pinyin 支持** | `PinyinMode { Off=0, AutoSimplifiedChineseUi=1, On=2 }`；实现类 `PrecomputedFuzzyMatcherWithPinyin`、`PinyinFuzzyMatcherOptions` | ✅ `PrecomputedFuzzyMatcherWithPinyin.cs` / `PinyinMode.cs` |
| Bloom 预过滤 | `BloomFilter.cs`、`IBloomFilter.cs`、`FuzzyQuery.Bloom : ulong`（FNV-1a，offset `2166136261`，prime `16777619`）；`FuzzyTargetCache` 缓存折叠结果 | ✅ 源码 |

**两段式查询模型** ✅ `FuzzyQuery.cs`：查询串被同时保存 `Original`/`Folded` 与 `SecondaryOriginal`/`SecondaryFolded` 两套（`HasSecondary` 判定），`EffectiveLength` 与 `IsAllLowercaseAsciiOrNonLetter` 作为快速路径判据。`Score()` 对 primary/secondary 各算一遍取最大。

> 🟡 INFERENCE：secondary 几乎确定用于 **Pinyin 全拼/首字母** 这类「同一查询的第二种形态」，这样 `zw` 和 `zhongwen` 走同一次 DP。

### 5.4 分词

**没有独立的 tokenizer**。✅ 证据：
- `FuzzyQuery` 只有 `Original/Folded` 两个字符串，**没有 token 数组**；
- `SkipWordSeparators = true` 让查询中的分隔符被**跳过而非切开**，等价于一次跨 token 的子序列匹配；
- 折叠（`Fold`）= 小写 + `RemoveDiacritics`。

> 对比：Runtoy 的 `runtoy-types::Query.tokens` 采用「空白切分 + 逐 token 累加」的另一条路线（见 `crates/runtoy-types/src/lib.rs` 的 `score::field`）。两条路线**不冲突但不等价**：PowerToys 的单串 DP 天然支持跨 token 缩写（`vsc` → `visual studio code`），逐 token 累加则要求每个 token 都在串中出现。Runtoy 若要模仿，需在 `score` 里补一条「整串子序列」回退规则。

### 5.5 影响排序的其他因素（宿主侧）

| 因素 | 证据 | 级别 |
| --- | --- | --- |
| **固定顺序/置顶** | `PinnedCommandSettings.cs`、`PinnedDockItem.cs` | ✅ 文件存在 |
| **最近使用历史** | `RecentCommandsManager.cs`、`IRunHistoryService.cs`、`HistoryItem.cs` | ✅ 文件存在 |
| **Section 分组** | `IListItem.Section`、`GapSection`/头部结构 | ✅ IDL |
| 别名命中短路 | `AliasManager.CheckAlias`：查询**完全等于**某个 `SearchPrefix` 时直接 `PerformCommandMessage`，不进入评分 | ✅ `AliasManager.cs` |
| 分组/分区渲染 | `GridItemGroupViewModel`、`GridItemsViewModel` | ✅ 文件存在 |

> ⚠️ **未能验证**：历史记录对最终排序的**具体加权数值**。`RecentCommandsManager.cs` 已抓取但未逐行核对排序公式。Runtoy 若要精确复刻，需再读一次该文件。

---

## 6. 设置面

### 6.1 总览（✅ settings 页）

| 分组 | 关键设置 |
| --- | --- |
| **General** | 激活快捷键、低级键盘钩子、全屏抑制/启发式抑制/2 秒 3 连击绕过、关后回 Home 时长、打开时选中搜索文本、重开保留查询、Recent items（Show on Home / Maximum 1–10 / Clear history）、打开所在显示器（跟随鼠标 / 主屏 / 焦点窗口所在屏 / 不移动 / 上次位置）、Esc 行为、自动展开 app 详情、空查询 Backspace 返回、单击激活、Alt+数字行为、托盘图标、Alt+F4 退出、语言、禁用页面转场动画、**external command links 开关**、always allowed links |
| **Personalization** | App theme mode（Light/Dark/跟随系统）、**Backdrop style（Acrylic 默认 / Transparent / Mica / Mica Alt）**、Backdrop opacity 0–100、Colorization mode、自定义主题色 + 强度 1–100、背景图（路径/不透明度/着色强度/模糊/亮度/填充方式）、on-screen indicator 位置 |
| **Layout and positioning** | How Command Palette opens（Full / Compact）、竖向搜索框位置（默认距底 75%）、Quick access shelf、Maximum pinned items 0–99（默认 9）、Recent items |
| **Command links** | `x-cmdpal://commands/<provider-id>/<command-id>`；首次执行需确认（Run once / Always allow / Cancel）；可全局关闭 |
| **Dock** | 见 2.3 |
| **Extensions** | Installed（逐扩展 启用/禁用、扩展设置页、别名、全局热键）、Gallery（浏览/安装/更新/卸载） |
| **Copilot 键** | 用 Command Palette 作为 Copilot 键的目标应用 |

**设置页自身的搜索** ✅：`Ctrl`+`E` 或顶部搜索框，可搜设置项、设置页、扩展、命令、**别名**、**已分配快捷键**；**搜索是模糊的**，容忍小错别字；支持「Show all results」。
**设置深度链接** ✅：`x-cmdpal://settings/appearance`，右键任意设置页/分区/设置项/扩展可复制链接，打开后滚动并高亮。

### 6.2 别名（Aliases）与动作前缀 —— 权威默认表

`Microsoft.CmdPal.UI.ViewModels/AliasManager.cs` 的 `_defaultAliases`（✅ VERIFIED）：

| 别名 | 目标命令（`BuiltInCommandIds`） | 直通（`IsDirect`） | 用户可见效果（✅ overview） |
| --- | --- | --- | --- |
| `>` | `com.microsoft.cmdpal.run` | ✅ | 跑命令：`> cmd`、`> Shell:startup` |
| `$` | `com.microsoft.cmdpal.windowsSettings` | ✅ | 跳 Windows 设置：`$ display` |
| `=` | `com.microsoft.cmdpal.calculator` | ✅ | 计算：`= 1+1`（也可直接 `23*47`） |
| `:` | `com.microsoft.cmdpal.registry` | ✅ | 查注册表 |
| `<` | `com.microsoft.cmdpal.windowwalker` | ✅ | 窗口切换 |
| `??` | `com.microsoft.cmdpal.websearch` | ✅ | 网页搜索 |
| `file` | `com.microsoft.indexer.fileSearch` | ❌（需空格） | `file <关键字>` 搜文件 |
| `)` | `com.microsoft.cmdpal.timedate` | ✅ | 时间日期 |

机制细节（✅ `CommandAlias.cs` / `AliasManager.cs`）：

| 规则 | 事实 |
| --- | --- |
| `SearchPrefix` 计算 | `Alias + (IsDirect ? "" : " ")` —— **`IsDirect=true` 的别名敲完立即触发；`false` 的需要跟一个空格** |
| 从搜索框保存 | `CommandAlias.FromSearchText(text, id)`：**末尾有无空格**决定 `IsDirect`（无尾空格 = direct） |
| 判定 | `CheckAlias(searchText)`：查询字符串**精确等于** `SearchPrefix` 才短路，然后发 `ClearSearchMessage` + `PerformCommandMessage` |
| 唯一性 | `UpdateAlias` 会移除同一命令的旧别名，以及**被别的命令占用的同名别名**，并把对方的 `AliasText` 清空 |
| 迁移 | `MigrateRenamedRunAliases()`：历史遗留的 `com.microsoft.cmdpal.shell` 自动迁移到 `run`（若 run 已有别名则丢弃旧的） |
| 存储 | `Settings.Aliases`（`ImmutableDictionary<string, CommandAlias>`），**由宿主持久化**，扩展无法自带别名 |

> ⚠️ **对任务书的修正**：任务书写「`?` 为 help 前缀」。**当前默认别名表中没有 `?`**；`?` 是 **PowerToys Run** 时代的 help 前缀（⚠️ RECALLED-UNVERIFIED for Run）。Command Palette 中 `? …` 会走普通模糊搜索。若 Runtoy 想保留 `?`，那是**新增**行为而非复刻。

### 6.3 逐扩展开关与每个命令的热键

| 能力 | 事实 | 级别 |
| --- | --- | --- |
| 启用/禁用单个扩展 | Installed 页可开关 | ✅ finding-and-installing-extensions |
| 每扩展设置页 | 扩展实现 `ICommandSettings.SettingsPage` 即可 | ✅ IDL |
| **给具体命令绑全局热键** | `TopLevelHotkey { CommandId, HotkeySettings? }`；`HotkeyManager.cs`；默认 Dock 聚焦键 `Win`+`Alt`+`J` | ✅ 源码 + dock.md |
| 保存/恢复 | `SettingsModel`、`ISettingsService.UpdateSettings(..., hotReload:)` —— **支持热重载**（`hotReload: false` 用于别名迁移这类不能热加载的场景） | ✅ AliasManager.cs |

> 🟡 INFERENCE：`TopLevelHotkey` 与 `CommandAlias` 都持久化 `CommandId`，因此 `BuiltInCommandIds` 注释明确警告「Changing a value requires migrating persisted references」。Runtoy 的 ID 也必须**永久稳定**。

### 6.4 主题与 backdrop

| 项 | 取值 | 级别 |
| --- | --- | --- |
| 主题 | Light / Dark / Use system settings | ✅ settings |
| 窗口 backdrop | **Acrylic（默认）** / Transparent / Mica / Mica Alt | ✅ settings |
| Dock material | **Acrylic（默认）** / Transparent（只有这两种） | ✅ dock.md |
| 背景图能力 | 路径、不透明度、着色强度、模糊、亮度、fill/stretch、适配 | ✅ settings |
| 图标双主题 | `IIconInfo.Light` / `.Dark` —— **每个图标必须给浅色/深色两版** | ✅ IDL |
| 页面强调色 | `IPage.AccentColor : OptionalColor`（可缺省） | ✅ IDL |

> 对应 Rust 落地要点见 `01-rust-tech-selection.md` 的 acrylic/transparency 讨论。

### 6.5 扩展分发

| 项 | 事实 | 级别 |
| --- | --- | --- |
| Gallery | 设置内建 Gallery，从**策展 feed** 拉取；支持按名称/作者/安装状态排序；用**缓存**保证响应 | ✅ finding-and-installing-extensions |
| 安装引擎 | **走 WinGet**；Gallery 页面显示实时 WinGet 状态与进度 | ✅ 同上 |
| 外部链接限制 | 只放行 HTTP/HTTPS 链接 | ✅ 同上 |
| 社区仓库 | `github.com/microsoft/CmdPal-Extensions`，可提交收录 | ✅ 同上 |
| 手动装 | 需 `Deploy`（不是 Build）；改完要跑 `Reload` 命令重新实例化 | ✅ creating-an-extension |

---

## 7. 扩展开发的现实约束（对 Runtoy 的启示）

| 约束 | 事实 | 级别 |
| --- | --- | --- |
| 语言 | 官方路线是 **C#** + `Microsoft.CommandPalette.Extensions.Toolkit` | ✅ creating-an-extension |
| 脚手架 | 内置命令 `Create a new extension` 直接生成工程 | ✅ 同上 |
| 工程形态 | `Directory.Build.props`、`Directory.Packages.props`、`nuget.config`、`.sln`、`Package.appxmanifest`、`Program.cs`、`*CommandsProvider.cs`、`Pages/` | ✅ 同上 |
| 必须打包 | 是 **MSIX/appx 打包应用**，需 Developer Mode | ✅ 同上 |
| 迭代成本 | 改代码 → rebuild → **redeploy** → 面板内跑 `Reload` | ✅ 同上 |
| 依赖 | Visual Studio + WinUI/Windows App SDK 工作负载 | ✅ 同上 |

> **这是 Runtoy 最大的产品级风险**：PowerToys 的扩展开发体验是「C# + Visual Studio + MSIX + Deploy/Reload」，而 Rust sidecar + JSON-RPC 的体验是「任何语言 + 一个 exe」。我们**不可能**做到二进制兼容 WinRT 扩展，所以只能对齐**行为模型**（顶层命令 / fallback / 页面 / 上下文项 / Dock band），而扩展作者面向 Runtoy 时用的是新协议。

---

## 8. 对照 Runtoy MVP（与 `docs/PLAN.md` 对齐）

| PowerToys 能力 | Runtoy MVP 状态 | 备注 |
| --- | --- | --- |
| `Win`+`Alt`+`Space` 唤起 | ✅ 一期（`runtoy-hotkey`） | RegisterHotKey |
| 聚光灯居中 + TOPMOST + 抢焦点 | ✅ 一期（`runtoy-window`） | 见 MainWindow 行为表 |
| 应用启动器 | ✅ 一期（`runtoy-indexer`） | 扫开始菜单 `.lnk` |
| 内建命令（计算/时间/网页/系统） | ✅ 一期（`runtoy-commands`） | |
| 别名 + 动作前缀 | ✅ 一期（`runtoy-config`） | 建议沿用 `> = $ : < ?? )` 与 `file ` |
| 设置界面 + 持久化 | ✅ 一期 | TOML + notify 热重载 |
| Fallback 命令 | 🟡 建议一期预留（协议留口，UI 可二期） | 契约见 3.6 |
| sidecar 插件 | ✅ 一期（`runtoy-plugin-host`） | JSON-RPC over stdio |
| Dock / 边缘工具栏 | ❌ 一期不做 | AppBar + 多显示器是独立工程量 |
| Window Walker | ❌ 二期（PLAN.md 明示） | |
| USN Journal 文件索引 | ❌ 二期（PLAN.md 明示） | |
| Acrylic 主题打磨 | ❌ 二期 | 但**架构上必须一期就留出** backdrop 抽象，否则二期要重写窗口层 |
| WinRT 扩展二进制兼容 | ❌ 不做 | 见第 7 节风险 |

---

## 9. 明确未能验证的事项

| # | 未验证内容 | 影响 | 建议 |
| --- | --- | --- | --- |
| 1 | 「0.90+ 取代 PowerToys Run」的**准确版本号** | 仅影响文案 | 抓 PowerToys release notes 确认 |
| 2 | 是否设置了 `WDA_EXCLUDEFROMCAPTURE`（录屏防护） | 影响截图/录屏行为 | 搜 `MainWindow`/`SetWindowDisplayAffinity`；本次未命中 |
| 3 | 面板窗口的具体**宽高/圆角**数值 | 影响 UI 复刻精度 | 读 `MainWindow.xaml` 的 `PositionCentered` 尺寸常量 |
| 4 | `RecentCommandsManager` 对排序的**具体加权公式** | 影响「最近项是否置顶」 | 逐行读该文件（已下载未细读） |
| 5 | 模糊匹配的 **`ScoreFuzzy` 入口**是否直接等于 `PrecomputedFuzzyMatcher.Score` | 影响复刻准确性 | 读 `FuzzyMatcherProvider.cs` |
| 6 | 各内建扩展的**默认别名是否另有内置**（除 AliasManager 那 8 条） | 可能漏别名 | 全局搜 `CommandAlias(` |
| 7 | IDL 中未标注 `[contract]` 的少数接口的实际可用版本 | 影响兼容层设计 | 读 `Microsoft.CommandPalette.Extensions.def` |
| 8 | Gallery 的策展 feed **具体 URL** | 影响是否做自己的 gallery | 读 `Microsoft.CmdPal.Common/ExtensionGallery/` |
| 9 | `?` 作为 help 前缀在 PowerToys Run 中的确切行为 | 仅影响历史对照 | 读 Run 源码 `PowerLauncher` |

---

## 10. 关键参考 URL（全部本次实际抓取成功）

| 主题 | URL |
| --- | --- |
| 产品总览 | https://learn.microsoft.com/en-us/windows/powertoys/command-palette/overview |
| 设置全表 | https://learn.microsoft.com/en-us/windows/powertoys/command-palette/settings |
| 扩展模型 | https://learn.microsoft.com/en-us/windows/powertoys/command-palette/extensibility-overview |
| WinRT 命名空间 | https://learn.microsoft.com/en-us/windows/powertoys/command-palette/microsoft-commandpalette-extensions/microsoft-commandpalette-extensions |
| Toolkit 命名空间 | https://learn.microsoft.com/en-us/windows/powertoys/command-palette/microsoft-commandpalette-extensions-toolkit/microsoft-commandpalette-extensions-toolkit |
| 扩展入门 | https://learn.microsoft.com/en-us/windows/powertoys/command-palette/creating-an-extension |
| 示例 | https://learn.microsoft.com/en-us/windows/powertoys/command-palette/samples |
| Dock | https://learn.microsoft.com/en-us/windows/powertoys/command-palette/dock |
| 安装扩展 | https://learn.microsoft.com/en-us/windows/powertoys/command-palette/finding-and-installing-extensions |
| PowerToys Run（被取代者） | https://learn.microsoft.com/en-us/windows/powertoys/run |
| **契约 IDL（最权威）** | https://github.com/microsoft/PowerToys/blob/main/src/modules/cmdpal/extensionsdk/Microsoft.CommandPalette.Extensions/Microsoft.CommandPalette.Extensions.idl |
| 内建扩展目录 | https://github.com/microsoft/PowerToys/tree/main/src/modules/cmdpal/ext |
| 模糊匹配内核 | https://github.com/microsoft/PowerToys/blob/main/src/modules/cmdpal/Microsoft.CmdPal.Common/Text/PrecomputedFuzzyMatcher.cs |
| 评分常量 | https://github.com/microsoft/PowerToys/blob/main/src/modules/cmdpal/Microsoft.CmdPal.Common/Text/PrecomputedFuzzyMatcherOptions.cs |
| 别名表 | https://github.com/microsoft/PowerToys/blob/main/src/modules/cmdpal/Microsoft.CmdPal.UI.ViewModels/AliasManager.cs |
| 列表排序 | https://github.com/microsoft/PowerToys/blob/main/src/modules/cmdpal/Microsoft.CmdPal.UI.ViewModels/ListViewModel.cs |
| 窗口行为 | https://github.com/microsoft/PowerToys/blob/main/src/modules/cmdpal/Microsoft.CmdPal.UI/MainWindow.xaml.cs |
| 内置命令 ID | https://github.com/microsoft/PowerToys/blob/main/src/modules/cmdpal/Microsoft.CmdPal.Common/BuiltInCommandIds.cs |
| 设计价值观 | https://github.com/microsoft/PowerToys/blob/main/src/modules/cmdpal/doc/CmdPal-Values.md |
