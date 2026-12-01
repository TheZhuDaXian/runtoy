# Runtoy 插件协议（v1.0）

> 本文档是**契约**。第三方插件作者只看这一份就能实现出一个可被 Runtoy 加载的插件。
> 任何与本文件不一致的实现都是 bug；如果本文件与代码冲突，先修代码，再回来对齐本文件。
>
> 负责人：plugin-host。协议版本：**1.0**。

---

## 0. 先读这一段：什么走 sidecar，什么不走

Runtoy 是**混合形态**，这是设计而不是遗漏：

| 类别 | 实现方式 | 例子 |
| --- | --- | --- |
| **内建 provider** | **编译进主程序**，直接实现 `runtoy_types::Provider` trait | 应用启动器（`runtoy-indexer`）、内建命令（`runtoy-commands`） |
| **第三方扩展** | **独立可执行文件 + 本协议**（sidecar 子进程） | `plugins/hello-plugin` 以及用户自己写的插件 |

内建 provider 进程内调用，没有序列化开销、没有进程启动延迟，能直接摸 Windows API。
第三方扩展走 sidecar，换来的是**故障隔离**和**语言无关**。

所以：**不要**把内建 provider 改造成 sidecar，也**不要**指望本协议能让你的插件拿到内建的
那些特权（文件索引、开始菜单解析等）。

## 0.1 非目标（明确不做什么）

1. **不兼容 PowerToys 现有的 WinRT 扩展格式**。
   那套格式要求 MSIX 应用身份 + out-of-proc COM server + 完整实现 40 多个接口，
   工作量以人月计，且会把 Runtoy 绑死在 MSIX 打包上。本项目不复刻它。
2. **不复刻 PowerToys Command Palette 的接口名**。
   本协议是自定义协议。真实 WinRT 契约里存在的概念（例如 `ICommandProvider.TopLevelCommands()`、
   `INotifyItemsChanged`、`ICommandProvider3.GetDockBands()`）在本协议里**没有**对应实现；
   本协议里出现的 `itemsChanged` 只是同名思路，不是 WinRT 接口。
   如果你的插件号称"兼容 PowerToys 扩展"，那是不成立的。
3. **不做沙箱**。插件以当前用户权限运行，和你手动双击它没有区别。只装你信任的插件。
4. **不允许插件驱动主程序的 UI**。插件只能给数据和三选一的 `action`。

---

## 1. 设计目标

1. **进程隔离**：每个插件是一个独立可执行文件。插件崩了、卡死、内存泄漏都拖不垮主程序。
2. **零框架依赖**：协议是纯文本 JSON，任何语言都能实现，不要求插件用 Rust。
3. **可超时**：主程序对每一次调用都设超时，慢插件只会让自己这一条结果消失，不会卡住界面。
4. **可前向演进**：未知字段必须被忽略，未知方法回标准错误码，不破坏老插件。

5. **可单机验证**：协议足够简单，用管道喂几行 JSON 就能手工测（见 17 节）。

更完整的非目标清单见 0.1 节。

---

## 2. 传输层

| 项 | 规定 |
| --- | --- |
| 载体 | 子进程的 **stdin**（主程序 → 插件）与 **stdout**（插件 → 主程序） |
| 编码 | UTF-8，不带 BOM |
| 分帧 | **JSON Lines**：一条消息一行，以单个换行符 0x0A 结尾。消息内部不得出现裸换行 |
| 反序列化容错 | 行尾若多一个回车符 0x0D（CRLF），主程序会剥掉；插件也**应该**剥掉 |
| 单行上限 | 8 MiB。超过的行被丢弃并记一条告警，连接不断开 |
| 空行 | 允许出现，双方都必须忽略（不算错误） |
| 请求方向 | **只有主程序发起请求**。v1.0 中插件不得发请求，只能发响应和通知 |
| 并发 | 主程序可能同时有多个请求在飞（多个未回的 id）。插件可以并发回复，也可以串行回复 |

