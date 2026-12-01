//! The plugin-side server loop.
//!
//! Implement [PluginHandler] and call [run]; this module owns the handshake,
//! method dispatch, error mapping, item truncation and clean shutdown. A plugin
//! author never touches JSON-RPC directly.
//!
//! The loop is deliberately **synchronous and single threaded**: the host
//! pipelines few requests per plugin, and a blocking loop keeps plugin code
//! trivially correct. Spawn your own threads if you need a background index.

use std::io::{BufRead, BufReader, Write};
use std::process::ExitCode;

use crate::error::SdkError;
use crate::io::{JsonLineReader, JsonLineWriter};
use crate::protocol::{
    codes, version_compatible, DefaultsParams, ErrorObject, ExecuteResult, InitializeParams,
    InitializeResult, ItemJson, QueryJson, SearchParams, SearchResult, WireMessage,
    PROTOCOL_VERSION,
};

/// What an [PluginHandler] reports after the user pressed Enter.
///
/// `Eq` is deliberately not derived: [`ErrorObject`] carries an optional
/// `serde_json::Value` payload, which is only `PartialEq`.
#[derive(Debug, Clone, PartialEq)]
pub enum ExecuteOutcome {
    /// The action succeeded. The host now performs the item's action itself.
    Ok,
    /// The action failed for a business reason; the message is shown to the user.
    Failed(String),
    /// The action failed with a specific protocol error code.
    Error(ErrorObject),
}

impl ExecuteOutcome {
    /// Shorthand for the Failed variant.
    pub fn failed(message: impl Into<String>) -> Self {
        Self::Failed(message.into())
    }
}

/// The whole surface a plugin author implements.
///
/// Only [PluginHandler::search] and [PluginHandler::execute] have no useful
/// default; everything else can be left alone.
pub trait PluginHandler {
    /// Stable plugin id, lowercase letters digits underscore and dash.
    fn id(&self) -> &str;

    /// Display name shown in the host UI; may contain non-ASCII.
    fn name(&self) -> &str;

    /// Plugin version string.
    fn version(&self) -> &str {
        "0.0.0"
    }

    /// Activation prefixes. Every element must be exactly one character.
    fn prefixes(&self) -> Vec<String> {
        Vec::new()
    }

    /// Optional one-line description.
    fn description(&self) -> Option<String> {
        None
    }

    /// Advertise that this plugin implements [PluginHandler::defaults].
    fn supports_defaults(&self) -> bool {
        false
    }

    /// Return at most `limit` items for `query`, best first.
    fn search(&self, query: &QueryJson, limit: usize) -> Vec<ItemJson>;

    /// Items shown when the query is empty.
    ///
    /// Only called when [PluginHandler::supports_defaults] returns true.
    fn defaults(&self, limit: usize) -> Vec<ItemJson> {
        let _ = limit;
        Vec::new()
    }

    /// Perform the item.
    ///
    /// Return the Ok variant to let the host apply the item's own action, or do
    /// the work yourself and give the item an action of none.
    fn execute(&self, item: &ItemJson) -> ExecuteOutcome;

    /// Inspect the handshake before the plugin accepts it.
    ///
    /// The default implementation rejects a major protocol mismatch with
    /// [codes::PROTOCOL_VERSION_MISMATCH]. Override it to read the settings that
    /// the host passed in, but keep the version check by delegating to
    /// [default_initialize_check] first.
    fn initialize(&mut self, params: &InitializeParams) -> Result<(), ErrorObject> {
        default_initialize_check(params)
    }

    /// Called once when the host asks the plugin to exit. Clean up here.
    fn shutdown(&mut self) {}
}

/// The version check every plugin should keep: only the major part must match.
pub fn default_initialize_check(params: &InitializeParams) -> Result<(), ErrorObject> {
    if version_compatible(&params.protocol_version, PROTOCOL_VERSION) {
        Ok(())
    } else {
        Err(ErrorObject::new(
            codes::PROTOCOL_VERSION_MISMATCH,
            format!(
                "plugin speaks {PROTOCOL_VERSION}, host requested {}",
                params.protocol_version
            ),
        )
        .with_data(serde_json::json!({
            "pluginVersion": PROTOCOL_VERSION,
            "hostVersion": params.protocol_version,
        })))
    }
}

