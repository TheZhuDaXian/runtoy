//! Wire types for Runtoy plugin protocol **v1.0**.
//!
//! Everything here is a 1:1 mirror of `docs/02-plugin-protocol.md`. The host
//! (runtoy-plugin-host) and plugins (through this SDK) both use these types, which
//! is what keeps the two sides from drifting.
//!
//! The JSON shapes are not negotiable:
//!
//! * `IconJson` and `ActionJson` are **adjacently tagged**: a `type` field plus
//!   an optional `value` field, e.g. `{"type":"glyph","value":"..."}`.
//! * `QueryJson` mirrors `runtoy_types::Query`; `ItemJson` mirrors `runtoy_types::Item`.
//! * Protocol-level field names are camelCase (`protocolVersion`,
//!   `hostVersion`, `pluginId`); payload field names are snake_case.
//!
//! Unknown JSON fields are always ignored, so a newer peer can add fields without
//! breaking this side.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The JSON-RPC version string every message carries.
pub const JSONRPC_VERSION: &str = "2.0";

/// The protocol version this SDK implements.
pub const PROTOCOL_VERSION: &str = "1.0";

/// JSON-RPC method names used on the wire.
pub mod methods {
    /// Host -> plugin handshake. Always the first message, always id 1.
    pub const INITIALIZE: &str = "initialize";
    /// Host -> plugin: run a query.
    pub const SEARCH: &str = "search";
    /// Host -> plugin: items to show when the query is empty.
    pub const DEFAULTS: &str = "defaults";
    /// Host -> plugin: the user pressed Enter on one of our items.
    pub const EXECUTE: &str = "execute";
    /// Plugin -> host notification: our result set changed.
    pub const ITEMS_CHANGED: &str = "itemsChanged";
    /// Host -> plugin notification: exit cleanly.
    pub const SHUTDOWN: &str = "shutdown";
}

/// Error codes used by this protocol.
///
/// The first block is standard JSON-RPC 2.0; the second is this protocol's own
/// business range, which lives inside JSON-RPC's reserved -32000..-32099 window.
pub mod codes {
    /// The line was not valid JSON.
    pub const PARSE_ERROR: i32 = -32700;
    /// Valid JSON, but not a valid request (e.g. a second `initialize`).
    pub const INVALID_REQUEST: i32 = -32600;
    /// Unknown method name.
    pub const METHOD_NOT_FOUND: i32 = -32601;
    /// Missing or wrongly typed parameters.
    pub const INVALID_PARAMS: i32 = -32602;
    /// Unexpected failure inside the plugin.
    pub const INTERNAL_ERROR: i32 = -32603;

    /// Major protocol version mismatch; the host disables the plugin.
    pub const PROTOCOL_VERSION_MISMATCH: i32 = -32001;
    /// A method other than `initialize` arrived before the handshake.
    pub const NOT_INITIALIZED: i32 = -32002;
    /// `execute` failed for a business reason.
    pub const EXECUTE_FAILED: i32 = -32003;
    /// The plugin does not implement this optional method (e.g. `defaults`).
    pub const UNSUPPORTED_CAPABILITY: i32 = -32004;
    /// The plugin is busy and cannot serve this call right now.
    pub const PLUGIN_BUSY: i32 = -32005;
    /// The item passed to `execute` no longer exists.
    pub const ITEM_NOT_FOUND: i32 = -32010;
}

/// True when a plugin speaking `plugin` can be driven by a host speaking `host`.
///
/// Only the major component has to match; minor versions may differ in either
/// direction. An unparsable version is treated as incompatible.
pub fn version_compatible(host: &str, plugin: &str) -> bool {
    match (major_of(host), major_of(plugin)) {
        (Some(h), Some(p)) => h == p,
        _ => false,
    }
}

/// Extract the major component of a version string like 1.2.
fn major_of(version: &str) -> Option<u32> {
    let head = version.trim().split('.').next()?;
    if head.is_empty() {
        return None;
    }
    head.parse::<u32>().ok()
}

/// A query, mirrored from `runtoy_types::Query`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueryJson {
    /// Exactly what the user typed.
    #[serde(default)]
    pub raw: String,
    /// Activation prefix such as the greater-than sign, or null.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix: Option<char>,
    /// The query with the activation prefix stripped and trimmed.
    #[serde(default)]
    pub text: String,
    /// Lowercased whitespace-split tokens of `text`.
    #[serde(default)]
    pub tokens: Vec<String>,
}

