//! OpenAI-style Chat Completions, spoken by OpenAI, DeepSeek and local
//! servers (Ollama, LM Studio, llama.cpp): `POST {base}/chat/completions`,
//! `GET {base}/models`.

use std::time::Duration;

use serde_json::{Value, json};

use super::http::{agent, net_err, read_json};
use super::{Completion, Request, Usage};
use crate::Error;
use crate::config::Provider;

/// What differs between the services that speak this format.
pub(super) struct Service {
    name: &'static str,
    default_base: &'static str,
    base_env: &'static str,
    /// Field names and values that keep the answer quick: summaries
    /// need no long reasoning.
    extras: fn() -> Value,
    /// The extras a model may refuse, named as its error would name them.
    refusable: &'static str,
    /// How long a summary may take. A local model on the CPU may also
    /// have to load first.
    timeout: Duration,
    /// Whether this is a server on this computer: any model it lists is
    /// fair game, and "unreachable" means it is not running.
    local: bool,
}

const OPENAI: Service = Service {
    name: "OpenAI",
    default_base: "https://api.openai.com/v1",
    base_env: "OPENAI_BASE_URL",
    // Current models take `max_completion_tokens`; GPT-6 Luna and Sol
    // skip reasoning with "none". Models that refuse it are retried
    // without it.
    extras: || json!({ "max_completion_tokens": 8192, "reasoning_effort": "none" }),
    refusable: "reasoning_effort",
    timeout: Duration::from_secs(180),
    local: false,
};

const DEEPSEEK: Service = Service {
    name: "DeepSeek",
    default_base: "https://api.deepseek.com",
    base_env: "DEEPSEEK_BASE_URL",
    // Thinking is on by default and only slows a summary down.
    extras: || json!({ "max_tokens": 8192, "thinking": { "type": "disabled" } }),
    refusable: "thinking",
    timeout: Duration::from_secs(180),
    local: false,
};

const LOCAL: Service = Service {
    name: "The local server",
    default_base: "http://localhost:11434/v1",
    base_env: "RAMBLE_LOCAL_BASE_URL",
    // Ollama and llama.cpp take "none" to skip thinking (Qwen3.5 thinks
    // by default); `max_tokens` is the field every local server reads.
    extras: || json!({ "max_tokens": 8192, "reasoning_effort": "none" }),
    refusable: "reasoning_effort",
    timeout: Duration::from_secs(600),
    local: true,
};

pub(super) fn service(provider: Provider) -> &'static Service {
    match provider {
        Provider::DeepSeek => &DEEPSEEK,
        Provider::Local => &LOCAL,
        _ => &OPENAI,
    }
}

impl Service {
    /// `configured` when set (a local server's address), else the env
    /// override (a proxy, or a test server), else the default.
    fn base(&self, configured: &str) -> String {
        if !configured.is_empty() {
            return configured.trim_end_matches('/').to_owned();
        }
        std::env::var(self.base_env)
            .ok()
            .map(|b| b.trim_end_matches('/').to_owned())
            .filter(|b| !b.is_empty())
            .unwrap_or_else(|| self.default_base.to_owned())
    }

    /// Could not connect: for a local server that means it is not running.
    fn unreachable(&self, base: &str, e: ureq::Error) -> Error {
        if !self.local {
            return net_err(self.name, e);
        }
        log::warn!("{base}: {e}");
        Error::Llm(format!(
            "Nothing answered at {base}. Start Ollama or LM Studio, or check the server in Settings."
        ))
    }
}

/// Adds the key, when there is one: local servers mostly take none.
fn with_key<B>(req: ureq::RequestBuilder<B>, key: &str) -> ureq::RequestBuilder<B> {
    if key.is_empty() {
        req
    } else {
        req.header("authorization", &format!("Bearer {key}"))
    }
}

pub(super) fn complete(svc: &Service, req: &Request) -> Result<Completion, Error> {
    complete_at(svc, &svc.base(&req.base_url), req)
}

pub(super) fn complete_at(svc: &Service, base: &str, req: &Request) -> Result<Completion, Error> {
    match send(svc, base, req, true) {
        // An older or bigger model that does not take the speed-up:
        // ask again with the plain request.
        Err(Error::Llm(msg)) if msg.contains(svc.refusable) => {
            log::info!("{}: retrying without {}", svc.name, svc.refusable);
            send(svc, base, req, false)
        }
        other => other,
    }
}

fn send(svc: &Service, base: &str, req: &Request, extras: bool) -> Result<Completion, Error> {
    let mut body = json!({
        "model": req.model,
        "messages": [
            { "role": "system", "content": req.system },
            { "role": "user", "content": req.transcript },
        ],
    });
    let add = (svc.extras)();
    if let (Some(body), Some(add)) = (body.as_object_mut(), add.as_object()) {
        for (k, v) in add {
            if extras || k != svc.refusable {
                body.insert(k.clone(), v.clone());
            }
        }
    }
    let resp = with_key(
        agent(svc.timeout).post(&format!("{base}/chat/completions")),
        &req.api_key,
    )
    .send_json(&body)
    .map_err(|e| svc.unreachable(base, e))?;
    let json = read_json(resp, svc.name)?;
    Ok(Completion {
        text: text_of(&json),
        usage: usage_of(&json),
    })
}