/// Run the plugin against stdin/stdout and return the process exit code.
///
/// This is what a plugin's main returns:
///
/// ```text
/// fn main() -> std::process::ExitCode {
///     runtoy_plugin_sdk::run(MyPlugin::new())
/// }
/// ```
///
/// Errors are logged to stderr; the exit code is 1 for an i/o failure on the
/// protocol channel and 0 for a normal shutdown.
pub fn run<H: PluginHandler>(handler: H) -> ExitCode {
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    match run_with(handler, stdin.lock(), stdout.lock()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            // stderr only: stdout belongs to the protocol.
            eprintln!("[runtoy-plugin] fatal: {error}");
            ExitCode::FAILURE
        }
    }
}

/// The same loop as [run] but over arbitrary streams, which is what the tests use.
pub fn run_with<H: PluginHandler, R: BufRead, W: Write>(
    mut handler: H,
    reader: R,
    writer: W,
) -> Result<(), SdkError> {
    let mut reader = JsonLineReader::new(BufReader::new(reader));
    let mut writer = JsonLineWriter::new(writer);
    let mut initialized = false;

    tracing::info!(plugin = handler.id(), "plugin starting");

    loop {
        let line = match reader.next_line() {
            Ok(Some(line)) => line,
            Ok(None) => {
                tracing::info!(plugin = handler.id(), "stdin closed, exiting");
                return Ok(());
            }
            Err(SdkError::LineTooLong { limit }) => {
                tracing::warn!(limit, "dropping overlong protocol line");
                continue;
            }
            Err(error) => {
                tracing::error!(%error, "protocol channel failed");
                return Err(error);
            }
        };

        if line.trim().is_empty() {
            continue;
        }

        let message: WireMessage = match serde_json::from_str(&line) {
            Ok(message) => message,
            Err(error) => {
                tracing::warn!(%error, "malformed json on stdin");
                send(
                    &mut writer,
                    &WireMessage::failure(
                        None,
                        ErrorObject::new(codes::PARSE_ERROR, format!("invalid json: {error}")),
                    ),
                )?;
                continue;
            }
        };

        if message.is_response() {
            // The plugin never sends requests, so a response is a peer mistake.
            tracing::warn!("ignoring unexpected response from host");
            continue;
        }

        let request = match message.as_request() {
            Some(request) => request,
            None => {
                if let Some(notification) = message.as_notification() {
                    if notification.method == crate::protocol::methods::SHUTDOWN {
                        tracing::info!(plugin = handler.id(), "shutdown requested");
                        handler.shutdown();
                        return Ok(());
                    }
                    tracing::debug!(method = %notification.method, "ignoring notification");
                }
                continue;
            }
        };

        match request.method.as_str() {
            crate::protocol::methods::INITIALIZE => {
                if initialized {
                    send(
                        &mut writer,
                        &WireMessage::failure(
                            Some(request.id),
                            ErrorObject::new(
                                codes::INVALID_REQUEST,
                                "initialize may only be sent once",
                            ),
                        ),
                    )?;
                    continue;
                }
                let params: InitializeParams = match message.params_as() {
                    Ok(params) => params,
                    Err(error) => {
                        send(
                            &mut writer,
                            &WireMessage::failure(
                                Some(request.id),
                                ErrorObject::new(
                                    codes::INVALID_PARAMS,
                                    format!("invalid initialize params: {error}"),
                                ),
                            ),
                        )?;
                        continue;
                    }
                };
                if let Err(error) = handler.initialize(&params) {
                    tracing::error!(%error, "handshake rejected");
                    send(&mut writer, &WireMessage::failure(Some(request.id), error))?;
                    return Ok(());
                }
                initialized = true;
                let result = build_handshake(&handler);
                send_ok(&mut writer, request.id, &result)?;
            }
            crate::protocol::methods::SEARCH => {
                if !initialized {
                    send(
                        &mut writer,
                        &WireMessage::failure(
                            Some(request.id),
                            ErrorObject::new(codes::NOT_INITIALIZED, "call initialize first"),
                        ),
                    )?;
                    continue;
                }
                let params: SearchParams = match message.params_as() {
                    Ok(params) => params,
                    Err(error) => {
                        send(
                            &mut writer,
                            &WireMessage::failure(
                                Some(request.id),
                                ErrorObject::new(
                                    codes::INVALID_PARAMS,
                                    format!("invalid search params: {error}"),
                                ),
                            ),
                        )?;
                        continue;
                    }
                };
                let items = handler.search(&params.query, params.limit);
                send_ok(
                    &mut writer,
                    request.id,
                    &SearchResult {
                        items: truncate(items, params.limit),
                    },
                )?;
            }
            crate::protocol::methods::DEFAULTS => {
                if !initialized {
                    send(
                        &mut writer,
                        &WireMessage::failure(
                            Some(request.id),
                            ErrorObject::new(codes::NOT_INITIALIZED, "call initialize first"),
                        ),
                    )?;
                    continue;
                }
                if !handler.supports_defaults() {
                    send(
                        &mut writer,
                        &WireMessage::failure(
                            Some(request.id),
                            ErrorObject::new(
                                codes::UNSUPPORTED_CAPABILITY,
                                "this plugin does not implement defaults",
                            ),
                        ),
                    )?;
                    continue;
                }
                let params: DefaultsParams = match message.params_as() {
                    Ok(params) => params,
                    Err(error) => {
                        send(
                            &mut writer,
                            &WireMessage::failure(
                                Some(request.id),
                                ErrorObject::new(
                                    codes::INVALID_PARAMS,
                                    format!("invalid defaults params: {error}"),
                                ),
                            ),
                        )?;
                        continue;
                    }
                };
                let items = handler.defaults(params.limit);
                send_ok(
                    &mut writer,
                    request.id,
                    &SearchResult {
                        items: truncate(items, params.limit),
                    },
                )?;
            }
            crate::protocol::methods::EXECUTE => {
                if !initialized {
                    send(
                        &mut writer,
                        &WireMessage::failure(
                            Some(request.id),
                            ErrorObject::new(codes::NOT_INITIALIZED, "call initialize first"),
                        ),
                    )?;
                    continue;
                }
                let item: ItemJson = match message.params_as() {
                    Ok(item) => item,
                    Err(error) => {
                        send(
                            &mut writer,
                            &WireMessage::failure(
                                Some(request.id),
                                ErrorObject::new(
                                    codes::INVALID_PARAMS,
                                    format!("invalid execute params: {error}"),
                                ),
                            ),
                        )?;
                        continue;
                    }
                };
                match handler.execute(&item) {
                    ExecuteOutcome::Ok => send_ok(
                        &mut writer,
                        request.id,
                        &ExecuteResult {
                            ok: true,
                            message: None,
                        },
                    )?,
                    ExecuteOutcome::Failed(message) => send_ok(
                        &mut writer,
                        request.id,
                        &ExecuteResult {
                            ok: false,
                            message: Some(message),
                        },
                    )?,
                    ExecuteOutcome::Error(error) => {
                        tracing::warn!(%error, "execute failed");
                        send(&mut writer, &WireMessage::failure(Some(request.id), error))?;
                    }
                }
            }
            other => {
                tracing::warn!(method = other, "unknown method");
                send(
                    &mut writer,
                    &WireMessage::failure(
                        Some(request.id),
                        ErrorObject::new(
                            codes::METHOD_NOT_FOUND,
                            format!("unknown method: {other}"),
                        ),
                    ),
                )?;
            }
        }
    }
}