/// An icon, mirrored from `runtoy_types::Icon` (adjacently tagged).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum IconJson {
    /// A Segoe Fluent Icons / MDL2 glyph, e.g. a single private-use character.
    Glyph(String),
    /// A file on disk (exe, .lnk, png, ico). Must be valid UTF-8.
    File(String),
    /// A remote image.
    Url(String),
    /// Nothing; the host draws a neutral placeholder.
    #[default]
    None,
}

/// Arguments for the `spawn` action.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpawnJson {
    /// Program to run.
    pub program: String,
    /// Arguments, passed without a shell.
    #[serde(default)]
    pub args: Vec<String>,
}

/// What pressing Enter does, mirrored from `runtoy_types::Action` (adjacently tagged).
///
/// The host performs the action itself when the plugin's `execute` returns
/// success. Use the `None` variant when the plugin wants to handle execution
/// entirely by itself inside `execute`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum ActionJson {
    /// Shell-execute a path (exe, .lnk, document, folder).
    Open(String),
    /// Open a URL in the default browser.
    OpenUrl(String),
    /// Copy literal text to the clipboard.
    CopyText(String),
    /// Run a program with arguments, without a shell.
    Spawn(SpawnJson),
    /// Ask the host application to act, e.g. `settings:network`.
    Internal(String),
    /// Do nothing (informational result).
    #[default]
    None,
}

/// One search result, mirrored from `runtoy_types::Item`.
///
/// `id` and `title` are required; everything else defaults. A missing icon or
/// action degrades to `none` rather than dropping the whole item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemJson {
    /// Stable within the plugin, e.g. `hello:0`.
    pub id: String,
    /// Primary line in the result list.
    pub title: String,
    /// Secondary line; may be empty.
    #[serde(default)]
    pub subtitle: String,
    /// What is drawn to the left of the title.
    #[serde(default)]
    pub icon: IconJson,
    /// Filled in by the plugin; the host rewrites it to `plugin:<id>`.
    #[serde(default)]
    pub source: String,
    /// Higher sorts first.
    #[serde(default)]
    pub score: i32,
    /// What happens on Enter.
    #[serde(default)]
    pub action: ActionJson,
}

impl ItemJson {
    /// Build an item with the only two fields that are always required.
    pub fn new(id: impl Into<String>, title: impl Into<String>, action: ActionJson) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            subtitle: String::new(),
            icon: IconJson::None,
            source: String::new(),
            score: 0,
            action,
        }
    }

    /// Set the secondary line.
    pub fn with_subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = subtitle.into();
        self
    }

    /// Set the icon.
    pub fn with_icon(mut self, icon: IconJson) -> Self {
        self.icon = icon;
        self
    }

    /// Set the source string (the host overrides it anyway).
    pub fn with_source(mut self, source: impl Into<String>) -> Self {
        self.source = source.into();
        self
    }

    /// Set the ranking score.
    pub fn with_score(mut self, score: i32) -> Self {
        self.score = score;
        self
    }
}

/// Parameters of the `initialize` request.
///
/// `Eq` is not derived because `settings` is an arbitrary JSON value, which is
/// only `PartialEq`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeParams {
    /// Protocol version the host speaks.
    #[serde(default)]
    pub protocol_version: String,
    /// The host application's own version.
    #[serde(default)]
    pub host_version: String,
    /// Host display name.
    #[serde(default)]
    pub host_name: String,
    /// Plugin id the host expects; empty means whatever you like.
    #[serde(default)]
    pub plugin_id: String,
    /// The `[plugin.settings]` table from plugin.toml, passed through verbatim.
    #[serde(default)]
    pub settings: Value,
}

/// Optional capabilities a plugin can advertise during the handshake.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capabilities {
    /// The plugin implements `defaults` and wants to be asked for empty queries.
    #[serde(default)]
    pub defaults: bool,
}