**stdout 是纯协议通道。** 插件任何调试输出、日志、panic 信息都**只能写 stderr**。
往 stdout 写非协议内容会被主程序当成畸形 JSON 丢弃（并且计入协议违规计数）。

标准库或语言运行时往 stdout 打印的东西（Python 的 print、Rust 的 println!）同样违规。

---

## 3. 消息格式

JSON-RPC 2.0 的一个子集，使用其标准形状。

**请求**（主程序 → 插件）

```json
{"jsonrpc": "2.0", "id": 1, "method": "search", "params": {}}
```

**成功响应**（插件 → 主程序）

```json
{"jsonrpc": "2.0", "id": 1, "result": {}}
```

**失败响应**（插件 → 主程序）

```json
{"jsonrpc": "2.0", "id": 1, "error": {"code": -32602, "message": "invalid params", "data": null}}
```

**通知**（无 id，不期望响应）

```json
{"jsonrpc": "2.0", "method": "itemsChanged", "params": {}}
```

### 3.1 字段约定

| 字段 | 类型 | 规定 |
| --- | --- | --- |
| `jsonrpc` | string | 必须是 `"2.0"` |
| `id` | number | 主程序只用**正整数**，从 1 开始递增。插件必须原样回填同一个数值 |
| `method` | string | 见第 6 节 |
| `params` | object | 无参数时也要给 `{}`，不要省略成 `null` |
| `result` | object | 成功时与 `error` 二选一 |
| `error.code` | integer | 见第 8 节 |
| `error.message` | string | 人类可读；会进日志 |
| `error.data` | any | 可选，调试用附加信息 |

解析失败时主程序的反应：记一条 warn 日志，丢弃该行，**继续读下一行**，不结束进程。
插件对主程序发来的畸形行也应同样处理：能拿到 id 就回对应的 `-32602`，
拿不到 id 就回 `-32700`（`id` 为 `null`），然后继续。

---

## 4. 版本协商

协议版本号格式 `<major>.<minor>`，例如 `1.0`。

- **major 必须相等**。主程序是 `1.x`，插件是 `2.0` → 不兼容，插件必须拒绝。
- **minor 可以不等**，双方各自忽略自己不认识的字段与方法。
- 不兼容时插件必须回 `-32001`（PROTOCOL_VERSION_MISMATCH），然后在 stderr 说明原因并退出。
  主程序收到 `-32001`、或握手结果里的 major 不匹配、或握手超时，都会把该插件标记为
  **不兼容并停用**（不重启，见第 10 节）。

当前版本：**1.0**（`runtoy_plugin_sdk::protocol::PROTOCOL_VERSION`）。

---

## 5. 握手

主程序启动插件进程后**第一件事**就是发 `initialize`，且固定 `id = 1`。

### 5.1 initialize（主程序 → 插件）

```json
{
  "jsonrpc": "2.0",
  "id": 1,
  "method": "initialize",
  "params": {
    "protocolVersion": "1.0",
    "hostVersion": "0.1.0",
    "hostName": "Runtoy",
    "pluginId": "hello",
    "settings": {"greeting": "你好"}
  }
}
```

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `protocolVersion` | string | 主程序支持的协议版本 |
| `hostVersion` | string | 主程序自己的版本号（给插件做兼容分支用） |
| `hostName` | string | 展示用名字 |
| `pluginId` | string | 主程序从 plugin.toml 读到的期望 id；空字符串表示"你自己定" |
| `settings` | object | plugin.toml 里 `[plugin.settings]` 的内容，原样传给你 |

### 5.2 initializeResult（插件 → 主程序）

```json
{
  "jsonrpc": "2.0",
  "id": 1,
  "result": {
    "protocolVersion": "1.0",
    "pluginId": "hello",
    "name": "Hello Plugin",
    "version": "0.1.0",
    "prefixes": ["h"],
    "capabilities": {"defaults": true}
  }
}
```

