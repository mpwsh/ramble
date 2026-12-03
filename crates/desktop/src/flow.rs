//! The decisions with the most cases, as pure functions: what a press
//! or a release of the global shortcut does, and what happens when a
//! session ends. `main.rs` carries them out; the tests here pin them.

use std::time::Duration;

use ramble_core::{HotkeyMode, State, StopReason};

/// A hold shorter than this was a slip, not a recording.
pub const SHORT_TAP: Duration = Duration::from_millis(400);

/// What a press of the global shortcut does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    /// What the big button does now: start, pause or resume.
    Record,
    /// End the session.
    Stop,
    /// Hold mode: start or resume, and remember when, so the release
    /// can stop it and a short tap can be told apart.
    HoldStart,
    /// Nothing: busy, or in hold mode already recording.
    Nothing,
}

/// The shortcut went down, in `mode`, with the app in `phase`. A
/// result being written is never interrupted by the shortcut: only the
/// Stop button gives up on it.
pub fn press(mode: HotkeyMode, phase: State) -> Press {
    let busy = matches!(
        phase,
        State::Preparing | State::Finishing | State::Summarizing
    );
    match mode {
        _ if busy => Press::Nothing,
        HotkeyMode::Toggle => Press::Record,
        HotkeyMode::StartStop => match phase {
            State::Idle => Press::Record,
            _ => Press::Stop,
        },
        HotkeyMode::Hold => match phase {
            State::Idle | State::Paused => Press::HoldStart,
            // Already recording (started with the button): the release
            // must not stop what the press didn't start.
            _ => Press::Nothing,
        },
    }
}

/// What letting go of the shortcut does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Release {
    Nothing,
    /// End the session; `short_tap` when the hold was a slip, so the
    /// stop says nothing.
    Stop {
        short_tap: bool,
    },
}

/// The shortcut came up after being held for `held_for` (`None`: the
/// press didn't start anything), with the app in `phase`.
///
/// `start_asked`: the press asked the engine to start and its answer
/// has not arrived yet, so `phase` still reads `Idle`. The release can
/// overtake that answer: X11's shortcuts are polled, and a tap shorter
/// than a poll delivers the press and the release together. Such a
/// release stops the recording like any other; without this it stopped
/// nothing, and the mic stayed open with the key up.
pub fn release(held_for: Option<Duration>, phase: State, start_asked: bool) -> Release {
    let Some(held_for) = held_for else {
        return Release::Nothing;
    };
    let starting = phase == State::Idle && start_asked;
    if !starting && !matches!(phase, State::Preparing | State::Listening | State::Paused) {
        return Release::Nothing;
    }
    Release::Stop {
        short_tap: held_for < SHORT_TAP,
    }
}

/// How a session ended, and what the window holds now.
#[derive(Debug, Clone, Copy)]
pub struct Ended {
    /// Send was pressed during the session.
    pub send_asked: bool,
    /// Settings: send whenever a recording stops.
    pub auto_send: bool,
    pub reason: StopReason,
    /// The session was a hold-mode slip.
    pub short_tap: bool,
    /// The transcript box is empty (or only spaces).
    pub transcript_empty: bool,
    /// Any speech was transcribed in the session.
    pub heard_speech: bool,
}

/// What to do once a session has ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfterStop {
    /// Nothing new was heard: put back the note from before, and say
    /// `say`.
    RestorePrevious { say: Say },
    /// Send the transcript.
    Send,
    /// Leave things as they are.
    Keep,
}

/// What the status line says when a session heard nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Say {
    /// Back to "Ready to record": a slip of the shortcut.
    Ready,
    /// "No speech was heard…": check the mic.
    NoSpeech,
    /// Nothing more: the error already said what happened.
    Nothing,
}