/// The result of the `initialize` handshake.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeResult {
    /// Protocol version the plugin speaks; major must equal the host's.
    pub protocol_version: String,
    /// Stable plugin id, lowercase letters digits underscore and dash.
    pub plugin_id: String,
    /// Display name, may contain non-ASCII.
    pub name: String,
    /// Plugin version string.
    pub version: String,
    /// Activation prefixes; every element must be exactly one character.
    #[serde(default)]
    pub prefixes: Vec<String>,
    /// Optional capability flags.
    #[serde(default)]
    pub capabilities: Capabilities,
    /// Optional one-line description shown in settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

impl Default for InitializeResult {
    fn default() -> Self {
        Self {
            protocol_version: PROTOCOL_VERSION.to_string(),
            plugin_id: String::new(),
            name: String::new(),
            version: "0.0.0".to_string(),
            prefixes: Vec::new(),
            capabilities: Capabilities::default(),
            description: None,
        }
    }
}

/// Parameters of the `search` request.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchParams {
    /// The parsed query.
    pub query: QueryJson,
    /// Maximum number of items the plugin may return.
    pub limit: usize,
}

/// Parameters of the `defaults` request.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DefaultsParams {
    /// Maximum number of items the plugin may return.
    pub limit: usize,
}

/// The result of `search` and `defaults`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchResult {
    /// Items, best first.
    #[serde(default)]
    pub items: Vec<ItemJson>,
}

/// The success result of `execute`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecuteResult {
    /// False means the action failed; the host shows the message to the user.
    pub ok: bool,
    /// Optional human readable detail.
    #[serde(default)]
    pub message: Option<String>,
}

/// A JSON-RPC error object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ErrorObject {
    /// Standard or protocol-specific error code.
    pub code: i32,
    /// Human readable message; ends up in the host log.
    pub message: String,
    /// Optional structured detail.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl ErrorObject {
    /// Create an error without detail data.
    pub fn new(code: i32, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }

    /// Attach structured detail.
    pub fn with_data(mut self, data: Value) -> Self {
        self.data = Some(data);
        self
    }
}

impl std::fmt::Display for ErrorObject {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[{}] {}", self.code, self.message)
    }
}

/// A typed view of an inbound request.
#[derive(Debug, Clone, PartialEq)]
pub struct RpcRequest {
    /// Non-zero request id that must be echoed back.
    pub id: u64,
    /// Method name.
    pub method: String,
    /// Raw parameters; null when the peer omitted them.
    pub params: Value,
}

/// A typed view of an inbound notification (no id, no reply expected).
#[derive(Debug, Clone, PartialEq)]
pub struct RpcNotification {
    /// Method name.
    pub method: String,
    /// Raw parameters; null when the peer omitted them.
    pub params: Value,
}

/// Any line on the wire: request, notification or response.
///
/// Parsing never fails because of unknown fields. It does fail if `id` is not an
/// unsigned integer, which is why the host treats such a line as malformed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WireMessage {
    /// Always the string 2.0.
    #[serde(default = "default_jsonrpc")]
    pub jsonrpc: String,
    /// Present on requests and responses, absent on notifications.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<u64>,
    /// Present on requests and notifications.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    /// Request or notification parameters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
    /// Response payload on success.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    /// Response payload on failure.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorObject>,
}

/// The jsonrpc field defaults to 2.0 so a peer that omits it still parses.
fn default_jsonrpc() -> String {
    JSONRPC_VERSION.to_string()
}

impl WireMessage {
    /// Build a request message.
    pub fn request(id: u64, method: impl Into<String>, params: Value) -> Self {
        Self {
            jsonrpc: JSONRPC_VERSION.to_string(),
            id: Some(id),
            method: Some(method.into()),
            params: Some(params),
            result: None,
            error: None,
        }
    }

    /// Build a notification message.
    pub fn notification(method: impl Into<String>, params: Value) -> Self {
        Self {
            jsonrpc: JSONRPC_VERSION.to_string(),
            id: None,
            method: Some(method.into()),
            params: Some(params),
            result: None,
            error: None,
        }
    }

    /// Build a success response.
    ///
    /// The payload is stored as given; this protocol defines it as an object,
    /// but a mismatched peer is a plugin bug, not something to paper over here.
    pub fn success(id: u64, result: Value) -> Self {
        Self {
            jsonrpc: JSONRPC_VERSION.to_string(),
            id: Some(id),
            method: None,
            params: None,
            result: Some(result),
            error: None,
        }
    }