| 字段 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `protocolVersion` | string | 是 | 插件实现的协议版本，major 必须等于 1 |
| `pluginId` | string | 是 | 插件 id，只用 `[a-z0-9_-]`。为空时主程序用 plugin.toml 的 id |
| `name` | string | 是 | 展示名，可含中文 |
| `version` | string | 是 | 插件版本 |
| `prefixes` | string[] | 否 | 激活前缀，**每个元素必须是单个字符**，如 `["h", "&"]` |
| `capabilities.defaults` | bool | 否 | 为 true 时主程序才会调用 defaults；默认 false |

回应 initialize 之后主程序才认为插件可用。在此之前收到的任何 search 都不该发生；
插件若收到"还没握手就来 search"的情况，应回 `-32002`（NOT_INITIALIZED）。

initialize 只允许一次。第二次收到必须回 `-32600`。

---

## 6. 方法

### 6.1 search

请求：

```json
{
  "jsonrpc": "2.0",
  "id": 2,
  "method": "search",
  "params": {
    "query": {
      "raw": "hello world",
      "prefix": null,
      "text": "hello world",
      "tokens": ["hello", "world"]
    },
    "limit": 8
  }
}
```

响应：

```json
{"jsonrpc": "2.0", "id": 2, "result": {"items": []}}
```

- `limit` 是**上限**，返回数量必须小于等于 limit。主程序会再截断一次，但请不要浪费带宽。
- 返回顺序即展示顺序，**最好的排最前**。主程序保留你的顺序，不会重排。
- `score` 只用于和其他 Provider 的结果做全局混排，越大越靠前。
- 查不到就返回空 items，这不是错误。
- 典型耗时预算 **500 ms**（主程序默认超时）。超过这个时间的插件会被当成"超时"处理。

### 6.2 defaults（可选）

主程序在**查询为空**时调用它，用来展示"不带输入时的推荐项"。

请求：

```json
{"jsonrpc": "2.0", "id": 3, "method": "defaults", "params": {"limit": 5}}
```

响应形状与 search 相同：`{"items": [...]}`。

若 `initializeResult.capabilities.defaults` 为 false（或不给），主程序不会调用；
即使调用了，插件也可以回 `-32004`（UNSUPPORTED_CAPABILITY），主程序会记住并且不再调用。
回 `-32601` 效果相同。

### 6.3 execute

用户在某条结果上按了回车。

**params 就是那条 Item 对象本身**，不是 `{"item": ...}` 那种包一层的形式。

请求：

```json
{
  "jsonrpc": "2.0",
  "id": 4,
  "method": "execute",
  "params": {
    "id": "hello:0",
    "title": "你好，hello",
    "subtitle": "来自 hello 插件",
    "icon": {"type": "glyph", "value": "\uE8BD"},
    "source": "plugin:hello",
    "score": 900,
    "action": {"type": "copy_text", "value": "你好，hello"}
  }
}
```

成功响应：

```json
{"jsonrpc": "2.0", "id": 4, "result": {"ok": true, "message": null}}
```

失败有**两种**合法写法，主程序都认：

1. 业务失败用错误响应（推荐，能带错误码）：

```json
{"jsonrpc": "2.0", "id": 4, "error": {"code": -32003, "message": "找不到这个条目了"}}
```

2. 轻量失败用 `ok: false`：

```json
{"jsonrpc": "2.0", "id": 4, "result": {"ok": false, "message": "找不到这个条目了"}}
```

主程序两种都会把 message 显示给用户。**不要**既不回包又不退出 —— 那会吃到 2 s 超时。

---

## 7. 通知

通知没有 id，收到后**不得**回包。

### 7.1 itemsChanged（插件 → 主程序）

插件的结果集发生了变化（后台索引刷新完、配置被改、缓存过期……），主动告诉主程序可以重查了。

