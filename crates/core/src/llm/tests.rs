//! The clients against a local mock server.

use super::{Request, Usage, anthropic, google, mock, openai, system_prompt};
use crate::config::{Config, Provider};

fn request(provider: Provider, model: &str) -> Request {
    Request {
        provider,
        api_key: "test-key".into(),
        base_url: String::new(),
        model: model.into(),
        system: system_prompt("Summarize it.", "Spanish", ""),
        transcript: "so um the thing is we ship friday".into(),
    }
}

#[test]
fn anthropic_sends_key_version_model_and_transcript_and_reads_the_text() {
    let (base, seen) = mock::serve_once(
        200,
        r#"{"content":[{"type":"text","text":"Se publica el viernes."}],"stop_reason":"end_turn","usage":{"input_tokens":412,"output_tokens":9}}"#,
    );
    let out =
        anthropic::complete_at(&base, &request(Provider::Anthropic, "claude-haiku-5-5")).unwrap();
    assert_eq!(out.text, "Se publica el viernes.");
    assert_eq!(
        out.usage,
        Some(Usage {
            input: 412,
            output: 9
        })
    );
    let seen = seen.join().unwrap();
    assert_eq!(seen.request_line, "POST /messages HTTP/1.1");
    assert_eq!(seen.header("x-api-key"), Some("test-key"));
    assert_eq!(seen.header("anthropic-version"), Some("2023-06-01"));
    assert_eq!(seen.body["model"], "claude-haiku-5-5");
    let system = seen.body["system"].as_str().unwrap_or_default();
    assert!(system.contains("it in Spanish"), "system was: {system}");
    assert_eq!(seen.body["messages"][0]["role"], "user");
    assert_eq!(
        seen.body["messages"][0]["content"],
        "so um the thing is we ship friday"
    );
    assert!(
        seen.body["max_tokens"].as_u64().is_some_and(|n| n > 0),
        "max_tokens was {}",
        seen.body["max_tokens"]
    );
}

#[test]
fn anthropic_error_reports_the_apis_own_message() {
    let (base, seen) = mock::serve_once(
        401,
        r#"{"type":"error","error":{"type":"authentication_error","message":"invalid x-api-key"}}"#,
    );
    let err = anthropic::complete_at(&base, &request(Provider::Anthropic, "m")).unwrap_err();
    assert_eq!(
        err.to_string(),
        "Anthropic rejected the API key. Check it in Settings."
    );
    seen.join().unwrap();
}

#[test]
fn anthropic_model_list_returns_ids_in_api_order() {
    let (base, seen) = mock::serve_once(
        200,
        r#"{"data":[{"id":"claude-opus-5-5"},{"id":"claude-haiku-5-5"}],"has_more":false}"#,
    );
    let models = anthropic::list_models_at(&base, "k").unwrap();
    assert_eq!(models, vec!["claude-opus-5-5", "claude-haiku-5-5"]);
    let line = seen.join().unwrap().request_line;
    assert!(
        line.starts_with("GET /models?limit="),
        "request line was: {line}"
    );
}

#[test]
fn gemini_sends_key_instructions_and_transcript_and_joins_text_parts() {
    let (base, seen) = mock::serve_once(
        200,
        r#"{"candidates":[{"content":{"role":"model","parts":[{"text":"Se publica "},{"text":"el viernes."}]}}],"usageMetadata":{"promptTokenCount":380,"candidatesTokenCount":7,"thoughtsTokenCount":20}}"#,
    );
    let out =
        google::complete_at(&base, &request(Provider::Google, "models/gemini-3.8-flash")).unwrap();
    assert_eq!(out.text, "Se publica el viernes.");
    // Thinking counts as output: it is billed as output.
    assert_eq!(
        out.usage,
        Some(Usage {
            input: 380,
            output: 27
        })
    );
    let seen = seen.join().unwrap();
    assert_eq!(
        seen.request_line,
        "POST /models/gemini-3.8-flash:generateContent HTTP/1.1"
    );
    assert_eq!(seen.header("x-goog-api-key"), Some("test-key"));
    let system = seen.body["systemInstruction"]["parts"][0]["text"]
        .as_str()
        .unwrap_or_default();
    assert!(system.contains("it in Spanish"), "system was: {system}");
    assert_eq!(
        seen.body["contents"][0]["parts"][0]["text"],
        "so um the thing is we ship friday"
    );
}

#[test]
fn gemini_error_reports_the_apis_own_message() {
    let (base, seen) = mock::serve_once(
        400,
        r#"{"error":{"code":400,"message":"API key not valid.","status":"INVALID_ARGUMENT"}}"#,
    );
    let err = google::complete_at(&base, &request(Provider::Google, "g")).unwrap_err();
    assert_eq!(
        err.to_string(),
        "Gemini: API key not valid. Check the API key in Settings."
    );
    seen.join().unwrap();
}

