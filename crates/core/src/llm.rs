//! Streaming client for any OpenAI-compatible server on this machine.

use std::collections::BTreeMap;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Where local servers usually listen: llama.cpp / PolyStrata, LM Studio, Ollama, Atomic Chat.
pub const KNOWN_SERVERS: &[&str] = &[
    "http://127.0.0.1:8080/v1", "http://127.0.0.1:1234/v1", "http://127.0.0.1:11434/v1", "http://127.0.0.1:1337/v1",
];
const PROBE_TIMEOUT: Duration = Duration::from_millis(1500);
/// A cold model can take a while to read its first prompt.
const STALL_TIMEOUT: Duration = Duration::from_secs(180);
const MAX_REPLY_TOKENS: u32 = 2048;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message {
    System(String),
    User(String),
    Assistant { text: String, calls: Vec<ToolCall> },
    Tool { call_id: String, content: String },
}

impl Message {
    fn to_json(&self) -> Value {
        match self {
            Self::System(text) => json!({"role": "system", "content": text}),
            Self::User(text) => json!({"role": "user", "content": text}),
            Self::Assistant { text, calls } if calls.is_empty() => json!({"role": "assistant", "content": text}),
            Self::Assistant { text, calls } => json!({
                "role": "assistant", "content": text,
                "tool_calls": calls.iter().map(|c| json!({
                    "id": c.id, "type": "function", "function": {"name": c.name, "arguments": c.arguments}
                })).collect::<Vec<_>>()
            }),
            Self::Tool { call_id, content } => json!({"role": "tool", "tool_call_id": call_id, "content": content}),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reply {
    pub text: String,
    pub calls: Vec<ToolCall>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundModel {
    pub base_url: String,
    pub model: String,
}

#[derive(Debug, Clone)]
pub struct Client {
    http: reqwest::Client,
    base_url: String,
    model: String,
    effort: String,
}

impl Client {
    pub fn new(base_url: &str, model: &str, effort: &str) -> Result<Self> {
        Ok(Self {
            // No proxy: local traffic must stay local even when a system proxy is set.
            http: reqwest::Client::builder().no_proxy().connect_timeout(Duration::from_secs(3)).build()?,
            base_url: base_url.trim_end_matches('/').to_owned(),
            model: model.to_owned(),
            effort: effort.to_owned(),
        })
    }

    async fn post(&self, body: &Value) -> Result<reqwest::Response> {
        self.http.post(format!("{}/chat/completions", self.base_url)).json(body).send().await
            .context("Your model server is not answering. Is it running?")
    }

    /// Stream one reply. `on_text` receives visible text as it arrives.
    pub async fn chat(&self, messages: &[Message], tools: &[Value], mut on_text: impl FnMut(&str)) -> Result<Reply> {
        let mut body = json!({
            "model": self.model,
            "messages": messages.iter().map(Message::to_json).collect::<Vec<_>>(),
            "stream": true,
            "max_tokens": MAX_REPLY_TOKENS,
            "reasoning_effort": self.effort,
        });
        if !tools.is_empty() {
            body["tools"] = json!(tools);
        }
        let mut response = self.post(&body).await?;
        // Models that cannot think reject the setting, so ask again without it.
        if response.status() == reqwest::StatusCode::BAD_REQUEST && let Some(fields) = body.as_object_mut() {
            fields.remove("reasoning_effort");
            response = self.post(&body).await?;
        }
        let status = response.status();
        if !status.is_success() {
            let detail = response.text().await.unwrap_or_default();
            bail!("The model server returned {status}: {}", crate::action::clip(&detail, 300));
        }
        let mut stream = response.bytes_stream();
        let mut parser = StreamParser::default();
        while let Some(chunk) = tokio::time::timeout(STALL_TIMEOUT, stream.next()).await.context("The model stopped responding.")? {
            let chunk = chunk.context("The connection to the model dropped.")?;
            if parser.feed(&chunk, &mut on_text)? {
                break;
            }
        }
        Ok(parser.finish())
    }
}

/// Turns server-sent events into text and tool calls. Works on bytes because a
/// network chunk can end in the middle of a character.
#[derive(Default)]
struct StreamParser {
    pending: Vec<u8>,
    text: String,
    calls: BTreeMap<u64, ToolCall>,
}

impl StreamParser {
    /// Returns true once the server says it is done.
    fn feed(&mut self, bytes: &[u8], on_text: &mut impl FnMut(&str)) -> Result<bool> {
        self.pending.extend_from_slice(bytes);
        while let Some(end) = self.pending.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.pending.drain(..=end).collect();
            let line = String::from_utf8_lossy(&line);
            let Some(data) = line.trim().strip_prefix("data:").map(str::trim) else { continue };
            if data == "[DONE]" {
                return Ok(true);
            }
            let event: Value = serde_json::from_str(data).context("The model server sent an unreadable reply.")?;
            if let Some(error) = event.get("error").filter(|e| !e.is_null()) {
                bail!("The model server reported: {}", error["message"].as_str().unwrap_or("an unknown error"));
            }
            self.apply(&event["choices"][0]["delta"], on_text);
        }
        Ok(false)
    }

    fn apply(&mut self, delta: &Value, on_text: &mut impl FnMut(&str)) {
        if let Some(text) = delta["content"].as_str().filter(|t| !t.is_empty()) {
            self.text.push_str(text);
            on_text(text);
        }
        for (position, call) in delta["tool_calls"].as_array().into_iter().flatten().enumerate() {
            let index = call["index"].as_u64().unwrap_or(position as u64);
            let entry = self.calls.entry(index).or_insert_with(|| ToolCall {
                id: format!("call_{index}"), name: String::new(), arguments: String::new(),
            });
            if let Some(id) = call["id"].as_str().filter(|id| !id.is_empty()) {
                entry.id = id.to_owned();
            }
            entry.name.push_str(call["function"]["name"].as_str().unwrap_or_default());
            entry.arguments.push_str(call["function"]["arguments"].as_str().unwrap_or_default());
        }
    }

    fn finish(self) -> Reply {
        Reply { text: self.text.trim().to_owned(), calls: self.calls.into_values().collect() }
    }
}

/// Models offered by one server, or an empty list if nothing answers.
pub async fn models_at(base_url: &str) -> Vec<FoundModel> {
    let base_url = base_url.trim_end_matches('/');
    let request = async {
        let http = reqwest::Client::builder().no_proxy().timeout(PROBE_TIMEOUT).build()?;
        http.get(format!("{base_url}/models")).send().await?.error_for_status()?.json::<Value>().await
    };
    let Ok(listing) = request.await else { return Vec::new() };
    listing["data"].as_array().into_iter().flatten()
        .filter_map(|m| m["id"].as_str())
        .map(|id| FoundModel { base_url: base_url.to_owned(), model: id.to_owned() })
        .collect()
}

/// Every local model found, with Inkling first.
pub async fn discover() -> Vec<FoundModel> {
    let found = futures_util::future::join_all(KNOWN_SERVERS.iter().map(|url| models_at(url))).await;
    let mut models: Vec<FoundModel> = found.into_iter().flatten().collect();
    models.sort_by_key(|m| !m.model.to_lowercase().contains("inkling"));
    models
}

/// Is this address on this computer?
pub fn is_local(base_url: &str) -> bool {
    reqwest::Url::parse(base_url).ok().and_then(|u| u.host_str().map(str::to_owned))
        .is_some_and(|h| matches!(h.as_str(), "127.0.0.1" | "localhost" | "[::1]"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(chunks: &[&[u8]]) -> (Reply, String) {
        let mut seen = String::new();
        let mut parser = StreamParser::default();
        for chunk in chunks {
            parser.feed(chunk, &mut |t: &str| seen.push_str(t)).unwrap();
        }
        (parser.finish(), seen)
    }

    #[test]
    fn joins_text_split_inside_a_character() {
        let event = "data: {\"choices\":[{\"delta\":{\"content\":\"שלום\"}}]}\n".as_bytes();
        let middle = event.iter().position(|b| *b > 127).unwrap() + 1;
        let (reply, seen) = parse(&[&event[..middle], &event[middle..]]);
        assert_eq!((reply.text.as_str(), seen.as_str()), ("שלום", "שלום"));
    }

    #[test]
    fn assembles_parallel_tool_calls_from_fragments() {
        let (reply, _) = parse(&[
            b"data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"a\",\"function\":{\"name\":\"open_app\",\"arguments\":\"{\\\"na\"}}]}}]}\n",
            b"data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"me\\\":1}\"}},{\"index\":1,\"id\":\"b\",\"function\":{\"name\":\"wait\",\"arguments\":\"{}\"}}]}}]}\n",
        ]);
        assert_eq!(reply.calls.len(), 2);
        assert_eq!(reply.calls[0].arguments, "{\"name\":1}");
        assert_eq!(reply.calls[1].id, "b");
    }

    #[test]
    fn reports_errors_sent_mid_stream() {
        let error = StreamParser::default().feed(b"data: {\"error\":{\"message\":\"out of memory\"}}\n", &mut |_: &str| {}).unwrap_err();
        assert!(error.to_string().contains("out of memory"));
    }

    #[test]
    fn stops_at_done_and_ignores_keepalives() {
        let done = StreamParser::default().feed(b": ping\n\ndata: [DONE]\n", &mut |_: &str| {}).unwrap();
        assert!(done);
    }

    #[test]
    fn knows_local_addresses() {
        assert!(is_local("http://127.0.0.1:8080/v1"));
        assert!(is_local("http://localhost:1234/v1"));
        assert!(!is_local("https://api.example.com/v1"));
        assert!(!is_local("http://127.0.0.1.evil.test/v1"));
    }
}