    /// Build an error response.
    ///
    /// The id is absent only for a parse error, where the offending message's id is
    /// unknown.
    pub fn failure(id: Option<u64>, error: ErrorObject) -> Self {
        Self {
            jsonrpc: JSONRPC_VERSION.to_string(),
            id,
            method: None,
            params: None,
            result: None,
            error: Some(error),
        }
    }

    /// True when this is a request: it has both an id and a method.
    pub fn is_request(&self) -> bool {
        self.id.is_some() && self.method.is_some()
    }

    /// True when this is a notification: it has a method but no id.
    pub fn is_notification(&self) -> bool {
        self.id.is_none() && self.method.is_some()
    }

    /// True when this is a response: it has an id and no method.
    pub fn is_response(&self) -> bool {
        self.id.is_some() && self.method.is_none()
    }

    /// View this message as a request, if it is one.
    pub fn as_request(&self) -> Option<RpcRequest> {
        match (&self.id, &self.method) {
            (Some(id), Some(method)) => Some(RpcRequest {
                id: *id,
                method: method.clone(),
                params: self.params.clone().unwrap_or(Value::Null),
            }),
            _ => None,
        }
    }

    /// View this message as a notification, if it is one.
    pub fn as_notification(&self) -> Option<RpcNotification> {
        match (&self.id, &self.method) {
            (None, Some(method)) => Some(RpcNotification {
                method: method.clone(),
                params: self.params.clone().unwrap_or(Value::Null),
            }),
            _ => None,
        }
    }