pub fn after_stop(e: Ended) -> AfterStop {
    if e.transcript_empty && !e.heard_speech {
        let say = if e.short_tap {
            Say::Ready
        } else if e.reason == StopReason::Failed {
            Say::Nothing
        } else {
            Say::NoSpeech
        };
        return AfterStop::RestorePrevious { say };
    }
    let send = e.send_asked || (e.auto_send && e.reason != StopReason::Failed);
    if send && !e.transcript_empty {
        AfterStop::Send
    } else {
        AfterStop::Keep
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL_PHASES: [State; 6] = [
        State::Idle,
        State::Preparing,
        State::Listening,
        State::Paused,
        State::Finishing,
        State::Summarizing,
    ];

    #[test]
    fn toggle_does_what_the_big_button_does_unless_busy() {
        for phase in ALL_PHASES {
            let expected = match phase {
                State::Idle | State::Listening | State::Paused => Press::Record,
                _ => Press::Nothing,
            };
            assert_eq!(press(HotkeyMode::Toggle, phase), expected, "in {phase:?}");
        }
    }

    #[test]
    fn start_stop_starts_when_idle_and_stops_a_session() {
        assert_eq!(press(HotkeyMode::StartStop, State::Idle), Press::Record);
        assert_eq!(press(HotkeyMode::StartStop, State::Listening), Press::Stop);
        assert_eq!(press(HotkeyMode::StartStop, State::Paused), Press::Stop);
    }

    #[test]
    fn the_shortcut_never_interrupts_a_result_being_written() {
        for mode in HotkeyMode::ALL {
            assert_eq!(press(mode, State::Summarizing), Press::Nothing, "{mode:?}");
        }
    }

    #[test]
    fn hold_starts_or_resumes_but_leaves_a_button_started_recording_alone() {
        assert_eq!(press(HotkeyMode::Hold, State::Idle), Press::HoldStart);
        assert_eq!(press(HotkeyMode::Hold, State::Paused), Press::HoldStart);
        assert_eq!(press(HotkeyMode::Hold, State::Listening), Press::Nothing);
    }

    #[test]
    fn letting_go_after_a_real_hold_stops_and_after_a_slip_stops_quietly() {
        let long = Some(Duration::from_secs(2));
        let slip = Some(Duration::from_millis(100));
        assert_eq!(
            release(long, State::Listening, false),
            Release::Stop { short_tap: false }
        );
        assert_eq!(
            release(slip, State::Preparing, false),
            Release::Stop { short_tap: true }
        );
    }

    #[test]
    fn letting_go_stops_nothing_the_press_did_not_start() {
        assert_eq!(release(None, State::Listening, false), Release::Nothing);
        assert_eq!(
            release(Some(Duration::from_secs(2)), State::Summarizing, false),
            Release::Nothing
        );
        assert_eq!(
            release(Some(Duration::from_secs(2)), State::Idle, false),
            Release::Nothing
        );
    }

    #[test]
    fn letting_go_before_the_engine_has_answered_still_stops_the_recording() {
        // Press and release arrive together (a tap shorter than X11's
        // poll): the engine has been asked to start, the window still
        // says Idle.
        assert_eq!(
            release(Some(Duration::ZERO), State::Idle, true),
            Release::Stop { short_tap: true }
        );
        // Asked, and the press was not this hold's: nothing to stop.
        assert_eq!(release(None, State::Idle, true), Release::Nothing);
    }

    fn ended() -> Ended {
        Ended {
            send_asked: false,
            auto_send: true,
            reason: StopReason::Asked,
            short_tap: false,
            transcript_empty: false,
            heard_speech: true,
        }
    }

    #[test]
    fn a_session_with_words_is_sent_when_sending_is_automatic() {
        assert_eq!(after_stop(ended()), AfterStop::Send);
        assert_eq!(
            after_stop(Ended {
                reason: StopReason::Silence,
                ..ended()
            }),
            AfterStop::Send
        );
    }

    #[test]
    fn a_failed_session_is_sent_only_when_send_was_pressed() {
        let failed = Ended {
            reason: StopReason::Failed,
            ..ended()
        };
        assert_eq!(after_stop(failed), AfterStop::Keep);
        assert_eq!(
            after_stop(Ended {
                send_asked: true,
                ..failed
            }),
            AfterStop::Send
        );
    }

    #[test]
    fn without_automatic_sending_a_session_is_kept() {
        assert_eq!(
            after_stop(Ended {
                auto_send: false,
                ..ended()
            }),
            AfterStop::Keep
        );
    }

    #[test]
    fn a_session_that_heard_nothing_brings_the_last_note_back() {
        let nothing = Ended {
            transcript_empty: true,
            heard_speech: false,
            ..ended()
        };
        assert_eq!(
            after_stop(nothing),
            AfterStop::RestorePrevious { say: Say::NoSpeech }
        );
        assert_eq!(
            after_stop(Ended {
                short_tap: true,
                ..nothing
            }),
            AfterStop::RestorePrevious { say: Say::Ready },
            "a slip says nothing about the mic"
        );
        assert_eq!(
            after_stop(Ended {
                reason: StopReason::Failed,
                ..nothing
            }),
            AfterStop::RestorePrevious { say: Say::Nothing },
            "the mic's own error already said what happened"
        );
    }

    #[test]
    fn words_deleted_while_paused_are_not_sent() {
        // Speech was heard, but the person cleared the box: no note to
        // bring back, and nothing to send.
        assert_eq!(
            after_stop(Ended {
                transcript_empty: true,
                ..ended()
            }),
            AfterStop::Keep
        );
    }
}