```json
{"jsonrpc": "2.0", "method": "itemsChanged", "params": {"pluginId": "hello", "reason": "index refreshed"}}
```

| 字段 | 必填 | 说明 |
| --- | --- | --- |
| `pluginId` | 是 | 插件自己的 id |
| `reason` | 否 | 给人看的说明，进日志 |

主程序收到后把该插件的 revision 计数器 +1。应用层可以据此决定要不要重新查询。
发这个通知不需要节流到微秒级，但请不要在循环里疯狂发。

### 7.2 shutdown（主程序 → 插件）

主程序要退出或要热替换插件时发：

```json
{"jsonrpc": "2.0", "method": "shutdown", "params": {"reason": "host exit"}}
```

插件收到后应当：保存状态、在 **300 ms** 内退出（exit code 0 最好，非 0 也接受）。
超时后主程序直接终止进程（TerminateProcess）。收到 shutdown 后可以回一个 `{"ok": true}`
响应（如果主程序用的是请求形式），也可以什么都不回直接退出，两种都合法。

---

## 8. 错误码

### 8.1 标准 JSON-RPC 码

| code | 名称 | 何时用 |
| --- | --- | --- |
| `-32700` | PARSE_ERROR | 收到不是合法 JSON 的行 |
| `-32600` | INVALID_REQUEST | JSON 合法但不是合法请求（例如重复 initialize） |
| `-32601` | METHOD_NOT_FOUND | 不认识的方法名 |
| `-32602` | INVALID_PARAMS | 参数结构不对 / 必填字段缺失 |
| `-32603` | INTERNAL_ERROR | 插件内部未预期的错误 |

### 8.2 本协议自定义业务码（-32000..-32099，服务端保留段）

| code | 名称 | 何时用 |
| --- | --- | --- |
| `-32001` | PROTOCOL_VERSION_MISMATCH | major 版本不匹配 |
| `-32002` | NOT_INITIALIZED | 握手前就调用了别的方法 |
| `-32003` | EXECUTE_FAILED | execute 的业务失败 |
| `-32004` | UNSUPPORTED_CAPABILITY | 该插件没实现这个方法（如 defaults） |
| `-32005` | PLUGIN_BUSY | 插件正忙，暂时无法服务（主程序丢弃本次结果） |
| `-32010` | ITEM_NOT_FOUND | execute 时那条 Item 已经不存在了 |

`-32006` ~ `-32009`、`-32011` ~ `-32099` 保留，不要用。

### 8.3 主程序内部的错误码（不上线）

主程序自己产生、不会出现在线缆上的错误（超时、进程崩溃、重启次数耗尽……）定义在
`runtoy_plugin_host::PluginError` 里，只是内部状态，插件不需要关心。
唯一例外：超时对插件是可见的 —— 主程序不会通知你超时了，但在你下一次收到请求前，
这条请求的 id 已经被丢弃，你之后即使回了包也会被当成"未知 id"丢掉（无害）。

---

## 9. 超时

| 阶段 | 默认超时 | 超时后的行为 |
| --- | --- | --- |
| initialize（握手） | 5000 ms | 判定启动失败：杀掉进程、记录诊断、该插件不加载 |
| search | **500 ms** | 丢弃本次结果（当空数组），**不杀进程**，超时计数 +1 |
| defaults | 500 ms | 同上 |
| execute | 2000 ms | 向用户报"执行超时"，不杀进程 |
| shutdown 宽限期 | 300 ms | 之后强制终止进程 |

超时不代表插件坏了：主程序继续使用它。只有"连续 5 次超时"才会进入 30 s 冷却
（冷却期内直接短路返回空结果，不发请求，保护界面延迟），冷却结束自动恢复。

---

## 10. 崩溃与重启

