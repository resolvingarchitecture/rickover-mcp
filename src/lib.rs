//! Rickover's tools for a coding agent: what is wrong now, who is on call, whether the user is qualified and the drill they
//! must respond to. Read-only except `rickover_acknowledge`, which says the user has found the cause of an alert. Scheduling
//! drills and changing the on-call rota are outward-facing, so they stay in the web app.
//!
//! The tools are an rmcp `ServerHandler`; a host (`platform-mcp`) lists and calls them through that interface and passes
//! the API URL and key it already holds.

use reqwest::Method;
use rmcp::{
    ErrorData as McpError, ServerHandler,
    handler::server::wrapper::Parameters,
    model::{CallToolResult, ContentBlock, Implementation, ServerCapabilities, ServerConfig},
    tool, tool_handler, tool_router,
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;

/// Where Rickover's API is served in production.
pub const DEFAULT_API_URL: &str = "https://resolvingarchitecture.io/apps/rickover/api";

#[derive(Clone)]
pub struct RickoverTools {
    http: reqwest::Client,
    api_url: String,
    api_key: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
pub struct AcknowledgeParams {
    /// The alert's ID, as `rickover_alerts` lists it.
    pub id: String,
}

impl RickoverTools {
    pub fn new(api_url: impl Into<String>, api_key: Option<String>) -> Self {
        Self { http: reqwest::Client::new(), api_url: api_url.into().trim_end_matches('/').to_owned(), api_key }
    }

    /// Calls `{api_url}/mcp/v1/rickover{path}` and turns the reply into a tool result. A 204 is "nothing to report".
    async fn call(&self, method: Method, path: &str) -> Result<CallToolResult, McpError> {
        let Some(key) = &self.api_key else {
            return Ok(fail("No API key is set. Sign in to your account and create one, then set it for the connector."));
        };
        let url = format!("{}/mcp/v1/rickover{}", self.api_url, path);
        let response = match self.http.request(method, &url).bearer_auth(key).send().await {
            Ok(r) => r,
            Err(e) => return Ok(fail(format!("Rickover could not be reached: {e}"))),
        };
        let status = response.status().as_u16();
        let text = response.text().await.unwrap_or_default();
        Ok(match status {
            204 => ok(serde_json::json!({ "none": true })),
            200..=299 => ok(serde_json::from_str(&text).unwrap_or(Value::String(text))),
            401 => fail("The API key was not accepted. Check it, or create a new one in your account."),
            _ => fail(format!("Rickover answered {status}: {text}")),
        })
    }
}

fn ok(v: Value) -> CallToolResult {
    CallToolResult::success(vec![ContentBlock::text(v.to_string())])
}

fn fail(message: impl Into<String>) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(message.into())])
}

#[tool_router]
impl RickoverTools {
    #[tool(description = "The alerts Rickover has raised now: what is wrong, how serious, and whether someone has acknowledged it.")]
    async fn rickover_alerts(&self) -> Result<CallToolResult, McpError> {
        self.call(Method::GET, "/alerts").await
    }

    #[tool(description = "Say the user has found the cause of an alert, so it stops flashing. It clears by itself when the \
        condition does. Do this only when the user asks you to; it does not fix anything.")]
    async fn rickover_acknowledge(&self, p: Parameters<AcknowledgeParams>) -> Result<CallToolResult, McpError> {
        self.call(Method::POST, &format!("/alerts/{}/acknowledge", encode(&p.0.id))).await
    }

    #[tool(description = "Whether the user is qualified for each standard of the contexts they own: drills passed, how recent and what is missing.")]
    async fn rickover_qualification(&self) -> Result<CallToolResult, McpError> {
        self.call(Method::GET, "/qualification").await
    }

    #[tool(description = "The user's own drill results, newest first.")]
    async fn rickover_results(&self) -> Result<CallToolResult, McpError> {
        self.call(Method::GET, "/results").await
    }

    #[tool(description = "The drill the user must respond to now, if one is running. Answers `none` when there is not.")]
    async fn rickover_drill(&self) -> Result<CallToolResult, McpError> {
        self.call(Method::GET, "/drills/active").await
    }

    #[tool(description = "Who is on call now and the next shifts.")]
    async fn rickover_oncall(&self) -> Result<CallToolResult, McpError> {
        self.call(Method::GET, "/oncall").await
    }
}

#[tool_handler]
impl ServerHandler for RickoverTools {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("rickover-mcp", env!("CARGO_PKG_VERSION")))
            .with_instructions(
                "Rickover watches the system the user runs. Use `rickover_alerts` to see what is wrong and \
                 `rickover_oncall` for who is responsible. Acknowledge an alert only when the user asks.",
            )
    }
}

/// An ID in a URL path: everything but unreserved characters is percent-encoded.
fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// Serves one canned reply and returns the request it got.
    async fn serve_once(status: &str, body: &'static str) -> (String, tokio::task::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let status = status.to_owned();
        let task = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 4096];
            let n = socket.read(&mut buf).await.unwrap();
            let reply = format!("HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
            socket.write_all(reply.as_bytes()).await.unwrap();
            String::from_utf8_lossy(&buf[..n]).to_string()
        });
        (url, task)
    }

    fn text(r: &CallToolResult) -> String {
        serde_json::to_string(r).unwrap()
    }

    #[tokio::test]
    async fn alerts_are_read_from_the_mcp_route_with_the_key() {
        let (url, request) = serve_once("200 OK", r#"[{"id":"a1"}]"#).await;
        let r = RickoverTools::new(url, Some("m_key".into())).call(Method::GET, "/alerts").await.unwrap();
        let sent = request.await.unwrap().to_lowercase();
        assert!(sent.starts_with("get /mcp/v1/rickover/alerts "), "{sent}");
        assert!(sent.contains("authorization: bearer m_key"), "{sent}");
        assert!(text(&r).contains("a1") && !text(&r).contains("\"isError\":true"));
    }

    #[tokio::test]
    async fn no_drill_running_is_none_not_an_error() {
        let (url, _request) = serve_once("204 No Content", "").await;
        let r = RickoverTools::new(url, Some("k".into())).call(Method::GET, "/drills/active").await.unwrap();
        assert!(text(&r).contains("none") && !text(&r).contains("\"isError\":true"));
    }

    #[tokio::test]
    async fn a_refused_key_and_a_missing_key_say_what_to_do() {
        let (url, _request) = serve_once("401 Unauthorized", "{}").await;
        let r = RickoverTools::new(url, Some("bad".into())).call(Method::GET, "/alerts").await.unwrap();
        assert!(text(&r).contains("not accepted") && text(&r).contains("\"isError\":true"));
        let r = RickoverTools::new("http://127.0.0.1:1", None).call(Method::GET, "/alerts").await.unwrap();
        assert!(text(&r).contains("No API key"));
    }

    #[test]
    fn an_alert_id_cannot_escape_its_path() {
        assert_eq!(encode("a/../b c"), "a%2F..%2Fb%20c");
    }
}
