//! OpenAI-style Chat Completions, spoken by OpenAI, DeepSeek and local
//! servers (Ollama, LM Studio, llama.cpp): `POST {base}/chat/completions`,
//! `GET {base}/models`.

use std::time::Duration;

use serde_json::{Value, json};

use super::http::{Refusal, agent, env_base, net_err, read_reply};
use super::request::MAX_OUTPUT_TOKENS;
use super::{Completion, Request, Usage};
use crate::Error;
use crate::config::Provider;

/// Where a service's server is.
enum Base {
    /// A public API: `env` overrides `default` (a proxy, or a test server).
    Public {
        env: &'static str,
        default: &'static str,
    },
    /// A server on this computer, at the address in the settings, which
    /// always has one ([`Provider::default_base_url`]).
    Local,
}

/// What differs between the services that speak this format.
pub(super) struct Service {
    name: &'static str,
    base: Base,
    /// Field names and values that keep the answer quick: summaries
    /// need no long reasoning.
    extras: fn() -> Value,
    /// The extras a model may refuse, named as its error would name them.
    refusable: &'static str,
    /// How long a summary may take. A local model on the CPU may also
    /// have to load first.
    timeout: Duration,
}

const OPENAI: Service = Service {
    name: "OpenAI",
    base: Base::Public {
        env: "OPENAI_BASE_URL",
        default: "https://api.openai.com/v1",
    },
    // Current models take `max_completion_tokens`; GPT-6 Luna and Sol
    // skip reasoning with "none". Models that refuse it are retried
    // without it.
    extras: || json!({ "max_completion_tokens": MAX_OUTPUT_TOKENS, "reasoning_effort": "none" }),
    refusable: "reasoning_effort",
    timeout: Duration::from_secs(180),
};

const DEEPSEEK: Service = Service {
    name: "DeepSeek",
    base: Base::Public {
        env: "DEEPSEEK_BASE_URL",
        default: "https://api.deepseek.com",
    },
    // Thinking is on by default and only slows a summary down.
    extras: || json!({ "max_tokens": MAX_OUTPUT_TOKENS, "thinking": { "type": "disabled" } }),
    refusable: "thinking",
    timeout: Duration::from_secs(180),
};

const LOCAL: Service = Service {
    name: "The local server",
    base: Base::Local,
    // Ollama and llama.cpp take "none" to skip thinking (Qwen3.5 thinks
    // by default); `max_tokens` is the field every local server reads.
    extras: || json!({ "max_tokens": MAX_OUTPUT_TOKENS, "reasoning_effort": "none" }),
    refusable: "reasoning_effort",
    timeout: Duration::from_secs(600),
};

pub(super) fn service(provider: Provider) -> &'static Service {
    match provider {
        Provider::DeepSeek => &DEEPSEEK,
        Provider::Local => &LOCAL,
        _ => &OPENAI,
    }
}

impl Service {
    /// Whether this is a server on this computer: any model it lists is
    /// fair game, and "unreachable" means it is not running.
    fn is_local(&self) -> bool {
        matches!(self.base, Base::Local)
    }

    /// The server to call: the configured one for a local server, else
    /// the public API (or its override).
    fn base(&self, configured: &str) -> String {
        match self.base {
            Base::Public { env, default } => env_base(env, default),
            Base::Local => configured.trim_end_matches('/').to_owned(),
        }
    }

    /// Could not connect: for a local server that means it is not
    /// running, or, after a long wait, that the model is too slow.
    fn unreachable(&self, base: &str, e: &ureq::Error) -> Error {
        if !self.is_local() {
            return net_err(self.name, e);
        }
        log::warn!("{base}: {e}");
        if matches!(e, ureq::Error::Timeout(_)) {
            return Error::Llm(crate::LlmError::fix_in_settings(
                "The local model took too long to answer. Run it again, or",
                "pick a smaller model",
            ));
        }
        Error::Llm(crate::LlmError::fix_in_settings(
            format!("Nothing answered at {base}. Start Ollama or LM Studio, or"),
            "check the server",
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
    match send(svc, base, req, true)? {
        Ok(done) => Ok(done),
        // An older or bigger model that does not take the speed-up:
        // ask again with the plain request.
        Err(refusal) if refusal.status == 400 && refusal.is_about(svc.refusable) => {
            log::info!("{}: retrying without {}", svc.name, svc.refusable);
            send(svc, base, req, false)?.map_err(|r| r.into_error(svc.name))
        }
        Err(refusal) => Err(refusal.into_error(svc.name)),
    }
}

/// One attempt: `Ok(Err(refusal))` when the API said no.
fn send(
    svc: &Service,
    base: &str,
    req: &Request,
    extras: bool,
) -> Result<Result<Completion, Refusal>, Error> {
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
    .map_err(|e| svc.unreachable(base, &e))?;
    Ok(read_reply(resp, svc.name)?.map(|json| Completion {
        text: text_of(&json, svc.is_local()),
        usage: usage_of(&json),
        truncated: json.pointer("/choices/0/finish_reason") == Some(&json!("length")),
    }))
}

/// `usage.prompt_tokens` / `completion_tokens` (reasoning included).
fn usage_of(json: &Value) -> Option<Usage> {
    Some(Usage {
        input: json.pointer("/usage/prompt_tokens")?.as_u64()?,
        output: json.pointer("/usage/completion_tokens")?.as_u64()?,
    })
}

/// The first choice's message text. A model that thinks out loud in
/// spite of being asked not to puts it first, in `<think>…</think>`,
/// which is dropped. A local server's chat template may leave out the
/// opening tag; anywhere else, a `</think>` with no `<think>` before it
/// is part of the answer.
fn text_of(json: &Value, local: bool) -> String {
    let text = json
        .pointer("/choices/0/message/content")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let start = text.trim_start();
    if let Some(rest) = start.strip_prefix("<think>") {
        return match rest.split_once("</think>") {
            Some((_, answer)) => answer.to_owned(),
            // Thinking that never ended: nothing after it to keep.
            None => String::new(),
        };
    }
    if local
        && let Some((thinking, answer)) = text.split_once("</think>")
        && !thinking.contains("<think>")
    {
        return answer.to_owned();
    }
    text.to_owned()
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
    .map_err(|e| svc.unreachable(base, &e))?;
    let json = read_reply(resp, svc.name)?.map_err(|r| r.into_error(svc.name))?;
    Ok(chat_models(&json, svc.is_local()))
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
        assert_eq!(text_of(&json, false).trim(), "Listo.");
    }

    #[test]
    fn a_closing_think_tag_inside_the_answer_is_kept() {
        let content = "Use <think> and </think> to mark it, then close the tag.";
        let json = json!({ "choices": [{ "message": { "content": content }}]});
        assert_eq!(text_of(&json, false), content);
        assert_eq!(text_of(&json, true), content);
    }

    #[test]
    fn a_local_model_may_leave_out_the_opening_tag() {
        let json = json!({ "choices": [{ "message": {
            "content": "Thinking about it.</think>\nListo."
        }}]});
        assert_eq!(text_of(&json, true).trim(), "Listo.");
        assert_eq!(
            text_of(&json, false),
            "Thinking about it.</think>\nListo.",
            "a public API's answer is kept whole"
        );
    }
}