/// Build the handshake result from the handler, downgrading illegal prefixes.
fn build_handshake<H: PluginHandler>(handler: &H) -> InitializeResult {
    let mut prefixes = Vec::new();
    for prefix in handler.prefixes() {
        if prefix.chars().count() == 1 {
            prefixes.push(prefix);
        } else {
            tracing::warn!(%prefix, "ignoring activation prefix that is not one character");
        }
    }
    let id = handler.id();
    let name = handler.name();
    InitializeResult {
        protocol_version: PROTOCOL_VERSION.to_string(),
        plugin_id: if id.is_empty() {
            name.to_lowercase().replace(' ', "-")
        } else {
            id.to_string()
        },
        name: name.to_string(),
        version: handler.version().to_string(),
        prefixes,
        capabilities: crate::protocol::Capabilities {
            defaults: handler.supports_defaults(),
        },
        description: handler.description(),
    }
}

/// Keep at most `limit` items, preserving the plugin's ordering.
fn truncate(mut items: Vec<ItemJson>, limit: usize) -> Vec<ItemJson> {
    if items.len() > limit {
        items.truncate(limit);
    }
    items
}

/// Serialize a success result into a JSON-RPC envelope.
fn send_ok<W: Write, T: serde::Serialize>(
    writer: &mut JsonLineWriter<W>,
    id: u64,
    result: &T,
) -> Result<(), SdkError> {
    let value = serde_json::to_value(result)?;
    send(writer, &WireMessage::success(id, value))
}

