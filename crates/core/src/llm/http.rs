//! The blocking HTTP pieces every client shares.

use std::time::Duration;

use crate::Error;
use crate::error::LlmError;

/// A blocking HTTP agent that hands back error bodies instead of
/// turning 4xx/5xx into opaque errors: the APIs explain failures there.
pub(super) fn agent(timeout: Duration) -> ureq::Agent {
    crate::net::config()
        .http_status_as_error(false)
        .timeout_global(Some(timeout))
        .build()
        .into()
}

/// `var` from the environment when set (a proxy, or a test server),
/// without a trailing slash; else `default`.
pub(super) fn env_base(var: &str, default: &str) -> String {
    std::env::var(var)
        .ok()
        .map(|b| b.trim().trim_end_matches('/').to_owned())
        .filter(|b| !b.is_empty())
        .unwrap_or_else(|| default.to_owned())
}

/// A 4xx or 5xx, with the API's own explanation.
#[derive(Debug)]
pub(super) struct Refusal {
    pub status: u16,
    /// The API's message, or the start of the body when it gave none.
    pub message: String,
    /// The request field it objects to, when it says (`error.param`).
    pub param: Option<String>,
}

impl Refusal {
    /// Whether it objects to `field`: by name where the API gives one,
    /// else by the field's name in its message.
    pub fn is_about(&self, field: &str) -> bool {
        self.param.as_deref() == Some(field) || self.message.contains(field)
    }

    /// What to tell the person.
    pub fn into_error(self, service: &str) -> Error {
        let Self {
            status, message, ..
        } = self;
        log::warn!("{service} answered {status}: {message}");
        Error::Llm(match status {
            // Gemini answers a bad key with 400 and its own short
            // message; other 400s are about the request itself.
            400 => {
                let what = format!("{service}: {message}");
                let lower = message.to_lowercase();
                if lower.contains("api key") || lower.contains("api_key") {
                    LlmError::fix_in_settings(what, "Check the API key")
                } else if lower.contains("model") {
                    LlmError::fix_in_settings(what, "Check the model")
                } else {
                    LlmError::plain(what)
                }
            }
            401 | 403 => {
                LlmError::fix_in_settings(format!("{service} rejected the API key."), "Check it")
            }
            404 => LlmError::fix_in_settings(
                format!("{service} does not know this model."),
                "Check the model",
            ),
            429 => LlmError::plain(format!(
                "{service} is rate limiting. Wait a minute, or pick another model."
            )),
            500.. => LlmError::plain(format!(
                "{service} is having trouble. Run it again in a moment."
            )),
            _ => LlmError::plain(format!("{service}: {message}")),
        })
    }
}

/// Reads a response: `Ok(Ok(json))` on 2xx, `Ok(Err(refusal))` on an
/// error status, `Err` when the body broke off.
pub(super) fn read_reply(
    mut resp: ureq::http::Response<ureq::Body>,
    service: &str,
) -> Result<Result<serde_json::Value, Refusal>, Error> {
    let status = resp.status();
    let body = resp
        .body_mut()
        .with_config()
        .limit(16 * 1024 * 1024)
        .read_to_string()
        .map_err(|e| {
            log::warn!("{service}: reading the reply: {e}");
            Error::llm(format!("The reply from {service} broke off. Run it again."))
        })?;
    let json: serde_json::Value = serde_json::from_str(&body).unwrap_or(serde_json::Value::Null);
    if status.is_success() {
        return Ok(Ok(json));
    }
    let message = json
        .pointer("/error/message")
        .and_then(|m| m.as_str())
        .map(str::to_owned)
        .unwrap_or_else(|| body.chars().take(300).collect());
    let param = json
        .pointer("/error/param")
        .and_then(|p| p.as_str())
        .map(str::to_owned);
    Ok(Err(Refusal {
        status: status.as_u16(),
        message,
        param,
    }))
}

/// Reads a response: the parsed JSON on 2xx, else an error carrying
/// the API's own message when it gave one.
pub(super) fn read_json(
    resp: ureq::http::Response<ureq::Body>,
    service: &str,
) -> Result<serde_json::Value, Error> {
    read_reply(resp, service)?.map_err(|r| r.into_error(service))
}

/// The request never got an answer.
pub(super) fn net_err(service: &str, e: &ureq::Error) -> Error {
    log::warn!("{service}: {e}");
    if matches!(e, ureq::Error::Timeout(_)) {
        return Error::llm(format!(
            "{service} took too long to answer. Run it again, or pick a faster model."
        ));
    }
    Error::llm(format!(
        "Could not reach {service}. Check your connection and run it again."
    ))
}
