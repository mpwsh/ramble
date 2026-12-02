//! Gemini API: `POST /v1beta/models/{model}:generateContent`,
//! `GET /v1beta/models`.

use std::time::Duration;

use serde_json::json;

use super::http::{agent, net_err, read_json};
use super::{Completion, Request, Usage};
use crate::Error;

const DEFAULT_BASE: &str = "https://generativelanguage.googleapis.com/v1beta";

/// `GEMINI_BASE_URL` if set (a proxy, or a test server), else the public API.
fn base() -> String {
    std::env::var("GEMINI_BASE_URL")
        .ok()
        .map(|b| b.trim_end_matches('/').to_owned())
        .filter(|b| !b.is_empty())
        .unwrap_or_else(|| DEFAULT_BASE.to_owned())
}
const SERVICE: &str = "Gemini";

pub(super) fn complete(req: &Request) -> Result<Completion, Error> {
    complete_at(&base(), req)
}

pub(super) fn complete_at(base: &str, req: &Request) -> Result<Completion, Error> {
    // Accept "models/gemini-…" as listed by the API, or the bare id.
    let model = req.model.trim_start_matches("models/");
    let body = json!({
        "systemInstruction": { "parts": [{ "text": req.system }] },
        "contents": [{ "role": "user", "parts": [{ "text": req.transcript }] }],
    });
    let resp = agent(Duration::from_secs(180))
        .post(&format!("{base}/models/{model}:generateContent"))
        .header("x-goog-api-key", &req.api_key)
        .send_json(&body)
        .map_err(|e| net_err(SERVICE, e))?;
    let json = read_json(resp, SERVICE)?;
    let text = text_of(&json);
    if text.is_empty()
        && let Some(reason) = json
            .pointer("/promptFeedback/blockReason")
            .and_then(|r| r.as_str())
    {
        log::warn!("Gemini blocked the prompt: {reason}");
        return Err(Error::Llm(
            "Gemini declined to answer. Run it again, or pick another model.".into(),
        ));
    }
    Ok(Completion {
        text,
        usage: usage_of(&json),
    })
}

/// `usageMetadata`: the prompt, and the answer with any thinking.
fn usage_of(json: &serde_json::Value) -> Option<Usage> {
    let meta = json.get("usageMetadata")?;
    let count = |key: &str| meta.get(key).and_then(serde_json::Value::as_u64);
    Some(Usage {
        input: count("promptTokenCount")?,
        output: count("candidatesTokenCount").unwrap_or(0)
            + count("thoughtsTokenCount").unwrap_or(0),
    })
}

/// The first candidate's text parts, joined; thought summaries
/// (`"thought": true`) are left out.
fn text_of(json: &serde_json::Value) -> String {
    json.pointer("/candidates/0/content/parts")
        .and_then(|p| p.as_array())
        .map(|parts| {
            parts
                .iter()
                .filter(|p| p["thought"] != true)
                .filter_map(|p| p["text"].as_str())
                .collect::<Vec<_>>()
                .join("")
        })
        .unwrap_or_default()
}

pub(super) fn list_models(api_key: &str) -> Result<Vec<String>, Error> {
    list_models_at(&base(), api_key)
}

pub(super) fn list_models_at(base: &str, api_key: &str) -> Result<Vec<String>, Error> {
    let mut out = Vec::new();
    let mut page_token = String::new();
    // A handful of pages at most; the list is about a hundred models.
    for _ in 0..10 {
        let mut url = format!("{base}/models?pageSize=1000");
        if !page_token.is_empty() {
            url.push_str("&pageToken=");
            url.push_str(&page_token);
        }
        let resp = agent(Duration::from_secs(30))
            .get(&url)
            .header("x-goog-api-key", api_key)
            .call()
            .map_err(|e| net_err(SERVICE, e))?;
        let json = read_json(resp, SERVICE)?;
        out.extend(text_models(&json));
        match json["nextPageToken"].as_str() {
            Some(t) if !t.is_empty() => page_token = t.to_owned(),
            _ => break,
        }
    }
    Ok(out)
}

/// The models of one list page that can generate text, as bare ids.
fn text_models(json: &serde_json::Value) -> Vec<String> {
    json["models"]
        .as_array()
        .map(|models| {
            models
                .iter()
                .filter(|m| {
                    m["supportedGenerationMethods"]
                        .as_array()
                        .is_some_and(|g| g.iter().any(|g| g == "generateContent"))
                })
                .filter_map(|m| m["name"].as_str())
                .map(|n| n.trim_start_matches("models/").to_owned())
                // Image, speech and embedding models also list
                // generateContent; they make poor summarizers.
                .filter(|n| n.starts_with("gemini") && !n.contains("tts") && !n.contains("image"))
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_thought_parts() {
        let json = json!({
            "candidates": [{ "content": { "parts": [
                { "text": "thinking…", "thought": true },
                { "text": "Resumen." }
            ]}}]
        });
        assert_eq!(text_of(&json), "Resumen.");
    }

    #[test]
    fn lists_text_models_only() {
        let json = json!({ "models": [
            { "name": "models/gemini-3.8-flash", "supportedGenerationMethods": ["generateContent"] },
            { "name": "models/gemini-3.8-flash-tts", "supportedGenerationMethods": ["generateContent"] },
            { "name": "models/text-embedding-004", "supportedGenerationMethods": ["embedContent"] }
        ]});
        assert_eq!(text_models(&json), vec!["gemini-3.8-flash".to_owned()]);
    }
}