    /// Deserialize the parameters into a concrete type.
    ///
    /// Returns the serde error so the caller can answer with
    /// `codes::INVALID_PARAMS` and a useful message.
    pub fn params_as<T: DeserializeOwned>(&self) -> Result<T, serde_json::Error> {
        match &self.params {
            Some(value) => serde_json::from_value(value.clone()),
            None => serde_json::from_value(Value::Null),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn icon_uses_adjacent_tagging() {
        assert_eq!(
            serde_json::to_value(IconJson::Glyph("\u{e8bd}".to_string())).ok(),
            Some(json!({"type": "glyph", "value": "\u{e8bd}"}))
        );
        assert_eq!(
            serde_json::to_value(IconJson::None).ok(),
            Some(json!({"type": "none"}))
        );
        let back: Option<IconJson> =
            serde_json::from_value(json!({"type": "file", "value": "C:\\a.exe"})).ok();
        assert_eq!(back, Some(IconJson::File("C:\\a.exe".to_string())));
    }

    #[test]
    fn action_uses_adjacent_tagging() {
        assert_eq!(
            serde_json::to_value(ActionJson::CopyText("你好".to_string())).ok(),
            Some(json!({"type": "copy_text", "value": "你好"}))
        );
        assert_eq!(
            serde_json::to_value(ActionJson::Spawn(SpawnJson {
                program: "cmd.exe".to_string(),
                args: vec!["/c".to_string(), "dir".to_string()],
            }))
            .ok(),
            Some(json!({
                "type": "spawn",
                "value": {"program": "cmd.exe", "args": ["/c", "dir"]}
            }))
        );
        assert_eq!(
            serde_json::to_value(ActionJson::None).ok(),
            Some(json!({"type": "none"}))
        );
    }

    /// This literal is copied verbatim out of docs/02-plugin-protocol.md section 13.4.
    #[test]
    fn item_matches_the_documented_wire_format() {
        let documented = json!({
            "id": "hello:0",
            "title": "你好，hello",
            "subtitle": "来自 hello 插件",
            "icon": {"type": "glyph", "value": "\u{e8bd}"},
            "source": "hello",
            "score": 900,
            "action": {"type": "copy_text", "value": "你好，hello"}
        });
        let item: ItemJson = match serde_json::from_value(documented.clone()) {
            Ok(item) => item,
            Err(error) => panic!("documented item failed to parse: {error}"),
        };
        assert_eq!(item.id, "hello:0");
        assert_eq!(item.score, 900);
        assert_eq!(serde_json::to_value(&item).ok(), Some(documented));
    }

    #[test]
    fn item_defaults_missing_optional_fields() {
        let item: ItemJson = match serde_json::from_value(json!({"id": "a", "title": "b"})) {
            Ok(item) => item,
            Err(error) => panic!("minimal item failed to parse: {error}"),
        };
        assert_eq!(item.icon, IconJson::None);
        assert_eq!(item.action, ActionJson::None);
        assert_eq!(item.score, 0);
        assert!(item.subtitle.is_empty());
    }

    #[test]
    fn initialize_result_matches_the_documented_wire_format() {
        let documented = json!({
            "protocolVersion": "1.0",
            "pluginId": "hello",
            "name": "Hello Plugin",
            "version": "0.1.0",
            "prefixes": ["h"],
            "capabilities": {"defaults": true}
        });
        let parsed: InitializeResult = match serde_json::from_value(documented.clone()) {
            Ok(value) => value,
            Err(error) => panic!("documented handshake failed to parse: {error}"),
        };
        assert_eq!(parsed.plugin_id, "hello");
        assert!(parsed.capabilities.defaults);
        let reencoded = serde_json::to_value(&parsed).unwrap_or(Value::Null);
        assert_eq!(
            reencoded.get("protocolVersion"),
            documented.get("protocolVersion")
        );
        assert_eq!(reencoded.get("pluginId"), Some(&json!("hello")));
    }

    #[test]
    fn search_params_round_trip_including_null_prefix() {
        let documented = json!({
            "query": {"raw": "hello", "prefix": null, "text": "hello", "tokens": ["hello"]},
            "limit": 5
        });
        let parsed: SearchParams = match serde_json::from_value(documented) {
            Ok(value) => value,
            Err(error) => panic!("documented search params failed to parse: {error}"),
        };
        assert_eq!(parsed.query.prefix, None);
        assert_eq!(parsed.query.tokens, vec!["hello".to_string()]);
        assert_eq!(parsed.limit, 5);
    }

    #[test]
    fn query_prefix_round_trips_as_a_single_character_string() {
        let query = QueryJson {
            raw: "> calc".to_string(),
            prefix: Some('>'),
            text: "calc".to_string(),
            tokens: vec!["calc".to_string()],
        };
        let encoded = serde_json::to_value(&query).unwrap_or(Value::Null);
        assert_eq!(encoded.get("prefix"), Some(&json!(">")));
    }

    #[test]
    fn wire_message_classifies_requests_notifications_and_responses() {
        let request = WireMessage::request(1, methods::SEARCH, json!({}));
        assert!(request.is_request());
        assert!(!request.is_notification());
        assert!(!request.is_response());

        let notification = WireMessage::notification(methods::SHUTDOWN, json!({}));
        assert!(notification.is_notification());
        assert!(!notification.is_request());

        let response = WireMessage::success(1, json!({"items": []}));
        assert!(response.is_response());
        assert!(!response.is_request());
    }

    #[test]
    fn wire_message_ignores_unknown_fields() {
        let raw = json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "search",
            "params": {},
            "somethingNew": true
        });
        let parsed: WireMessage = match serde_json::from_value(raw) {
            Ok(value) => value,
            Err(error) => panic!("forward compatible message failed to parse: {error}"),
        };
        assert_eq!(parsed.id, Some(7));
        assert_eq!(parsed.method.as_deref(), Some("search"));
    }

    #[test]
    fn version_compatibility_compares_only_the_major_part() {
        assert!(version_compatible("1.0", "1.0"));
        assert!(version_compatible("1.0", "1.7"));
        assert!(!version_compatible("1.0", "2.0"));
        assert!(!version_compatible("1.0", ""));
        assert!(!version_compatible("", "1.0"));
        assert!(!version_compatible("abc", "1.0"));
        assert!(!version_compatible("1.0", "x.y"));
    }

    #[test]
    fn error_object_serializes_without_null_data() {
        let encoded = serde_json::to_value(ErrorObject::new(codes::EXECUTE_FAILED, "boom"))
            .unwrap_or(Value::Null);
        assert_eq!(encoded, json!({"code": -32003, "message": "boom"}));
    }

    #[test]
    fn params_of_the_wrong_type_report_an_error_instead_of_panicking() {
        let message = WireMessage::request(3, methods::SEARCH, json!("not an object"));
        assert!(message.params_as::<SearchParams>().is_err());
    }
}