#[test]
fn gemini_blocked_prompt_says_why() {
    let (base, seen) = mock::serve_once(200, r#"{"promptFeedback":{"blockReason":"SAFETY"}}"#);
    let err = google::complete_at(&base, &request(Provider::Google, "g")).unwrap_err();
    assert!(
        err.to_string().starts_with("Gemini declined"),
        "error was: {err}"
    );
    seen.join().unwrap();
}

#[test]
fn the_picked_prompt_and_the_vocabulary_go_into_the_request() {
    let cfg = Config {
        provider: Provider::Local,
        prompt: "Meeting notes".into(),
        vocabulary: "LiteLLM, Kubernetes".into(),
        ..Config::default()
    };
    let req = Request::from_config(&cfg, "hola").unwrap();
    assert!(
        req.system.contains("Write it as meeting notes"),
        "{}",
        req.system
    );
    assert!(
        req.system
            .contains("exactly like this: LiteLLM, Kubernetes."),
        "{}",
        req.system
    );
}

#[test]
fn no_usage_reported_is_no_usage_shown() {
    let (base, seen) = mock::serve_once(200, r#"{"choices":[{"message":{"content":"Hecho."}}]}"#);
    let req = request(Provider::DeepSeek, "deepseek-flash");
    let out = openai::complete_at(openai::service(Provider::DeepSeek), &base, &req).unwrap();
    assert_eq!(out.usage, None);
    seen.join().unwrap();
}

#[test]
fn openai_sends_bearer_key_system_and_transcript_and_skips_reasoning() {
    let (base, seen) = mock::serve_once(
        200,
        r#"{"choices":[{"index":0,"message":{"role":"assistant","content":"Se publica el viernes."}}],"usage":{"prompt_tokens":350,"completion_tokens":8}}"#,
    );
    let req = request(Provider::OpenAi, "gpt-6-luna");
    let out = openai::complete_at(openai::service(Provider::OpenAi), &base, &req).unwrap();
    assert_eq!(out.text, "Se publica el viernes.");
    assert_eq!(
        out.usage,
        Some(Usage {
            input: 350,
            output: 8
        })
    );
    let seen = seen.join().unwrap();
    assert_eq!(seen.request_line, "POST /chat/completions HTTP/1.1");
    assert_eq!(seen.header("authorization"), Some("Bearer test-key"));
    assert_eq!(seen.body["model"], "gpt-6-luna");
    assert_eq!(seen.body["messages"][0]["role"], "system");
    assert!(
        seen.body["messages"][0]["content"]
            .as_str()
            .is_some_and(|s| s.contains("it in Spanish"))
    );
    assert_eq!(
        seen.body["messages"][1]["content"],
        "so um the thing is we ship friday"
    );
    assert_eq!(seen.body["reasoning_effort"], "none");
    assert!(
        seen.body["max_completion_tokens"]
            .as_u64()
            .is_some_and(|n| n > 0)
    );
}

#[test]
fn openai_retries_without_reasoning_effort_when_a_model_refuses_it() {
    let (base, seen) = mock::serve(vec![
        (
            400,
            r#"{"error":{"message":"Unsupported value: 'reasoning_effort' does not support 'none' with this model.","param":"reasoning_effort"}}"#,
        ),
        (200, r#"{"choices":[{"message":{"content":"Listo."}}]}"#),
    ]);
    let req = request(Provider::OpenAi, "gpt-6.2-astra");
    let out = openai::complete_at(openai::service(Provider::OpenAi), &base, &req).unwrap();
    assert_eq!(out.text, "Listo.");
    let seen = seen.join().unwrap();
    assert_eq!(seen[0].body["reasoning_effort"], "none");
    assert!(
        seen[1].body.get("reasoning_effort").is_none(),
        "second body: {}",
        seen[1].body
    );
    assert!(seen[1].body["max_completion_tokens"].as_u64().is_some());
}

#[test]
fn deepseek_turns_thinking_off() {
    let (base, seen) = mock::serve_once(200, r#"{"choices":[{"message":{"content":"Hecho."}}]}"#);
    let req = request(Provider::DeepSeek, "deepseek-flash");
    let out = openai::complete_at(openai::service(Provider::DeepSeek), &base, &req).unwrap();
    assert_eq!(out.text, "Hecho.");
    let seen = seen.join().unwrap();
    assert_eq!(seen.body["thinking"]["type"], "disabled");
    assert!(seen.body["max_tokens"].as_u64().is_some_and(|n| n > 0));
    assert!(seen.body.get("reasoning_effort").is_none());
}

#[test]
fn openai_bad_key_says_so() {
    let (base, seen) = mock::serve_once(
        401,
        r#"{"error":{"message":"Incorrect API key provided.","type":"invalid_request_error"}}"#,
    );
    let req = request(Provider::OpenAi, "m");
    let err = openai::complete_at(openai::service(Provider::OpenAi), &base, &req).unwrap_err();
    assert_eq!(
        err.to_string(),
        "OpenAI rejected the API key. Check it in Settings."
    );
    seen.join().unwrap();
}

#[test]
fn openai_model_list_sends_the_key() {
    let (base, seen) = mock::serve_once(200, r#"{"data":[{"id":"gpt-6-luna","created":2}]}"#);
    let models = openai::list_models_at(openai::service(Provider::OpenAi), &base, "k").unwrap();
    assert_eq!(models, vec!["gpt-6-luna"]);
    let seen = seen.join().unwrap();
    assert_eq!(seen.request_line, "GET /models HTTP/1.1");
    assert_eq!(seen.header("authorization"), Some("Bearer k"));
}

#[test]
fn local_server_gets_no_key_and_thinking_off() {
    let (base, seen) = mock::serve_once(200, r#"{"choices":[{"message":{"content":"Hecho."}}]}"#);
    let req = Request {
        api_key: String::new(),
        base_url: base.clone(),
        ..request(Provider::Local, "qwen3.5:4b")
    };
    let out = openai::complete(openai::service(Provider::Local), &req).unwrap();
    assert_eq!(out.text, "Hecho.");
    let seen = seen.join().unwrap();
    assert_eq!(seen.request_line, "POST /chat/completions HTTP/1.1");
    assert!(seen.header("authorization").is_none(), "sent a key");
    assert_eq!(seen.body["model"], "qwen3.5:4b");
    assert_eq!(seen.body["reasoning_effort"], "none");
    assert!(seen.body["max_tokens"].as_u64().is_some_and(|n| n > 0));
}

#[test]
fn local_server_not_running_says_so() {
    // Nothing listens on a port that was just freed.
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let req = Request {
        api_key: String::new(),
        base_url: format!("http://127.0.0.1:{port}/v1"),
        ..request(Provider::Local, "qwen3.5:4b")
    };
    let err = openai::complete(openai::service(Provider::Local), &req).unwrap_err();
    assert!(
        err.to_string()
            .starts_with(&format!("Nothing answered at http://127.0.0.1:{port}/v1.")),
        "error was: {err}"
    );
}

#[test]
fn local_needs_no_key_to_build_a_request() {
    let cfg = Config {
        provider: Provider::Local,
        ..Config::default()
    };
    let req = Request::from_config(&cfg, "hola").unwrap();
    assert_eq!(req.base_url, "http://localhost:11434/v1");
    assert_eq!(req.model, "qwen3.5:4b");
}

#[test]
fn a_result_cut_at_the_limit_says_so() {
    let (base, seen) = mock::serve_once(
        200,
        r#"{"content":[{"type":"text","text":"Primero, "}],"stop_reason":"max_tokens"}"#,
    );
    let out = anthropic::complete_at(&base, &request(Provider::Anthropic, "m")).unwrap();
    assert!(out.truncated, "stop_reason max_tokens is a cut result");
    seen.join().unwrap();

    let (base, seen) = mock::serve_once(
        200,
        r#"{"choices":[{"message":{"content":"Primero, "},"finish_reason":"length"}]}"#,
    );
    let req = request(Provider::OpenAi, "m");
    let out = openai::complete_at(openai::service(Provider::OpenAi), &base, &req).unwrap();
    assert!(out.truncated, "finish_reason length is a cut result");
    seen.join().unwrap();

    let (base, seen) = mock::serve_once(
        200,
        r#"{"candidates":[{"content":{"parts":[{"text":"Primero, "}]},"finishReason":"MAX_TOKENS"}]}"#,
    );
    let out = google::complete_at(&base, &request(Provider::Google, "g")).unwrap();
    assert!(out.truncated, "finishReason MAX_TOKENS is a cut result");
    seen.join().unwrap();
}

#[test]
fn a_finished_result_is_not_cut() {
    let (base, seen) = mock::serve_once(
        200,
        r#"{"choices":[{"message":{"content":"Listo."},"finish_reason":"stop"}]}"#,
    );
    let req = request(Provider::OpenAi, "m");
    let out = openai::complete_at(openai::service(Provider::OpenAi), &base, &req).unwrap();
    assert!(!out.truncated);
    seen.join().unwrap();
}

#[test]
fn a_400_about_something_else_says_only_what_the_api_said() {
    let (base, seen) = mock::serve_once(
        400,
        r#"{"error":{"message":"This request is too long. Shorten it.","param":"messages"}}"#,
    );
    let req = request(Provider::OpenAi, "m");
    let err = openai::complete_at(openai::service(Provider::OpenAi), &base, &req).unwrap_err();
    assert_eq!(
        err.to_string(),
        "OpenAI: This request is too long. Shorten it."
    );
    seen.join().unwrap();
}

#[test]
fn errors_fixed_in_settings_drop_in_settings_on_that_page() {
    let (base, seen) = mock::serve_once(401, r#"{"error":{"message":"bad key"}}"#);
    let err = anthropic::list_models_at(&base, "k").unwrap_err();
    let crate::Error::Llm(llm) = err else {
        panic!("expected an LLM error, got {err:?}");
    };
    assert_eq!(
        llm.to_string(),
        "Anthropic rejected the API key. Check it in Settings."
    );
    assert_eq!(
        llm.on_settings_page(),
        "Anthropic rejected the API key. Check it."
    );
    seen.join().unwrap();
}

#[test]
fn an_empty_transcript_is_not_sent() {
    let err = Request::from_config(&Config::default(), "  ").unwrap_err();
    assert!(
        err.to_string().starts_with("The transcript is empty"),
        "error was: {err}"
    );
}
