//! Turning a transcript into the result: the prompt, and one blocking
//! client per API (Anthropic Messages, Gemini generateContent, and
//! OpenAI-style Chat Completions for OpenAI and DeepSeek).

mod anthropic;
mod google;
mod http;
#[cfg(test)]
mod mock;
mod openai;
mod prompt;
mod request;
#[cfg(test)]
mod tests;

pub use prompt::system_prompt;
pub use request::{Completion, Request, Usage, list_models};
