//! The instructions the model gets: the fixed part every prompt needs
//! (write it as me, fix misheard terms), the vocabulary, the language,
//! and the prompt picked on the record page.

/// The system prompt: `task` is the picked prompt's text, `vocabulary`
/// the words to spell exactly, `translate_to` the language to write in
/// (empty: the one spoken).
pub fn system_prompt(task: &str, translate_to: &str, vocabulary: &str) -> String {
    let language = match translate_to.trim() {
        "" => "Write in the language I used; if I mixed languages, use the one \
               I used most."
            .to_owned(),
        lang => format!("Write it in {lang}, translating as needed."),
    };
    let terms = match vocabulary.trim() {
        "" => String::new(),
        words => format!(
            " These are words I use; when something sounds like one of them, \
             write it exactly like this: {words}."
        ),
    };
    let mut prompt = format!(
        "I dictate my thoughts out loud and you write them down for me. \
         The message is my own speech, run through speech recognition. \
         {language}\n\n\
         Write it as me, in the first person (\"I\", or \"we\" when I say \
         we), as if I had written it myself. Never refer to \"the speaker\", \
         \"the user\" or \"they\" for me, and never mention dictation, a \
         recording, a transcript or speech recognition.\n\n\
         Speech recognition mishears words, above all technical terms and \
         product names, and may mix Spanish and English. Work out from the \
         context what I meant and write the correct term (for example \
         \"cube or net ease\" is Kubernetes). Fix these silently.{terms} Do \
         not add anything I did not say.\n\n\
         Reply with the text only: no title, no preamble, no closing remark."
    );
    let task = task.trim();
    if !task.is_empty() {
        prompt.push_str("\n\nWhat I want:\n");
        prompt.push_str(task);
    }
    prompt
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Prompt;

    #[test]
    fn keeps_the_spoken_language_when_no_translation_is_asked() {
        let p = system_prompt("Summarize it.", "", "");
        assert!(p.contains("the language I used"), "prompt was: {p}");
    }

    #[test]
    fn translates_and_ends_with_the_task() {
        let p = system_prompt("Use bullet points.", "Spanish", "");
        assert!(p.contains("Write it in Spanish"), "prompt was: {p}");
        assert!(
            p.ends_with("What I want:\nUse bullet points."),
            "prompt was: {p}"
        );
    }

    #[test]
    fn names_the_vocabulary_only_when_there_is_some() {
        let p = system_prompt("x", "", "LiteLLM, Kubernetes");
        assert!(
            p.contains("exactly like this: LiteLLM, Kubernetes."),
            "prompt was: {p}"
        );
        let p = system_prompt("x", "", "  ");
        assert!(!p.contains("exactly like this"), "prompt was: {p}");
    }

    #[test]
    fn asks_for_first_person_and_never_says_the_speaker_itself() {
        for prompt in Prompt::builtins() {
            let p = system_prompt(&prompt.text, "", "");
            assert!(p.contains("first person"), "{}: {p}", prompt.name);
            // The one "speaker" is the rule forbidding the word.
            assert_eq!(p.matches("speaker").count(), 1, "{}: {p}", prompt.name);
        }
    }
}