| 事件 | 主程序的反应 |
| --- | --- |
| stdout 关闭（EOF） | 认为进程已退出，标记 unhealthy，所有在飞请求以"崩溃"失败，之后按退避重启 |
| 写 stdin 报错（EPIPE） | 同上（插件已经死了） |
| 插件退出码非 0 | 与 EOF 相同处理；退出码记进日志 |
| 插件卡死不回 | 见第 9 节：单次超时不算崩溃 |
| 连续崩溃 | 指数退避重启（200 ms → 400 ms → 800 ms → … 上限 5 s），**最多 3 次** |
| 超过重启上限 | 永久停用该插件（本次会话），记录诊断。不影响其他插件 |
| 重启后连续健康 60 s | 重启计数归零 |

重启时主程序会重新走一遍完整握手，插件不需要保留任何状态 —— **每次启动都是冷启动**。

---

## 11. 日志约定

- 插件的日志**全部**写 stderr，一行一条，纯文本，不要 JSON Lines（主程序不会解析）。
- 主程序把插件的 stderr 逐行转发进自己的 tracing（info 级别，带插件 id）。
- 允许插件在 stderr 上输出中文。
- 插件的 stdout 里**一个字节的日志都不能有**。

---

## 12. 数据结构：JSON 与 Rust 一一对应

以下结构是 `crates/runtoy-types/src/lib.rs` 里 `Item` / `Icon` / `Action` / `Query`
的线缆表示。**字段名必须逐字一致**；多出的字段主程序会忽略，缺必填字段会导致该条被丢弃并记告警。

### 12.1 Query

| JSON 字段 | Rust 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `raw` | `String` | 是 | 用户原样输入 |
| `prefix` | `Option<char>` → JSON 单字符串或 null | 否 | 激活前缀，如 `">"` |
| `text` | `String` | 是 | 去掉前缀并 trim 之后的内容 |
| `tokens` | `[String]` | 是 | text 按空白切分并小写化 |

### 12.2 Item

| JSON 字段 | Rust 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `id` | `String` | 是 | 插件内稳定唯一，建议 `"<pluginId>:<n>"` |
| `title` | `String` | 是 | 主标题 |
| `subtitle` | `String` | 否（默认空串） | 副标题 |
| `icon` | `Icon`（tagged） | 是 | 见 12.3 |
| `source` | `String` | 否 | 插件填自己的 id；主程序会覆盖为 `plugin:<id>` |
| `score` | `i32` | 否（默认 0） | 越大越靠前 |
| `action` | `Action`（tagged） | 是 | 见 12.4 |

> 注意：source 由主程序统一改写成 `plugin:<pluginId>`，插件填什么都会被覆盖。
> 而 execute 时回传给你的 Item 里 source 就是这个改写后的值。

### 12.3 Icon —— adjacently tagged（type + value）

```json
{"type": "glyph", "value": "\uE8BD"}
{"type": "file",  "value": "C:\\Windows\\notepad.exe"}
{"type": "url",   "value": "https://example.com/a.png"}
{"type": "none"}
```

| type | value | 对应 Rust |
| --- | --- | --- |
| `glyph` | string | `Icon::Glyph(String)` —— Segoe Fluent Icons / MDL2 的单个私用区字符 |
| `file` | string | `Icon::File(PathBuf)` —— 磁盘路径，必须是合法 UTF-8 |
| `url` | string | `Icon::Url(String)` |
| `none` | **不要给 value** | `Icon::None` |

### 12.4 Action —— adjacently tagged

```json
{"type": "open",      "value": "C:\\Windows\\notepad.exe"}
{"type": "open_url",  "value": "https://github.com"}
{"type": "copy_text", "value": "hello world"}
{"type": "spawn",     "value": {"program": "C:\\Windows\\System32\\cmd.exe", "args": ["/c", "dir"]}}
{"type": "internal",  "value": "settings:network"}
{"type": "none"}
```