/// Write one message and flush.
fn send<W: Write>(writer: &mut JsonLineWriter<W>, message: &WireMessage) -> Result<(), SdkError> {
    writer.write(message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{ActionJson, IconJson};
    use std::io::Cursor;

    /// A handler that echoes the query back as several items.
    struct Echo;

    impl PluginHandler for Echo {
        fn id(&self) -> &str {
            "echo"
        }
        fn name(&self) -> &str {
            "Echo Plugin"
        }
        fn version(&self) -> &str {
            "0.1.0"
        }
        fn prefixes(&self) -> Vec<String> {
            vec!["e".to_string(), "too long".to_string()]
        }
        fn supports_defaults(&self) -> bool {
            true
        }
        fn search(&self, query: &QueryJson, limit: usize) -> Vec<ItemJson> {
            // Deliberately returns more than the limit to prove truncation.
            (0..limit + 3)
                .map(|i| {
                    ItemJson::new(
                        format!("echo:{i}"),
                        format!("echo {}", query.text),
                        ActionJson::CopyText(query.text.clone()),
                    )
                    .with_icon(IconJson::Glyph("\u{e8bd}".to_string()))
                    .with_score(500)
                })
                .collect()
        }
        fn defaults(&self, limit: usize) -> Vec<ItemJson> {
            vec![ItemJson::new(
                "echo:default",
                format!("default {limit}"),
                ActionJson::None,
            )]
        }
        fn execute(&self, item: &ItemJson) -> ExecuteOutcome {
            if item.id == "boom" {
                return ExecuteOutcome::failed("找不到这个条目了");
            }
            if item.id == "error" {
                return ExecuteOutcome::Error(ErrorObject::new(codes::EXECUTE_FAILED, "nope"));
            }
            ExecuteOutcome::Ok
        }
    }

    /// Run the loop over a scripted stdin and return the messages written to stdout.
    fn drive(input: &str) -> Vec<serde_json::Value> {
        let mut output = Vec::new();
        let result = run_with(Echo, Cursor::new(input.to_string()), &mut output);
        assert!(result.is_ok(), "loop returned an error");
        String::from_utf8_lossy(&output)
            .lines()
            .filter(|line| !line.trim().is_empty())
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect()
    }

    #[test]
    fn handshake_reports_identity_and_drops_illegal_prefixes() {
        let messages = drive(&format!("{HANDSHAKE}\n"));
        assert_eq!(messages.len(), 1);
        let result = &messages[0]["result"];
        assert_eq!(result["pluginId"], serde_json::json!("echo"));
        assert_eq!(result["name"], serde_json::json!("Echo Plugin"));
        assert_eq!(result["protocolVersion"], serde_json::json!("1.0"));
        assert_eq!(result["capabilities"]["defaults"], serde_json::json!(true));
        // "too long" is not a single character and must be dropped.
        assert_eq!(result["prefixes"], serde_json::json!(["e"]));
    }

    #[test]
    fn search_truncates_to_the_requested_limit() {
        let input = format!(
            "{HANDSHAKE}\n{}\n",
            r#"{"jsonrpc":"2.0","id":2,"method":"search","params":{"query":{"raw":"hi","prefix":null,"text":"hi","tokens":["hi"]},"limit":2}}"#
        );
        let messages = drive(&input);
        let items = &messages[1]["result"]["items"];
        let count = items.as_array().map(|a| a.len()).unwrap_or(0);
        assert_eq!(count, 2);
        assert_eq!(items[0]["title"], serde_json::json!("echo hi"));
    }

    #[test]
    fn search_before_handshake_is_rejected() {
        let input = format!(
            "{}\n",
            r#"{"jsonrpc":"2.0","id":2,"method":"search","params":{"query":{"text":""},"limit":1}}"#
        );
        let messages = drive(&input);
        assert_eq!(messages[0]["error"]["code"], serde_json::json!(-32002));
    }

    #[test]
    fn second_initialize_is_rejected() {
        let messages = drive(&format!("{HANDSHAKE}\n{HANDSHAKE}\n"));
        assert_eq!(messages[1]["error"]["code"], serde_json::json!(-32600));
    }

    #[test]
    fn unknown_method_reports_method_not_found() {
        let input = format!(
            "{HANDSHAKE}\n{}\n",
            r#"{"jsonrpc":"2.0","id":9,"method":"nope","params":{}}"#
        );
        let messages = drive(&input);
        assert_eq!(messages[1]["error"]["code"], serde_json::json!(-32601));
        assert_eq!(messages[1]["id"], serde_json::json!(9));
    }

    #[test]
    fn bad_params_report_invalid_params() {
        let input = format!(
            "{HANDSHAKE}\n{}\n",
            r#"{"jsonrpc":"2.0","id":3,"method":"search","params":"not an object"}"#
        );
        let messages = drive(&input);
        assert_eq!(messages[1]["error"]["code"], serde_json::json!(-32602));
    }

    #[test]
    fn malformed_line_reports_parse_error_with_null_id() {
        let messages = drive("this is not json\n");
        assert_eq!(messages[0]["error"]["code"], serde_json::json!(-32700));
        assert!(messages[0]["id"].is_null());
    }

    #[test]
    fn incompatible_protocol_version_stops_the_plugin() {
        let input = concat!(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2.0"}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":2,"method":"search","params":{"query":{},"limit":1}}"#,
            "\n"
        );
        let messages = drive(input);
        assert_eq!(messages[0]["error"]["code"], serde_json::json!(-32001));
        // The loop returned after the rejection, so no search reply exists.
        assert_eq!(messages.len(), 1);
    }

    #[test]
    fn execute_success_failure_and_error_are_all_expressed() {
        let input = format!(
            "{HANDSHAKE}\n{}\n{}\n{}\n",
            r#"{"jsonrpc":"2.0","id":2,"method":"execute","params":{"id":"ok","title":"t"}}"#,
            r#"{"jsonrpc":"2.0","id":3,"method":"execute","params":{"id":"boom","title":"t"}}"#,
            r#"{"jsonrpc":"2.0","id":4,"method":"execute","params":{"id":"error","title":"t"}}"#
        );
        let messages = drive(&input);
        assert_eq!(messages[1]["result"]["ok"], serde_json::json!(true));
        assert_eq!(messages[2]["result"]["ok"], serde_json::json!(false));
        assert_eq!(
            messages[2]["result"]["message"],
            serde_json::json!("找不到这个条目了")
        );
        assert_eq!(messages[3]["error"]["code"], serde_json::json!(-32003));
    }

    #[test]
    fn defaults_is_served_when_advertised() {
        let input = format!(
            "{HANDSHAKE}\n{}\n",
            r#"{"jsonrpc":"2.0","id":2,"method":"defaults","params":{"limit":2}}"#
        );
        let messages = drive(&input);
        assert_eq!(
            messages[1]["result"]["items"][0]["title"],
            serde_json::json!("default 2")
        );
    }

    #[test]
    fn shutdown_notification_ends_the_loop_without_a_reply() {
        let input = format!(
            "{HANDSHAKE}\n{}\n",
            r#"{"jsonrpc":"2.0","method":"shutdown","params":{"reason":"host exit"}}"#
        );
        let messages = drive(&input);
        assert_eq!(messages.len(), 1, "shutdown must not produce a reply");
    }

    #[test]
    fn blank_lines_and_unexpected_responses_are_ignored() {
        let input = format!(
            "\n\n{HANDSHAKE}\n\n{}\n\n",
            r#"{"jsonrpc":"2.0","id":5,"result":{}}"#
        );
        let messages = drive(&input);
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0]["id"], serde_json::json!(1));
    }

    #[test]
    fn end_of_input_exits_cleanly() {
        assert!(drive("").is_empty());
    }

    /// Shared by the tests above; defined last so it reads like a fixture.
    const HANDSHAKE: &str = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"1.0","hostVersion":"0.1.0","hostName":"Runtoy","pluginId":"echo","settings":{}}}"#;
}