/// `usage.prompt_tokens` / `completion_tokens` (reasoning included).
fn usage_of(json: &Value) -> Option<Usage> {
    Some(Usage {
        input: json.pointer("/usage/prompt_tokens")?.as_u64()?,
        output: json.pointer("/usage/completion_tokens")?.as_u64()?,
    })
}

/// The first choice's message text. A model that thinks out loud in
/// spite of being asked not to wraps it in `<think>…</think>`, which is
/// dropped.
fn text_of(json: &Value) -> String {
    let text = json
        .pointer("/choices/0/message/content")
        .and_then(Value::as_str)
        .unwrap_or_default();
    match text.rsplit_once("</think>") {
        Some((_, answer)) => answer.to_owned(),
        None => text.to_owned(),
    }
}

pub(super) fn list_models(
    svc: &Service,
    api_key: &str,
    base_url: &str,
) -> Result<Vec<String>, Error> {
    list_models_at(svc, &svc.base(base_url), api_key)
}

pub(super) fn list_models_at(
    svc: &Service,
    base: &str,
    api_key: &str,
) -> Result<Vec<String>, Error> {
    let resp = with_key(
        agent(Duration::from_secs(30)).get(&format!("{base}/models")),
        api_key,
    )
    .call()
    .map_err(|e| svc.unreachable(base, e))?;
    let json = read_json(resp, svc.name)?;
    Ok(chat_models(&json, svc.local))
}

/// The ids that can write a summary, newest first. OpenAI lists its
/// speech, image and embedding models in the same place; a local server
/// lists whatever was installed, so only embedding models are left out.
fn chat_models(json: &Value, local: bool) -> Vec<String> {
    const NOT_CHAT: [&str; 11] = [
        "audio",
        "realtime",
        "tts",
        "transcribe",
        "image",
        "embedding",
        "moderation",
        "search",
        "instruct",
        "live",
        "codex",
    ];
    let mut models: Vec<(i64, String)> = json["data"]
        .as_array()
        .map(|models| {
            models
                .iter()
                .filter_map(|m| Some((m["created"].as_i64().unwrap_or(0), m["id"].as_str()?)))
                .filter(|(_, id)| {
                    if local {
                        !id.contains("embed")
                    } else {
                        !NOT_CHAT.iter().any(|w| id.contains(w))
                    }
                })
                .filter(|(_, id)| {
                    local
                        || id.starts_with("gpt-")
                        || id.starts_with("deepseek")
                        || (id.starts_with('o')
                            && id[1..].starts_with(|c: char| c.is_ascii_digit()))
                })
                .map(|(t, id)| (t, id.to_owned()))
                .collect()
        })
        .unwrap_or_default();
    // Stable, so DeepSeek's undated list keeps its own order.
    models.sort_by_key(|(t, _)| std::cmp::Reverse(*t));
    models.into_iter().map(|(_, id)| id).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_chat_models_newest_first() {
        let json = json!({ "data": [
            { "id": "gpt-5-nano", "created": 1 },
            { "id": "gpt-6-luna", "created": 3 },
            { "id": "gpt-4o-mini-transcribe", "created": 4 },
            { "id": "text-embedding-3-small", "created": 5 },
            { "id": "o3", "created": 2 },
            { "id": "omni-moderation-latest", "created": 6 }
        ]});
        assert_eq!(
            chat_models(&json, false),
            vec!["gpt-6-luna", "o3", "gpt-5-nano"]
        );
    }

    #[test]
    fn keeps_deepseek_order() {
        let json = json!({ "data": [{ "id": "deepseek-flash" }, { "id": "deepseek-v4-pro" }]});
        assert_eq!(
            chat_models(&json, false),
            vec!["deepseek-flash", "deepseek-v4-pro"]
        );
    }

    #[test]
    fn keeps_any_local_model_but_embeddings() {
        let json = json!({ "data": [
            { "id": "qwen3.5:4b", "created": 2 },
            { "id": "nomic-embed-text:latest", "created": 3 },
            { "id": "gemma4:e4b", "created": 1 }
        ]});
        assert_eq!(chat_models(&json, true), vec!["qwen3.5:4b", "gemma4:e4b"]);
    }

    #[test]
    fn drops_thinking_left_in_the_answer() {
        let json = json!({ "choices": [{ "message": {
            "content": "<think>The user wants a summary.</think>\n\nListo."
        }}]});
        assert_eq!(text_of(&json).trim(), "Listo.");
    }
}