| type | value | 对应 Rust |
| --- | --- | --- |
| `open` | string | `Action::Open(PathBuf)` —— 交给 shell 打开（exe / lnk / 文档 / 文件夹） |
| `open_url` | string | `Action::OpenUrl(String)` |
| `copy_text` | string | `Action::CopyText(String)` |
| `spawn` | object `{program: string, args: string[]}` | `Action::Spawn { program, args }` |
| `internal` | string | `Action::Internal(String)` |
| `none` | **不要给 value** | `Action::None` |

**action 与 execute 的关系**：action 描述"应用层拿到这条结果后干什么"，是给主程序用的；
execute 是"插件自己来做这件事"的钩子。两者不冲突：

- 如果插件希望主程序执行标准动作（打开程序、开网址、复制文本），填好 action，
  execute 返回成功即可，主程序会照着 action 做。
- 如果插件要做只有自己知道怎么做的事（打 API、写数据库），填 action 为 none，
  在 execute 里实现。

---

## 13. 完整报文示例

下面的例子按时间顺序排列，可以当成一次完整会话读。为便于阅读有的地方省略了空白压缩。

### 13.1 握手请求（主程序 → 插件）

```json
{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"1.0","hostVersion":"0.1.0","hostName":"Runtoy","pluginId":"hello","settings":{"greeting":"你好"}}}
```

### 13.2 握手响应（插件 → 主程序）

```json
{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"1.0","pluginId":"hello","name":"Hello Plugin","version":"0.1.0","prefixes":["h"],"capabilities":{"defaults":true}}}
```

### 13.3 search 请求（主程序 → 插件）

```json
{"jsonrpc":"2.0","id":2,"method":"search","params":{"query":{"raw":"hello","prefix":null,"text":"hello","tokens":["hello"]},"limit":5}}
```

### 13.4 search 响应（插件 → 主程序）

```json
{"jsonrpc":"2.0","id":2,"result":{"items":[{"id":"hello:0","title":"你好，hello","subtitle":"来自 hello 插件","icon":{"type":"glyph","value":"\uE8BD"},"source":"hello","score":900,"action":{"type":"copy_text","value":"你好，hello"}},{"id":"hello:1","title":"打开 hello 的文档","subtitle":"来自 hello 插件","icon":{"type":"none"},"source":"hello","score":700,"action":{"type":"open_url","value":"https://example.com/hello"}}]}}
```

格式化看是这样：

```json
{
  "jsonrpc": "2.0",
  "id": 2,
  "result": {
    "items": [
      {
        "id": "hello:0",
        "title": "你好，hello",
        "subtitle": "来自 hello 插件",
        "icon": {"type": "glyph", "value": "\uE8BD"},
        "source": "hello",
        "score": 900,
        "action": {"type": "copy_text", "value": "你好，hello"}
      },
      {
        "id": "hello:1",
        "title": "打开 hello 的文档",
        "subtitle": "来自 hello 插件",
        "icon": {"type": "none"},
        "source": "hello",
        "score": 700,
        "action": {"type": "open_url", "value": "https://example.com/hello"}
      }
    ]
  }
}
```

### 13.5 execute 请求（主程序 → 插件）

```json
{"jsonrpc":"2.0","id":3,"method":"execute","params":{"id":"hello:0","title":"你好，hello","subtitle":"来自 hello 插件","icon":{"type":"glyph","value":"\uE8BD"},"source":"plugin:hello","score":900,"action":{"type":"copy_text","value":"你好，hello"}}}
```

### 13.6 execute 成功响应（插件 → 主程序）

```json
{"jsonrpc":"2.0","id":3,"result":{"ok":true,"message":null}}
```

### 13.7 execute 业务失败响应（插件 → 主程序）

```json
{"jsonrpc":"2.0","id":3,"error":{"code":-32003,"message":"该条目已被删除"}}
```

### 13.8 defaults 请求与响应

```json
{"jsonrpc":"2.0","id":4,"method":"defaults","params":{"limit":3}}
{"jsonrpc":"2.0","id":4,"result":{"items":[{"id":"hello:tip","title":"试试输入 h hello","subtitle":"hello 插件","icon":{"type":"glyph","value":"\uE945"},"source":"hello","score":100,"action":{"type":"internal","value":"plugin:hello:tips"}}]}}
```

