//! Anthropic Messages API: `POST /v1/messages`, `GET /v1/models`.

use std::time::Duration;

use serde_json::json;

use super::http::{agent, net_err, read_json};
use super::{Completion, Request, Usage};
use crate::Error;

const DEFAULT_BASE: &str = "https://api.anthropic.com/v1";

/// `ANTHROPIC_BASE_URL` if set (a proxy, or a test server), else the public API.
fn base() -> String {
    std::env::var("ANTHROPIC_BASE_URL")
        .ok()
        .map(|b| b.trim_end_matches('/').to_owned())
        .filter(|b| !b.is_empty())
        .unwrap_or_else(|| DEFAULT_BASE.to_owned())
}
const VERSION: &str = "2023-06-01";
const SERVICE: &str = "Anthropic";

pub(super) fn complete(req: &Request) -> Result<Completion, Error> {
    complete_at(&base(), req)
}

pub(super) fn complete_at(base: &str, req: &Request) -> Result<Completion, Error> {
    let body = json!({
        "model": req.model,
        "max_tokens": 8192,
        "system": req.system,
        "messages": [{ "role": "user", "content": req.transcript }],
    });
    let resp = agent(Duration::from_secs(180))
        .post(&format!("{base}/messages"))
        .header("x-api-key", &req.api_key)
        .header("anthropic-version", VERSION)
        .send_json(&body)
        .map_err(|e| net_err(SERVICE, e))?;
    let json = read_json(resp, SERVICE)?;
    Ok(Completion {
        text: text_of(&json),
        usage: usage_of(&json),
    })
}

/// `usage.input_tokens` / `output_tokens`.
fn usage_of(json: &serde_json::Value) -> Option<Usage> {
    Some(Usage {
        input: json.pointer("/usage/input_tokens")?.as_u64()?,
        output: json.pointer("/usage/output_tokens")?.as_u64()?,
    })
}

/// The text blocks of a Messages response, joined.
fn text_of(json: &serde_json::Value) -> String {
    json["content"]
        .as_array()
        .map(|blocks| {
            blocks
                .iter()
                .filter(|b| b["type"] == "text")
                .filter_map(|b| b["text"].as_str())
                .collect::<Vec<_>>()
                .join("")
        })
        .unwrap_or_default()
}

pub(super) fn list_models(api_key: &str) -> Result<Vec<String>, Error> {
    list_models_at(&base(), api_key)
}

pub(super) fn list_models_at(base: &str, api_key: &str) -> Result<Vec<String>, Error> {
    let resp = agent(Duration::from_secs(30))
        .get(&format!("{base}/models?limit=1000"))
        .header("x-api-key", api_key)
        .header("anthropic-version", VERSION)
        .call()
        .map_err(|e| net_err(SERVICE, e))?;
    let json = read_json(resp, SERVICE)?;
    Ok(json["data"]
        .as_array()
        .map(|models| {
            models
                .iter()
                .filter_map(|m| m["id"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_text_blocks_only() {
        let json = json!({
            "content": [
                { "type": "text", "text": "Hola " },
                { "type": "tool_use", "id": "x" },
                { "type": "text", "text": "mundo" }
            ]
        });
        assert_eq!(text_of(&json), "Hola mundo");
    }
}
