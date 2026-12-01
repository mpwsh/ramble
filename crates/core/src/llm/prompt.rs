//! The instructions the model gets: write it as me, fix misheard terms,
//! and the mode, language and preferences picked in the app.

use crate::config::Mode;

/// The system prompt for `mode`, translating to `translate_to` when it
/// is not empty, with the user's own `instructions` appended.
pub fn system_prompt(mode: Mode, translate_to: &str, instructions: &str) -> String {
    let task = match mode {
        Mode::Summary => {
            "Turn it into my own concise notes: the main points, decisions, \
             questions and to-dos, in the order they came up. Leave out \
             filler, repetition and false starts."
        }
        Mode::Cleanup | Mode::Transcript => {
            "Turn it into what I would have typed: keep everything I meant, \
             drop filler words, false starts and repetition, fix the \
             punctuation, and split it into paragraphs."
        }
    };
    let language = match translate_to.trim() {
        "" => "Write in the language I used; if I mixed languages, use the one \
               I used most."
            .to_owned(),
        lang => format!("Write it in {lang}, translating as needed."),
    };
    let mut prompt = format!(
        "I dictate my thoughts out loud and you write them down for me. \
         The message is my own speech, run through speech recognition. \
         {task} {language}\n\n\
         Write it as me, in the first person (\"I\", or \"we\" when I say \
         we), as if I had written it myself. Never refer to \"the speaker\", \
         \"the user\" or \"they\" for me, and never mention dictation, a \
         recording, a transcript or speech recognition.\n\n\
         Speech recognition mishears words, above all technical terms and \
         product names, and may mix Spanish and English. Work out from the \
         context what I meant and write the correct term (for example \
         \"cube or net ease\" is Kubernetes). Fix these silently. Do not \
         add anything I did not say.\n\n\
         Reply with the text only: no title, no preamble, no closing remark."
    );
    let extra = instructions.trim();
    if !extra.is_empty() {
        prompt.push_str("\n\nMy preferences:\n");
        prompt.push_str(extra);
    }
    prompt
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_spoken_language_when_no_translation_is_asked() {
        let p = system_prompt(Mode::Summary, "", "");
        assert!(p.contains("the language I used"), "prompt was: {p}");
    }

    #[test]
    fn adds_no_preferences_section_when_there_are_none() {
        let p = system_prompt(Mode::Summary, "", "  ");
        assert!(!p.contains("My preferences"), "prompt was: {p}");
    }

    #[test]
    fn translates_and_ends_with_my_preferences() {
        let p = system_prompt(Mode::Cleanup, "Spanish", "Use bullet points.");
        assert!(p.contains("Write it in Spanish"), "prompt was: {p}");
        assert!(p.ends_with("Use bullet points."), "prompt was: {p}");
    }

    #[test]
    fn asks_for_first_person_and_never_says_the_speaker_itself() {
        for mode in [Mode::Summary, Mode::Cleanup] {
            let p = system_prompt(mode, "", "");
            assert!(p.contains("first person"), "{mode:?} prompt: {p}");
            // The one "speaker" is the rule forbidding the word.
            assert_eq!(p.matches("speaker").count(), 1, "{mode:?} prompt: {p}");
        }
    }
}