### 13.9 插件主动通知结果变了

```json
{"jsonrpc":"2.0","method":"itemsChanged","params":{"pluginId":"hello","reason":"后台索引刷新完成"}}
```

### 13.10 主程序要求退出

```json
{"jsonrpc":"2.0","method":"shutdown","params":{"reason":"host exit"}}
```

### 13.11 版本不兼容

```json
{"jsonrpc":"2.0","id":1,"error":{"code":-32001,"message":"plugin speaks 2.0, host requested 1.0","data":{"pluginVersion":"2.0","hostVersion":"1.0"}}}
```

### 13.12 畸形行

假设插件往 stdout 打了一行 `debug: starting up`：

```text
debug: starting up
```

主程序记一条告警、丢弃该行、继续读。若收到的是带 id 但参数类型错的合法 JSON：

```json
{"jsonrpc":"2.0","id":5,"method":"search","params":"这不是对象"}
```

插件应回：

```json
{"jsonrpc":"2.0","id":5,"error":{"code":-32602,"message":"invalid params: expected object, got string"}}
```

---

## 14. 插件目录布局与 plugin.toml

主程序扫描 `<pluginsDir>/<任意子目录>/`，每个子目录是一个插件：

```text
plugins/
  hello-plugin/
    plugin.toml
    hello-plugin.exe
  another/
    other.exe            <- 没有 plugin.toml 也行
```

### 14.1 plugin.toml（可选）

```toml
[plugin]
id = "hello"                                   # 必填，[a-z0-9_-]
name = "Hello Plugin"                          # 可选，缺省用 id
version = "0.1.0"                              # 可选
description = "示例插件"                        # 可选
entry = "hello-plugin.exe"                     # 必填，相对插件目录（也可写绝对路径）
prefixes = ["h"]                               # 可选，单字符
enabled = true                                 # 可选，默认 true

[plugin.settings]                              # 可选，原样发给插件的 initialize
greeting = "你好"
```

**没有 plugin.toml 时**：主程序把目录名当 id，目录里若只有一个 .exe 就用它当入口，
name / version / prefixes 全部以握手结果为准。所以严格说 plugin.toml 里的
name / version / prefixes 都可以省，最终以 initializeResult 为准。

### 14.1.1 插件 crate 与 workspace 的关系（Rust 插件作者必读）

插件 crate **不在 Runtoy 根 workspace 的 members 里**，这是设计取舍：

- 插件是**独立发布的 exe**，不应该和主程序一起编译，也不应该被主程序的版本号绑架。
- 代价是：插件**不受** workspace 的 `[workspace.dependencies]` 统一版本约束，
  也**不受** workspace 的 MSRV 约束。

所以 `plugins/hello-plugin/Cargo.toml` 里有三件事必须注意：

```toml
# 1. 空的 [workspace] 表让它成为自己的 workspace 根。
#    没有这一行，根目录的 members 通配符可能把它吸进去，导致插件被当成主程序的一部分编译。
[workspace]

[dependencies]
# 2. 依赖必须写全：path 依赖指到 crates/runtoy-plugin-sdk，
#    版本号自己维护，不要假设能从 workspace 继承。
runtoy-plugin-sdk = { path = "../../crates/runtoy-plugin-sdk" }
```

3. 插件不要依赖 `runtoy-types`：那是主程序的内部契约 crate，插件是独立进程，
   只需要 SDK 里的线缆类型。

CI 会用 `cargo build --manifest-path plugins/hello-plugin/Cargo.toml` 单独编译示例插件，
所以 path 依赖务必写对。

### 14.2 启动方式

主程序用 `Command::new(entry)` 直接拉起可执行文件：

