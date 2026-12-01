//! The blocking HTTP pieces both clients share.

use std::time::Duration;

use crate::Error;

/// A blocking HTTP agent that hands back error bodies instead of
/// turning 4xx/5xx into opaque errors: the APIs explain failures there.
pub(super) fn agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(timeout))
        .build()
        .into()
}

/// Reads a response: the parsed JSON on 2xx, else an error carrying
/// the API's own message when it gave one.
pub(super) fn read_json(
    mut resp: ureq::http::Response<ureq::Body>,
    service: &str,
) -> Result<serde_json::Value, Error> {
    let status = resp.status();
    let body = resp
        .body_mut()
        .with_config()
        .limit(16 * 1024 * 1024)
        .read_to_string()
        .map_err(|e| {
            log::warn!("{service}: reading the reply: {e}");
            Error::Llm(format!("The reply from {service} broke off. Run it again."))
        })?;
    let json: serde_json::Value = serde_json::from_str(&body).unwrap_or(serde_json::Value::Null);
    if status.is_success() {
        return Ok(json);
    }
    let message = json
        .pointer("/error/message")
        .and_then(|m| m.as_str())
        .map(str::to_owned)
        .unwrap_or_else(|| body.chars().take(300).collect());
    let code = status.as_u16();
    log::warn!("{service} answered {code}: {message}");
    Err(Error::Llm(match code {
        // Gemini answers a bad key with 400 and its own short message.
        400 => format!("{service}: {message} Check the API key and the model in Settings."),
        401 | 403 => format!("{service} rejected the API key. Check it in Settings."),
        404 => format!("{service} does not know this model. Check the model in Settings."),
        429 => format!("{service} is rate limiting. Wait a minute, or pick another model."),
        500.. => format!("{service} is having trouble. Run it again in a moment."),
        _ => format!("{service}: {message}"),
    }))
}

pub(super) fn net_err(service: &str, e: ureq::Error) -> Error {
    log::warn!("{service}: {e}");
    Error::Llm(format!(
        "Could not reach {service}. Check your connection and run it again."
    ))
}
