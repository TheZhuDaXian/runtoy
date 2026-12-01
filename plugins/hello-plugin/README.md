# hello-plugin

Runtoy 插件协议的参考实现，同时是协议的冒烟测试：**它能被加载，就说明传输、握手、
search 和 execute 全链路是通的。**

## 它演示什么

| 协议要点 | 在代码里的位置 |
| --- | --- |
| 握手：id / name / version / prefixes | `impl PluginHandler::id/name/version/prefixes` |
| 从 plugin.toml 读配置 | `initialize()` 里读 `params.settings["greeting"]` |
| 校验协议版本 | `default_initialize_check(params)?` |
| search 返回 Item 数组 | `search()` |
| 空查询走 defaults | `supports_defaults()` + `defaults()` |
| execute | `execute()`，只写一行 stderr |
| 日志只走 stderr | 所有 `eprintln!` |

## 构建与安装

```powershell
# 在 plugins/hello-plugin 目录里
cargo build --release

# 装到用户插件目录
$dest = "$env:APPDATA\Runtoy\plugins\hello-plugin"
New-Item -ItemType Directory -Force -Path $dest | Out-Null
Copy-Item target\release\hello-plugin.exe $dest
Copy-Item plugin.toml $dest
```

重启 Runtoy 后，输入 `h` 或 `h 任意文字` 就能看到这个插件的结果。

## 手动调试

这个插件是一个普通控制台程序，可以直接用管道喂协议报文：

```powershell
@'
{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"1.0","hostVersion":"0.1.0","hostName":"Runtoy","pluginId":"hello","settings":{"greeting":"hi"}}}
{"jsonrpc":"2.0","id":2,"method":"search","params":{"query":{"raw":"abc","prefix":null,"text":"abc","tokens":["abc"]},"limit":2}}
{"jsonrpc":"2.0","method":"shutdown","params":{"reason":"manual"}}
'@ | .\target\release\hello-plugin.exe
```

stdout 上应当出现两行 JSON（握手响应 + search 响应），日志在 stderr。

## 目录说明

- **不在根 workspace 里**：`Cargo.toml` 里那个空的 `[workspace]` 表让它成为独立的
  workspace 根，避免被根目录的 members 通配符吸进去。插件是**独立发布的 exe**，不应该
  和主程序一起编译。
- 依赖只有 `runtoy-plugin-sdk`（path 依赖），**不依赖 `runtoy-types`**：插件是独立进程，
  不该链接主程序的内部契约 crate。