- **不带任何命令行参数**（配置走 initialize 的 settings）
- 工作目录 = 插件目录
- stdin / stdout 是管道，stderr 也是管道（被转发进日志）
- Windows 上带 CREATE_NO_WINDOW，不会闪黑框

---

## 15. 六种故障场景的处理矩阵（宿主实现必须满足）

| 场景 | 宿主行为 | 用户看到的 |
| --- | --- | --- |
| 插件不存在（entry 路径没有文件） | `PluginError::EntryNotFound`，该插件不进入列表，记诊断 | 少一个来源，其余正常 |
| 启动失败（权限/架构不对/不是 PE） | `PluginError::Spawn`，不进入列表，记诊断 | 同上 |
| 握手超时（5 s 无 initializeResult） | 杀进程、`PluginError::HandshakeTimeout`、不进入列表 | 同上 |
| search 超时（500 ms） | 返回空 Vec，超时计数 +1，**不杀进程** | 该来源结果消失，下次查询又回来 |
| 返回畸形 JSON | 丢弃该行、记告警、协议违规计数 +1；对应请求最终按超时失败 | 同上 |
| 进程中途崩溃 | 在飞请求立即失败、标记 unhealthy、下次查询按退避重启（最多 3 次） | 短暂消失后恢复，或彻底停用 |

**全部六种都不允许 panic、不允许影响其他插件、不允许影响主程序。**

---

## 16. 第三方实现清单（照这个抄）

1. 启动后阻塞读 stdin，一行一条 JSON。
2. 收到 initialize：校验 major 版本 → 回 initializeResult。
3. 收到 search：按 query.text / query.tokens 过滤，最多 limit 条，每条序列化成第 12.2 节的
   Item → 回 `{"items": [...]}`。
4. 收到 execute：对 params.id 干活 → 回 `{"ok": true, "message": null}`。
5. 收到 shutdown：清干净，退出。
6. 认不出的方法回 `-32601`；参数不对回 `-32602`。
7. 所有日志写 stderr。
8. 不要往 stdout 打任何非协议内容，包括 panic 回溯（大多数语言默认 panic 走 stderr，没问题）。
---

## 17. 手工验证：不写宿主也能测自己的插件

插件就是一个普通控制台程序。用管道喂几行 JSON 就能看到完整的协议往返，
这对任何语言都成立。

### 17.1 PowerShell

```powershell
@'
{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"1.0","hostVersion":"0.1.0","hostName":"Runtoy","pluginId":"hello","settings":{}}}
{"jsonrpc":"2.0","id":2,"method":"search","params":{"query":{"raw":"abc","prefix":null,"text":"abc","tokens":["abc"]},"limit":2}}
{"jsonrpc":"2.0","method":"shutdown","params":{"reason":"manual"}}
'@ | .\hello-plugin.exe
```

stdout 上应当出现两行 JSON（握手响应 + search 响应），顺序与请求一致。
日志应当只出现在 stderr。

### 17.2 bash / zsh

```bash
printf '%s\n' \
  '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"1.0"}}' \
  '{"jsonrpc":"2.0","id":2,"method":"search","params":{"query":{"text":"abc"},"limit":2}}' \
  | ./hello-plugin
```

### 17.3 自查清单

- [ ] 握手响应里的 protocolVersion 是 1.0，pluginId 非空。
- [ ] 每条响应都能和请求的 id 对上。
- [ ] stdout 只有 JSON 行；把 stdout 单独重定向到文件后，文件里每一行都能被
      ConvertFrom-Json 解析。
- [ ] 收到 shutdown 后进程退出。
- [ ] 收到不认识的 method 回 -32601，进程不退出。
- [ ] 收到畸形 JSON 回 -32700（id 为 null），进程不退出。

---

## 18. 版本历史

| 版本 | 变更 |
| --- | --- |
| 1.0 | 首版：initialize / search / defaults / execute / itemsChanged / shutdown，六种故障矩阵，JSON 结构对照表。 |
