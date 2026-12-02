//! Ramble for the desktop: a window with the record page and settings,
//! a tray icon, and a global shortcut. The work happens in
//! `ramble_core::Engine`; this file moves its events onto the window and
//! the window's buttons into it.
//!
//! Everything here runs on the Slint event loop (the main thread). The
//! engine's events arrive through `slint::invoke_from_event_loop`.

// No console window behind the app in release builds on Windows.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

slint::include_modules!();

mod instance;
mod shortcut;
mod titlebar;
mod update;

use std::cell::RefCell;
use std::mem;
use std::str::FromStr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use ramble_core::config::LANGUAGES;
use ramble_core::{
    Config, Engine, Event, HotkeyMode, Prompt, Provider, State, StopReason, Theme, capture, llm,
    models,
};
use slint::{ComponentHandle, Model, ModelRc, SharedString, StandardListViewItem, VecModel};

fn main() {
    // Before the logger: a second copy exits without touching the
    // running one's log.
    let claim = instance::claim(|| {
        let _ = slint::invoke_from_event_loop(|| with_app(|app| app.show_window()));
    });
    if let instance::Claim::AlreadyRunning = claim {
        return;
    }

    env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("info,ort=warn,transcribe_rs=warn"),
    )
    .target(env_logger::Target::Pipe(Box::new(LogSink::open())))
    .init();

    // Before the first window exists: the title bar is set at creation.
    let frame = titlebar::setup();
    let ui = MainWindow::new().expect("create the window");
    ui.set_custom_titlebar(frame != titlebar::Frame::System);
    ui.set_own_controls(frame == titlebar::Frame::Own);
    let cfg = Config::load();

    let sink: ramble_core::Sink = Arc::new(|event: Event| {
        let _ = slint::invoke_from_event_loop(move || with_app(|app| app.on_event(event)));
    });
    let app = App {
        ui: ui.clone_strong(),
        tray: None,
        engine: Engine::new(sink),
        draft: cfg.clone(),
        cfg,
        phase: State::Idle,
        devices: Vec::new(),
        languages: Vec::new(),
        clipboard: None,
        hotkeys: None,
        hotkey: None,
        recorded: Duration::ZERO,
        listening_since: None,
        send_after_stop: false,
        hotkey_down: false,
        held_since: None,
        short_tap: false,
        previous_note: None,
        quiet_secs: 0,
        stop_after_secs: 0,
        clock: slint::Timer::default(),
        picker: Vec::new(),
        tokens_total: 0,
        local_models: None,
        local_check_running: false,
        local_timer: slint::Timer::default(),
        update: None,
        update_timer: slint::Timer::default(),
        status_later: slint::Timer::default(),
    };
    APP.with(|slot| *slot.borrow_mut() = Some(app));

    with_app(App::init_window);

    ui.on_record_clicked(|| with_app(App::record_action));
    ui.on_stop_clicked(|| with_app(App::stop));
    ui.on_send_clicked(|| with_app(App::send));
    ui.on_copy_result(|| {
        with_app(|app| {
            if app.copy_result() {
                app.set_status("Copied");
            }
        });
    });
    ui.on_update_clicked(|| with_app(App::start_update));
    ui.on_update_dismissed(|| with_app(App::dismiss_update));
    ui.on_open_releases_page(|| {
        if let Err(e) = open::that(update::RELEASES_PAGE) {
            log::warn!("opening {}: {e}", update::RELEASES_PAGE);
        }
    });
    ui.on_copy_transcript(|| {
        with_app(|app| {
            let text = app.ui.get_transcript().to_string();
            if app.copy_text(text) {
                app.set_status("Transcript copied");
            }
        });
    });
    ui.on_model_picked(|i| with_app(move |app| app.model_picked(i)));
    ui.on_open_model_settings(|| {
        with_app(|app| {
            app.ui.set_settings_tab(3);
            app.ui.set_settings_open(true);
            app.read_settings_page();
            app.refresh_devices();
            app.show_speech_model();
        });
    });
    ui.on_edit_prompt(|| with_app(App::edit_prompt));
    ui.on_prompt_edit_selected(|i| with_app(move |app| app.show_prompt_editor(i)));
    ui.on_prompt_edited(|| with_app(App::prompt_edited));
    ui.on_prompt_add(|| with_app(App::prompt_add));
    ui.on_prompt_delete(|| with_app(App::prompt_delete));
    ui.on_prompts_restore(|| with_app(App::prompts_restore));
    ui.on_quick_options_changed(|| with_app(App::quick_options_changed));
    ui.on_provider_switched(|i| with_app(move |app| app.provider_switched(i)));
    ui.on_fetch_models(|| with_app(App::fetch_models));
    ui.on_settings_opened(|| {
        with_app(|app| {
            app.read_settings_page();
            app.refresh_devices();
            app.show_speech_model();
        });
    });
    ui.on_drag_window(|| with_app(|app| titlebar::drag(app.ui.window())));
    ui.on_zoom_window(|| with_app(|app| titlebar::zoom(app.ui.window())));
    ui.on_minimize_window(|| with_app(|app| titlebar::minimize(app.ui.window())));
    ui.on_close_window(|| with_app(|app| titlebar::close(app.ui.window())));
    ui.on_resize_window(|edge| with_app(move |app| titlebar::resize(app.ui.window(), &edge)));
    ui.on_save_settings(|| with_app(App::save_settings));
    ui.on_revert_settings(|| with_app(App::revert_settings));
    ui.on_shortcut_capture_started(|| with_app(App::suspend_hotkey));
    ui.on_theme_changed(|index| {
        with_app(move |app| {
            let theme = usize::try_from(index)
                .ok()
                .and_then(|i| Theme::ALL.get(i).copied())
                .unwrap_or_default();
            titlebar::set_theme(app.ui.window(), theme);
        });
    });
    ui.on_shortcut_capture_cancelled(|| with_app(App::register_hotkey));
    ui.on_shortcut_key(|text, ctrl, alt, shift, meta| {
        let mods = shortcut::Mods {
            ctrl,
            alt,
            shift,
            meta,
        };
        with_app_ret(|app| app.shortcut_key(&text, mods)).unwrap_or(true)
    });
    ui.on_download_models(|| {
        with_app(|app| {
            if app.phase == State::Idle {
                app.ui.set_speech_model_error("".into());
                app.engine.download_models();
            }
        });
    });
    ui.on_delete_models(|| {
        with_app(|app| {
            if app.phase == State::Idle {
                app.ui.set_speech_model_error("".into());
                app.engine.delete_models();
            }
        });
    });
    ui.on_open_key_page(|| {
        with_app(|app| {
            let url = app.draft.provider.key_url();
            if let Err(e) = open::that(url) {
                log::warn!("opening {url}: {e}");
            }
        });
    });
    ui.on_open_models_folder(|| {
        let dir = models::models_dir();
        let _ = std::fs::create_dir_all(&dir);
        if let Err(e) = open::that(&dir) {
            log::warn!("opening {}: {e}", dir.display());
            let text = format!("Could not open the folder. It is at {}", dir.display());
            with_app(move |app| app.note_error(&text));
        }
    });
    // Without a tray (until it exists, or if it never does), closing
    // the window quits.
    ui.window().on_close_requested(|| {
        let _ = slint::quit_event_loop();
        slint::CloseRequestResponse::HideWindow
    });

    let start_hidden = with_app_ret(|app| app.cfg.start_in_tray).unwrap_or(false);
    if !start_hidden {
        ui.show().expect("show the window");
    }

    // Updates: once per start, never again while it runs. What an
    // earlier update left behind goes first.
    update::clean_up();
    if std::env::var_os("RAMBLE_NO_UPDATE_CHECK").is_none() {
        std::thread::spawn(|| match update::check() {
            Ok(Some(release)) => {
                let _ = slint::invoke_from_event_loop(move || {
                    with_app(|app| app.offer_update(release));
                });
            }
            Ok(None) => log::info!("Ramble {} is the latest", update::CURRENT),
            Err(e) => log::warn!("update check: {e}"),
        });
    }

    // Tray and shortcut are made inside the running loop: macOS wants
    // its application loop live before status items appear.
    slint::Timer::single_shot(Duration::from_millis(1), move || {
        with_app(|app| {
            app.setup_tray();
            app.setup_hotkeys();
            if app.tray.is_none() && !app.ui.window().is_visible() {
                // No tray to come back from: never start hidden.
                let _ = app.ui.show();
            }
        });
    });

    slint::run_event_loop_until_quit().expect("event loop");
    APP.with(|slot| drop(slot.borrow_mut().take()));
}

// ── Shared state ───────────────────────────────────────────────────────

/// The status line at rest.
const IDLE: &str = "Ready to record";

/// How long a passing status waits before it shows (`set_status_soon`).
const STATUS_DELAY: Duration = Duration::from_millis(300);
/// The status line while the speech model loads at startup.
const LOADING: &str = "Loading the speech model…";
/// A hold shorter than this was a slip, not a recording.
const SHORT_TAP: Duration = Duration::from_millis(400);

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Runs `f` on the app. If the app is already borrowed (a callback fired
/// from inside another), `f` runs right after, from the event loop.
fn with_app(f: impl FnOnce(&mut App) + 'static) {
    let deferred = APP.with(|slot| match slot.try_borrow_mut() {
        Ok(mut app) => {
            if let Some(app) = app.as_mut() {
                f(app);
            }
            None
        }
        Err(_) => Some(f),
    });
    if let Some(f) = deferred {
        slint::Timer::single_shot(Duration::ZERO, move || with_app(f));
    }
}

fn with_app_ret<T>(f: impl FnOnce(&mut App) -> T) -> Option<T> {
    APP.with(|slot| slot.try_borrow_mut().ok()?.as_mut().map(f))
}

struct App {
    ui: MainWindow,
    tray: Option<RambleTray>,
    engine: Engine,
    /// The saved settings, which a recording uses.
    cfg: Config,
    /// The settings page's edits, until Save.
    draft: Config,
    phase: State,
    /// Input devices as listed on the settings page (after "System default").
    devices: Vec<String>,
    /// Languages as listed on the record page (after "Same as spoken").
    languages: Vec<String>,
    /// Kept open: on Linux the copied text lives only as long as this.
    clipboard: Option<arboard::Clipboard>,
    hotkeys: Option<GlobalHotKeyManager>,
    hotkey: Option<HotKey>,
    /// Time recorded in this session before the current stretch.
    recorded: Duration,
    /// When the current stretch of listening began.
    listening_since: Option<Instant>,
    /// Send was pressed during a session: send once it has stopped.
    send_after_stop: bool,
    /// The shortcut is held: the OS may repeat the press, and that must
    /// not count as a new one.
    hotkey_down: bool,
    /// Hold mode: when the press that started (or resumed) recording
    /// came, so the release can stop it and a short tap can be told apart.
    held_since: Option<Instant>,
    /// The session was a tap too short to mean anything: say nothing.
    short_tap: bool,
    /// The transcript and result from before this session, put back if
    /// the session hears nothing: an accidental start loses no note.
    previous_note: Option<(SharedString, SharedString)>,
    /// Seconds without speech so far.
    quiet_secs: u32,
    /// The silence timeout of the current recording.
    stop_after_secs: u32,
    /// Ticks the duration and countdown during a session.
    clock: slint::Timer,
    /// What the model picker under the result lists, in its order.
    picker: Vec<(Provider, String)>,
    /// Tokens in and out of every result since Ramble started. Not
    /// saved: it starts at zero each time.
    tokens_total: u64,
    /// The local server's models when it last answered; `None` when it
    /// did not (or has not been asked yet).
    local_models: Option<Vec<String>>,
    /// A look at the local server is under way: don't start another.
    local_check_running: bool,
    /// Looks at the local server now and then, so it shows up in the
    /// picker once it is started.
    local_timer: slint::Timer,
    /// A newer release found at start, until it is taken or dismissed.
    update: Option<update::Release>,
    /// Shows the update's download progress.
    update_timer: slint::Timer,
    /// Holds back a passing status ("Starting…") for a moment, so a quick
    /// start or pause doesn't flash it.
    status_later: slint::Timer,
}

/// How often the local server is looked for. A refused connection to
/// localhost costs nothing.
const LOCAL_CHECK_EVERY: Duration = Duration::from_secs(30);

/// The provider's name in the model picker: short, the model follows.
fn short_label(provider: Provider) -> &'static str {
    match provider {
        Provider::Anthropic => "Anthropic",
        Provider::Google => "Google",
        Provider::OpenAi => "OpenAI",
        Provider::DeepSeek => "DeepSeek",
        Provider::Local => "Local",
    }
}

/// `1234` → `"1,234"`.
fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn strings(items: impl IntoIterator<Item = String>) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(
        items
            .into_iter()
            .map(SharedString::from)
            .collect::<Vec<_>>(),
    ))
}

fn mmss(secs: u32) -> String {
    format!("{}:{:02}", secs / 60, secs % 60)
}

impl App {
    fn init_window(&mut self) {
        let ui = &self.ui;
        ui.set_provider_labels(strings(Provider::ALL.iter().map(|p| p.label().to_owned())));
        self.languages = LANGUAGES.iter().map(|&l| l.to_owned()).collect();
        let saved = self.cfg.translate_to.trim().to_owned();
        if !saved.is_empty()
            && !self
                .languages
                .iter()
                .any(|l| l.eq_ignore_ascii_case(&saved))
        {
            self.languages.push(saved);
        }
        ui.set_language_labels(strings(
            std::iter::once("Same as spoken".to_owned()).chain(self.languages.iter().cloned()),
        ));
        self.show_quick_options();
        self.refresh_picker();
        self.check_local();
        self.local_timer
            .start(slint::TimerMode::Repeated, LOCAL_CHECK_EVERY, || {
                with_app(App::check_local);
            });
        self.refresh_devices();
        self.show_mic();
        self.fill_settings_page();
        self.set_phase(State::Idle);
        if models::parakeet_ready() {
            // Loads in the background; the first recording starts at once.
            self.set_status(LOADING);
            self.engine.preload();
        } else {
            self.set_status(IDLE);
        }
    }

    // ── Record page ──

    fn show_quick_options(&self) {
        self.ui
            .set_prompt_labels(strings(self.cfg.prompts.iter().map(|p| p.name.clone())));
        let picked = self
            .cfg
            .prompts
            .iter()
            .position(|p| p.name == self.cfg.prompt)
            .unwrap_or(0);
        self.ui.set_prompt_index(picked as i32);
        let lang = self.cfg.translate_to.trim();
        let index = if lang.is_empty() {
            0
        } else {
            self.languages
                .iter()
                .position(|l| l.eq_ignore_ascii_case(lang))
                .map_or(0, |i| i + 1)
        };
        self.ui.set_language_index(index as i32);
    }

    /// Prompt and language, as picked on the record page: saved at
    /// once, since they are not part of the settings page's Save.
    fn quick_options_changed(&mut self) {
        let picked = usize::try_from(self.ui.get_prompt_index()).unwrap_or(0);
        if let Some(prompt) = self.cfg.prompts.get(picked) {
            self.cfg.prompt.clone_from(&prompt.name);
        }
        let lang = usize::try_from(self.ui.get_language_index()).unwrap_or(0);
        self.cfg.translate_to = lang
            .checked_sub(1)
            .and_then(|i| self.languages.get(i).cloned())
            .unwrap_or_default();
        self.draft.prompt.clone_from(&self.cfg.prompt);
        self.draft.translate_to.clone_from(&self.cfg.translate_to);
        if let Err(e) = self.cfg.save() {
            log::warn!("saving settings: {e}");
        }
    }

    /// The big button, the shortcut and the tray's first item: start a
    /// new session, pause it, or resume it.
    fn record_action(&mut self) {
        match self.phase {
            State::Idle => {
                // A new session is a new note; the old one is kept until
                // the new one has words in it.
                self.previous_note = Some((self.ui.get_transcript(), self.ui.get_result()));
                self.ui.set_transcript("".into());
                self.ui.set_result("".into());
                self.ui.set_usage("".into());
                self.recorded = Duration::ZERO;
                self.send_after_stop = false;
                self.set_status_soon("Starting…");
                self.engine.start(self.cfg.clone());
            }
            State::Listening => self.engine.pause(),
            State::Paused => self.engine.resume(),
            State::Preparing | State::Finishing | State::Summarizing => {}
        }
    }

    /// Ends the session. Nothing is sent.
    fn stop(&mut self) {
        if matches!(self.phase, State::Listening | State::Paused) {
            self.engine.stop();
        }
    }

    /// Sends the transcript, as it stands in the window, to the LLM.
    /// During a session, stops it first and sends once the last words
    /// are in.
    fn send(&mut self) {
        match self.phase {
            State::Idle => self.summarize(),
            // Paused: the session ends, then what it heard is sent.
            State::Paused => {
                self.send_after_stop = true;
                self.engine.stop();
            }
            // Not while the mic is open: pause or stop first. (The button
            // is off then too; this covers any other way in.)
            State::Listening | State::Preparing | State::Finishing | State::Summarizing => {}
        }
    }

    fn summarize(&mut self) {
        let transcript = self.ui.get_transcript().to_string();
        if transcript.trim().is_empty() {
            return;
        }
        self.ui.set_result("".into());
        self.ui.set_usage("".into());
        self.engine.summarize(self.cfg.clone(), transcript);
    }

    fn copy_result(&mut self) -> bool {
        let text = self.ui.get_result().to_string();
        self.copy_text(text)
    }

    /// Puts `text` on the clipboard; false (and says so) when it can't.
    fn copy_text(&mut self, text: String) -> bool {
        if text.is_empty() {
            return false;
        }
        if self.clipboard.is_none() {
            match arboard::Clipboard::new() {
                Ok(c) => self.clipboard = Some(c),
                Err(e) => {
                    log::warn!("clipboard: {e}");
                    self.show_error("Could not copy. Select the text and copy it yourself.");
                    return false;
                }
            }
        }
        match self.clipboard.as_mut().map(|c| c.set_text(text)) {
            Some(Ok(())) => true,
            Some(Err(e)) => {
                log::warn!("clipboard: {e}");
                self.show_error("Could not copy. Select the text and copy it yourself.");
                false
            }
            None => false,
        }
    }

    fn set_status(&self, text: &str) {
        self.status_later.stop();
        self.ui.set_status(text.into());
        self.ui.set_status_is_error(false);
    }

    /// A status for something under way ("Starting…", "Transcribing the
    /// last words…"): shown only if it is still the news after a moment.
    /// Starting and pausing are often quicker than that, and the line
    /// would flash.
    fn set_status_soon(&self, text: &str) {
        let ui = self.ui.as_weak();
        let text = SharedString::from(text);
        self.status_later
            .start(slint::TimerMode::SingleShot, STATUS_DELAY, move || {
                if let Some(ui) = ui.upgrade() {
                    ui.set_status(text.clone());
                    ui.set_status_is_error(false);
                }
            });
    }

    fn show_error(&self, text: &str) {
        self.status_later.stop();
        self.ui.set_status(text.into());
        self.ui.set_status_is_error(true);
    }

    /// The mic the next recording uses, for the indicator: the one picked
    /// in Settings, or what "System default" is right now.
    fn show_mic(&self) {
        let name = if self.cfg.input_device.is_empty() {
            capture::default_input_name().unwrap_or_else(|| "System default".into())
        } else {
            self.cfg.input_device.clone()
        };
        self.ui.set_mic_name(name.into());
    }

    fn set_phase(&mut self, state: State) {
        // Bank the stretch that just ended: pauses don't count.
        if let Some(since) = self.listening_since.take() {
            self.recorded += since.elapsed();
        }
        self.phase = state;
        // The news line changes in the same frame as the state, never a
        // frame after it (the engine's own line arrives as a second
        // event, and "Listening" would sit beside "Mic off" meanwhile).
        match state {
            State::Listening => self.set_status("Listening"),
            State::Finishing => self.set_status("Finishing…"),
            State::Paused => self.set_status("Paused"),
            State::Idle | State::Preparing | State::Summarizing => {}
        }
        self.ui.set_phase(match state {
            State::Idle => Phase::Idle,
            State::Preparing => Phase::Preparing,
            State::Listening => Phase::Listening,
            State::Paused => Phase::Paused,
            State::Finishing => Phase::Finishing,
            State::Summarizing => Phase::Summarizing,
        });
        let busy = matches!(
            state,
            State::Preparing | State::Finishing | State::Summarizing
        );
        if let Some(tray) = &self.tray {
            tray.set_recording(state == State::Listening);
            tray.set_busy(busy);
            tray.set_in_session(matches!(state, State::Listening | State::Paused));
        }
        match state {
            State::Listening => {
                self.listening_since = Some(Instant::now());
                self.quiet_secs = 0;
                self.stop_after_secs = self.cfg.silence_stop_secs;
                self.update_timing();
                self.clock.start(
                    slint::TimerMode::Repeated,
                    Duration::from_millis(250),
                    || with_app(App::update_timing),
                );
            }
            State::Paused => {
                self.clock.stop();
                self.update_timing();
                self.ui.set_level(0.0);
            }
            _ => {
                self.clock.stop();
                self.ui.set_level(0.0);
            }
        }
    }

    /// The two lines under the meter: time recorded (pauses left out),
    /// and how long until the silence timeout stops the session.
    fn update_timing(&mut self) {
        let live = self.listening_since.map_or(Duration::ZERO, |s| s.elapsed());
        self.ui
            .set_duration(mmss((self.recorded + live).as_secs() as u32).into());
        // After the time, on the same line: "00:42 · stops in 0:08
        // without speech".
        let countdown = if self.phase == State::Paused {
            "paused".to_owned()
        } else {
            let left = self.stop_after_secs.saturating_sub(self.quiet_secs);
            format!("stops in {} without speech", mmss(left))
        };
        self.ui.set_countdown(countdown.into());
    }

    fn on_event(&mut self, event: Event) {
        match event {
            Event::State(s) => self.set_phase(s),
            // Starting is often quicker than the eye: its steps wait.
            Event::Status(s) if self.phase == State::Preparing && s.ends_with('…') => {
                self.set_status_soon(&s);
            }
            Event::Status(s) => self.set_status(&s),
            Event::Mic(name) => self.ui.set_mic_name(name.into()),
            Event::Level(l) => self.ui.set_level(l),
            Event::Quiet { secs, stop_at } => {
                self.quiet_secs = secs;
                self.stop_after_secs = stop_at;
                self.update_timing();
            }
            Event::Text(t) => {
                let mut all = self.ui.get_transcript().to_string();
                if !all.is_empty() {
                    all.push(' ');
                }
                all.push_str(&t);
                self.ui.set_transcript(all.into());
            }
            Event::Stopped {
                reason,
                heard_speech,
            } => {
                let send = mem::take(&mut self.send_after_stop)
                    || (self.cfg.auto_send && reason != StopReason::Failed);
                let short_tap = mem::take(&mut self.short_tap);
                let previous = self.previous_note.take();
                let empty = self.ui.get_transcript().trim().is_empty();
                if empty && !heard_speech {
                    // Nothing new: the note from before comes back.
                    if let Some((transcript, result)) = previous {
                        self.ui.set_transcript(transcript);
                        self.ui.set_result(result);
                    }
                    if short_tap {
                        self.set_status(IDLE);
                    } else if reason != StopReason::Failed {
                        self.show_error(
                            "No speech was heard. Check the microphone in Settings, then record again.",
                        );
                    }
                } else if send && !empty {
                    self.summarize();
                }
            }
            Event::Result { text, usage } => {
                self.ui.set_result(text.into());
                self.ui.set_usage(
                    usage
                        .map(|u| format!("{} in · {} out", grouped(u.input), grouped(u.output)))
                        .unwrap_or_default()
                        .into(),
                );
                if let Some(u) = usage {
                    self.tokens_total += u.input + u.output;
                    self.ui.set_total_usage(
                        format!("Total: {} tokens", grouped(self.tokens_total)).into(),
                    );
                }
                if let Some(tray) = &self.tray {
                    tray.set_has_result(true);
                }
                if self.cfg.auto_copy && self.copy_result() {
                    let status = format!("{} · copied", self.ui.get_status());
                    self.set_status(&status);
                }
            }
            Event::ModelProgress(p) => self.ui.set_speech_model_status(p.into()),
            Event::ModelsChanged => self.show_speech_model(),
            Event::ModelReady => {
                if self.phase == State::Idle && self.ui.get_status() == LOADING {
                    self.set_status(IDLE);
                }
            }
            Event::ModelError(e) => self.ui.set_speech_model_error(e.into()),
            Event::Error(e) => {
                log::warn!("{e}");
                self.show_error(&e);
                // Started from the tray or the shortcut: say it where
                // it can be seen.
                if !self.ui.window().is_visible() {
                    let _ = self.ui.show();
                }
            }
        }
    }

    /// A newer release: offer it in the bar.
    fn offer_update(&mut self, release: update::Release) {
        log::info!("Ramble {} is available", release.version);
        self.ui.set_update_text(
            format!(
                "Ramble {} is available. You have {}.",
                release.version,
                update::CURRENT
            )
            .into(),
        );
        self.ui.set_update_offered(true);
        self.ui.set_update_failed(false);
        self.update = Some(release);
    }

    /// "Update and restart": download, check, install, restart. The
    /// work runs off the window's thread; the bar shows how far it got.
    fn start_update(&mut self) {
        if self.phase != State::Idle {
            return;
        }
        let Some(release) = self.update.clone() else {
            return;
        };
        self.ui.set_update_offered(false);
        self.ui.set_update_failed(false);
        let progress = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let shown = progress.clone();
        let version = release.version.clone();
        self.ui
            .set_update_text(format!("Downloading Ramble {version}…").into());
        let ui = self.ui.as_weak();
        self.update_timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(200),
            move || {
                let done = f32::from_bits(shown.load(std::sync::atomic::Ordering::Relaxed));
                if let Some(ui) = ui.upgrade() {
                    ui.set_update_text(
                        format!("Downloading Ramble {version}… {:.0}%", done * 100.0).into(),
                    );
                }
            },
        );
        std::thread::spawn(move || {
            let result = update::download(&release, &progress).and_then(|archive| {
                let _ = slint::invoke_from_event_loop(|| {
                    with_app(|app| {
                        app.update_timer.stop();
                        app.ui.set_update_text("Installing…".into());
                    });
                });
                update::install(&archive)
            });
            let _ = slint::invoke_from_event_loop(move || {
                with_app(|app| {
                    app.update_timer.stop();
                    let failed = match result {
                        Ok(exe) => update::relaunch(&exe).err(),
                        Err(e) => Some(e),
                    };
                    if let Some(e) = failed {
                        log::warn!("update: {e}");
                        app.ui
                            .set_update_text(format!("Couldn't update: {e}.").into());
                        app.ui.set_update_failed(true);
                    }
                });
            });
        });
    }

    /// "Not now": the bar goes until the next start.
    fn dismiss_update(&mut self) {
        self.update = None;
        self.ui.set_update_text("".into());
        self.ui.set_update_offered(false);
        self.ui.set_update_failed(false);
    }

    fn show_window(&self) {
        use slint::winit_030::WinitWindowAccessor;
        let _ = self.ui.show();
        // Bring it forward if it was minimized or behind other windows.
        self.ui.window().set_minimized(false);
        self.ui.window().with_winit_window(|w| w.focus_window());
    }

    // ── Settings page ──

    /// The speech model section: is it on disk, and how big.
    fn show_speech_model(&self) {
        let ready = models::parakeet_ready();
        self.ui
            .set_speech_model_name(models::SPEECH_MODEL_NAME.into());
        self.ui.set_speech_model_ready(ready);
        let mb = models::disk_usage() / 1_048_576;
        self.ui.set_speech_model_status(
            if ready {
                format!("Downloaded · {mb} MB")
            } else {
                "Not downloaded. It downloads on your first recording, or now: about 670 MB"
                    .to_owned()
            }
            .into(),
        );
    }

    fn refresh_devices(&mut self) {
        let mut devices = capture::input_device_names();
        let wanted = self.draft.input_device.clone();
        if !wanted.is_empty() && !devices.contains(&wanted) {
            // Keep the saved choice listed while it is unplugged.
            devices.push(wanted.clone());
        }
        let index = if wanted.is_empty() {
            0
        } else {
            devices
                .iter()
                .position(|d| *d == wanted)
                .map_or(0, |i| i + 1)
        };
        self.ui.set_device_labels(strings(
            std::iter::once("System default".to_owned()).chain(devices.iter().cloned()),
        ));
        self.ui.set_device_index(index as i32);
        self.devices = devices;
    }

    fn fill_settings_page(&mut self) {
        let ui = &self.ui;
        let d = &self.draft;
        let provider = Provider::ALL
            .iter()
            .position(|&p| p == d.provider)
            .unwrap_or(0);
        ui.set_provider_index(provider as i32);
        self.show_provider_fields();
        ui.set_silence_secs(d.silence_stop_secs as i32);
        ui.set_hotkey(d.hotkey.clone().into());
        ui.set_hotkey_display(shortcut::display(&d.hotkey).into());
        ui.set_hotkey_mode_index(
            HotkeyMode::ALL
                .iter()
                .position(|&m| m == d.hotkey_mode)
                .unwrap_or(0) as i32,
        );
        ui.set_auto_send(d.auto_send);
        ui.set_theme_index(Theme::ALL.iter().position(|&t| t == d.theme).unwrap_or(0) as i32);
        ui.set_vocabulary(d.vocabulary.clone().into());
        ui.set_auto_copy(d.auto_copy);
        ui.set_start_in_tray(d.start_in_tray);
        self.show_speech_model();
        self.refresh_devices();
        let picked = self
            .draft
            .prompts
            .iter()
            .position(|p| p.name == self.draft.prompt)
            .unwrap_or(0);
        self.show_prompt_list();
        self.show_prompt_editor(picked as i32);
    }

    fn show_provider_fields(&self) {
        let p = self.draft.provider;
        let s = self.draft.provider_settings(p);
        self.ui.set_api_key(s.api_key.clone().into());
        self.ui.set_api_key_placeholder(
            if std::env::var(p.key_env()).is_ok_and(|k| !k.trim().is_empty()) {
                format!("Using {} from the environment", p.key_env())
            } else {
                match p {
                    Provider::Anthropic => "sk-ant-…",
                    Provider::Google => "AIza…",
                    Provider::OpenAi | Provider::DeepSeek => "sk-…",
                    Provider::Local => "",
                }
                .to_owned()
            }
            .into(),
        );
        let site = p.key_url().trim_start_matches("https://");
        let site = site.split('/').next().unwrap_or(site);
        self.ui.set_key_link(
            if p == Provider::Local {
                format!("Get Ollama at {site}")
            } else {
                format!("Get a key at {site}")
            }
            .into(),
        );
        self.ui.set_local_server(p == Provider::Local);
        self.ui.set_server_url(self.draft.base_url(p).into());
        self.ui.set_model(s.model.clone().into());
        self.ui.set_model_choices(strings(Vec::new()));
    }

    /// Copies the page's fields into the draft.
    fn read_settings_page(&mut self) {
        let ui = &self.ui;
        let p = self.draft.provider;
        let s = self.draft.provider_settings_mut(p);
        s.api_key = ui.get_api_key().trim().to_owned();
        s.model = ui.get_model().trim().to_owned();
        if p == Provider::Local {
            s.base_url = ui.get_server_url().trim().to_owned();
        }
        let d = &mut self.draft;
        d.silence_stop_secs = u32::try_from(ui.get_silence_secs())
            .unwrap_or(10)
            .clamp(10, 1800);
        d.hotkey = ui.get_hotkey().trim().to_owned();
        d.hotkey_mode = usize::try_from(ui.get_hotkey_mode_index())
            .ok()
            .and_then(|i| HotkeyMode::ALL.get(i).copied())
            .unwrap_or_default();
        d.auto_send = ui.get_auto_send();
        d.theme = usize::try_from(ui.get_theme_index())
            .ok()
            .and_then(|i| Theme::ALL.get(i).copied())
            .unwrap_or_default();
        d.vocabulary = ui.get_vocabulary().trim().to_owned();
        d.auto_copy = ui.get_auto_copy();
        d.start_in_tray = ui.get_start_in_tray();
        let device = usize::try_from(ui.get_device_index()).unwrap_or(0);
        d.input_device = device
            .checked_sub(1)
            .and_then(|i| self.devices.get(i).cloned())
            .unwrap_or_default();
    }

    fn provider_switched(&mut self, index: i32) {
        self.read_settings_page();
        self.draft.provider = usize::try_from(index)
            .ok()
            .and_then(|i| Provider::ALL.get(i).copied())
            .unwrap_or_default();
        self.show_provider_fields();
        self.ui.set_model_error("".into());
        self.note("");
    }

    fn fetch_models(&mut self) {
        self.read_settings_page();
        let provider = self.draft.provider;
        let key = match self.draft.api_key(provider) {
            Some(key) => key,
            None if !provider.needs_key() => String::new(),
            None => {
                self.ui
                    .set_model_error("Add an API key first, then fetch the list.".into());
                return;
            }
        };
        let base_url = self.draft.base_url(provider);
        self.ui.set_fetching_models(true);
        self.ui.set_model_error("".into());
        std::thread::spawn(move || {
            let result = llm::list_models(provider, &key, &base_url);
            let _ = slint::invoke_from_event_loop(move || {
                with_app(move |app| app.models_fetched(provider, result));
            });
        });
    }

    fn models_fetched(
        &mut self,
        provider: Provider,
        result: Result<Vec<String>, ramble_core::Error>,
    ) {
        self.ui.set_fetching_models(false);
        if provider != self.draft.provider {
            return; // switched away meanwhile
        }
        match result {
            Ok(models) if models.is_empty() => self.ui.set_model_error(
                if provider == Provider::Local {
                    "No models installed yet. In a terminal: ollama pull qwen3.5:4b"
                } else {
                    "The list came back empty. Check that the key belongs to this provider."
                }
                .into(),
            ),
            Ok(models) => {
                let n = models.len();
                self.ui.set_model_choices(strings(
                    std::iter::once("Choose from the list…".to_owned()).chain(models),
                ));
                self.ui.set_model_error("".into());
                self.note(&if n == 1 {
                    "1 model available".to_owned()
                } else {
                    format!("{n} models available")
                });
            }
            // Shown on the settings page itself: no "in Settings" there.
            Err(e) => self
                .ui
                .set_model_error(e.to_string().replace(" in Settings.", ".").into()),
        }
    }

    fn save_settings(&mut self) {
        self.read_settings_page();
        self.ui.set_shortcut_error("".into());
        if !self.draft.hotkey.is_empty()
            && let Err(e) = HotKey::from_str(&self.draft.hotkey)
        {
            log::info!("shortcut {:?}: {e}", self.draft.hotkey);
            self.ui.set_shortcut_error(
                "Shortcut not recognized. Write it like ctrl+alt+Space.".into(),
            );
            self.note_error("Not saved. Fix the shortcut above, then save.");
            return;
        }
        self.tidy_prompt_names();
        // The record page's choices are saved as they change; keep them.
        self.draft.translate_to.clone_from(&self.cfg.translate_to);
        let hotkey_changed =
            self.draft.hotkey != self.cfg.hotkey || self.draft.hotkey_mode != self.cfg.hotkey_mode;
        self.cfg = self.draft.clone();
        self.show_mic();
        match self.cfg.save() {
            Ok(()) => {
                let path = Config::path()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default();
                log::info!("settings saved to {path}");
                self.note("Saved");
            }
            Err(e) => {
                log::warn!("saving settings: {e:?}");
                self.note_error(&e.to_string());
            }
        }
        if hotkey_changed {
            self.register_hotkey();
        }
        self.show_quick_options();
        self.show_prompt_list();
        self.refresh_picker();
        self.check_local();
    }

    fn revert_settings(&mut self) {
        self.draft = self.cfg.clone();
        self.fill_settings_page();
        self.ui.set_model_error("".into());
        self.ui.set_shortcut_error("".into());
        self.note("Changes discarded");
    }

    /// A line under the settings page.
    fn note(&self, text: &str) {
        self.ui.set_settings_note(text.into());
        self.ui.set_settings_note_is_error(false);
    }

    fn note_error(&self, text: &str) {
        self.ui.set_settings_note(text.into());
        self.ui.set_settings_note_is_error(true);
    }

    // ── Model picker, under the result ──

    /// Lists what can write the result now: each service with a key, at
    /// its chosen model, and each model the local server has, when it
    /// answered. The chosen one stays listed even when it can't run, so
    /// the picker never shows something else as chosen.
    fn refresh_picker(&mut self) {
        let mut picker: Vec<(Provider, String)> = Provider::ALL
            .iter()
            .filter(|&&p| p != Provider::Local && self.cfg.api_key(p).is_some())
            .map(|&p| (p, self.cfg.model(p)))
            .collect();
        if let Some(models) = &self.local_models {
            if models.is_empty() {
                picker.push((Provider::Local, self.cfg.model(Provider::Local)));
            }
            picker.extend(models.iter().map(|m| (Provider::Local, m.clone())));
        }
        let current = (self.cfg.provider, self.cfg.model(self.cfg.provider));
        let index = match picker.iter().position(|c| *c == current) {
            Some(i) => i,
            None if picker.is_empty() => 0,
            None => {
                picker.insert(0, current);
                0
            }
        };
        let available = |p: Provider| {
            if p == Provider::Local {
                self.local_models.is_some()
            } else {
                self.cfg.api_key(p).is_some()
            }
        };
        let labels: Vec<String> = picker
            .iter()
            .map(|(p, m)| {
                let mut label = format!("{} · {m}", short_label(*p));
                if !available(*p) {
                    label.push_str(if *p == Provider::Local {
                        " (not running)"
                    } else {
                        " (no key)"
                    });
                }
                label
            })
            .collect();
        self.ui.set_model_picker_labels(strings(labels));
        self.ui.set_model_picker_index(index as i32);
        self.picker = picker;
    }

    /// Picked under the result: that provider and model write the next
    /// result. Saved at once, like the prompt and the language.
    fn model_picked(&mut self, index: i32) {
        let Some((provider, model)) = usize::try_from(index)
            .ok()
            .and_then(|i| self.picker.get(i).cloned())
        else {
            return;
        };
        for cfg in [&mut self.cfg, &mut self.draft] {
            cfg.provider = provider;
            cfg.provider_settings_mut(provider).model.clone_from(&model);
        }
        if let Err(e) = self.cfg.save() {
            log::warn!("saving settings: {e}");
        }
        self.refresh_picker();
        // The settings page shows the same choice.
        let shown = Provider::ALL
            .iter()
            .position(|&p| p == provider)
            .unwrap_or(0);
        self.ui.set_provider_index(shown as i32);
        self.show_provider_fields();
    }

    /// Asks the local server which models it has: an answer means it is
    /// running. In the background; the picker updates when it replies.
    fn check_local(&mut self) {
        if self.local_check_running {
            return;
        }
        self.local_check_running = true;
        let key = self.cfg.api_key(Provider::Local).unwrap_or_default();
        let base = self.cfg.base_url(Provider::Local);
        std::thread::spawn(move || {
            let result = llm::list_models(Provider::Local, &key, &base);
            let _ = slint::invoke_from_event_loop(move || {
                with_app(move |app| {
                    app.local_check_running = false;
                    let models = result.ok();
                    if models != app.local_models {
                        log::debug!("local server: {models:?}");
                        app.local_models = models;
                        app.refresh_picker();
                    }
                });
            });
        });
    }

    // ── Settings → Prompts ──

    /// "Edit" beside the Prompt picker: Settings → Prompts, with the
    /// picked prompt open. Unsaved edits on the page stay; the prompt is
    /// found in them by name.
    fn edit_prompt(&mut self) {
        self.ui.set_settings_tab(2);
        self.ui.set_settings_open(true);
        self.read_settings_page();
        self.refresh_devices();
        self.show_speech_model();
        let i = self
            .draft
            .prompts
            .iter()
            .position(|p| p.name == self.cfg.prompt)
            .unwrap_or(0);
        self.show_prompt_editor(i as i32);
    }

    /// The prompt list on the settings page, from the draft.
    fn show_prompt_list(&self) {
        let items: Vec<StandardListViewItem> = self
            .draft
            .prompts
            .iter()
            .map(|p| StandardListViewItem::from(p.name.as_str()))
            .collect();
        self.ui
            .set_prompt_items(ModelRc::new(VecModel::from(items)));
    }

    /// Opens prompt `index` in the editor below the list.
    fn show_prompt_editor(&mut self, index: i32) {
        let last = self.draft.prompts.len().saturating_sub(1);
        let i = usize::try_from(index).unwrap_or(0).min(last);
        let Some(prompt) = self.draft.prompts.get(i) else {
            return;
        };
        self.ui.set_prompt_edit_index(i as i32);
        self.ui.set_prompt_edit_name(prompt.name.clone().into());
        self.ui.set_prompt_edit_text(prompt.text.clone().into());
    }

    /// The editor changed: the draft follows, and the list shows the
    /// new name as it is typed. A renamed prompt stays the picked one.
    fn prompt_edited(&mut self) {
        let Some(i) = usize::try_from(self.ui.get_prompt_edit_index())
            .ok()
            .filter(|&i| i < self.draft.prompts.len())
        else {
            return;
        };
        let name = self.ui.get_prompt_edit_name().to_string();
        let text = self.ui.get_prompt_edit_text().to_string();
        let prompt = &mut self.draft.prompts[i];
        if self.draft.prompt == prompt.name {
            self.draft.prompt.clone_from(&name);
        }
        prompt.name.clone_from(&name);
        prompt.text = text;
        let items = self.ui.get_prompt_items();
        if i < items.row_count() {
            items.set_row_data(i, StandardListViewItem::from(name.as_str()));
        }
    }

    fn prompt_add(&mut self) {
        let name = self.draft.unused_prompt_name("New prompt");
        self.draft.prompts.push(Prompt {
            name,
            text: String::new(),
        });
        self.show_prompt_list();
        self.show_prompt_editor(self.draft.prompts.len() as i32 - 1);
    }

    /// Deletes the prompt in the editor. One always stays.
    fn prompt_delete(&mut self) {
        let i = usize::try_from(self.ui.get_prompt_edit_index()).unwrap_or(0);
        if self.draft.prompts.len() < 2 || i >= self.draft.prompts.len() {
            return;
        }
        let gone = self.draft.prompts.remove(i);
        if self.draft.prompt == gone.name {
            self.draft.prompt.clone_from(&self.draft.prompts[0].name);
        }
        self.show_prompt_list();
        self.show_prompt_editor(i.min(self.draft.prompts.len() - 1) as i32);
    }

    /// Puts the built-in prompts back as they came: edited ones get
    /// their text back, deleted ones return at the end. Prompts of your
    /// own stay. Discard changes undoes it.
    fn prompts_restore(&mut self) {
        for builtin in Prompt::builtins() {
            match self
                .draft
                .prompts
                .iter_mut()
                .find(|p| p.name == builtin.name)
            {
                Some(p) => p.text = builtin.text,
                None => self.draft.prompts.push(builtin),
            }
        }
        let i = self.ui.get_prompt_edit_index();
        self.show_prompt_list();
        self.show_prompt_editor(i);
        self.note("Built-in prompts restored. Save to keep them");
    }

    /// Before saving: every prompt has a name, and no two share one.
    fn tidy_prompt_names(&mut self) {
        let picked = self
            .draft
            .prompts
            .iter()
            .position(|p| p.name == self.draft.prompt);
        let mut seen: Vec<String> = Vec::new();
        for i in 0..self.draft.prompts.len() {
            let mut name = self.draft.prompts[i].name.trim().to_owned();
            if name.is_empty() {
                name = "Untitled prompt".to_owned();
            }
            if seen.contains(&name) {
                let base = name.clone();
                name = (2..)
                    .map(|n| format!("{base} {n}"))
                    .find(|c| !seen.contains(c))
                    .unwrap_or(base);
            }
            seen.push(name.clone());
            self.draft.prompts[i].name = name;
        }
        self.draft.prompt = picked
            .and_then(|i| self.draft.prompts.get(i))
            .or_else(|| self.draft.prompts.first())
            .map(|p| p.name.clone())
            .unwrap_or_default();
    }

    // ── Tray and shortcut ──

    fn setup_tray(&mut self) {
        // Linux trays speak D-Bus; without a session bus Slint still
        // hands back a component, but no icon ever appears, and a
        // hidden window could not be brought back.
        if cfg!(target_os = "linux") && std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none() {
            log::warn!("no D-Bus session: running without a tray icon");
            return;
        }
        let tray = match RambleTray::new() {
            Ok(t) => t,
            Err(e) => {
                log::warn!("tray icon unavailable: {e}");
                return;
            }
        };
        tray.on_show_app(|| with_app(|app| app.show_window()));
        tray.on_toggle_recording(|| with_app(App::record_action));
        tray.on_stop_recording(|| with_app(App::stop));
        tray.on_copy_result(|| {
            with_app(|app| {
                app.copy_result();
            });
        });
        tray.on_quit_app(|| {
            let _ = slint::quit_event_loop();
        });
        self.tray = Some(tray);
        // With a tray, closing the window hides it; recording goes on.
        self.ui
            .window()
            .on_close_requested(|| slint::CloseRequestResponse::HideWindow);
        let phase = self.phase;
        self.set_phase(phase);
    }

    fn setup_hotkeys(&mut self) {
        match GlobalHotKeyManager::new() {
            Ok(m) => self.hotkeys = Some(m),
            Err(e) => {
                log::warn!("global shortcuts unavailable: {e}");
                return;
            }
        }
        // Called on the OS's hotkey thread, on press and on release.
        GlobalHotKeyEvent::set_event_handler(Some(|e: GlobalHotKeyEvent| {
            let pressed = e.state == HotKeyState::Pressed;
            let _ = slint::invoke_from_event_loop(move || with_app(move |app| app.hotkey(pressed)));
        }));
        self.register_hotkey();
    }

    /// The global shortcut went down or up.
    fn hotkey(&mut self, pressed: bool) {
        if pressed {
            if self.hotkey_down {
                return; // the OS repeating a held key
            }
            self.hotkey_down = true;
            match self.cfg.hotkey_mode {
                HotkeyMode::Toggle => self.record_action(),
                HotkeyMode::StartStop => match self.phase {
                    State::Idle => self.record_action(),
                    State::Listening | State::Paused => self.stop(),
                    State::Preparing | State::Finishing | State::Summarizing => {}
                },
                HotkeyMode::Hold => match self.phase {
                    State::Idle | State::Paused => {
                        self.held_since = Some(Instant::now());
                        self.record_action();
                    }
                    // Already recording (started with the button): the
                    // release must not stop what the press didn't start.
                    State::Listening | State::Preparing | State::Finishing | State::Summarizing => {
                    }
                },
            }
        } else {
            self.hotkey_down = false;
            let Some(since) = self.held_since.take() else {
                return;
            };
            if !matches!(
                self.phase,
                State::Preparing | State::Listening | State::Paused
            ) {
                return;
            }
            if since.elapsed() < SHORT_TAP {
                self.short_tap = true;
            }
            self.engine.stop();
        }
    }

    /// Stops listening for the shortcut while a new one is being pressed
    /// in the settings, so pressing the old one there records it rather
    /// than starting a recording.
    fn suspend_hotkey(&mut self) {
        if let (Some(manager), Some(old)) = (&self.hotkeys, self.hotkey.take()) {
            let _ = manager.unregister(old);
        }
    }

    /// A key pressed in the shortcut field; true when the capture is over.
    fn shortcut_key(&mut self, text: &str, mods: shortcut::Mods) -> bool {
        let new = match shortcut::capture(text, mods) {
            shortcut::Capture::Pending => return false,
            shortcut::Capture::Cancel => None,
            shortcut::Capture::Clear => Some(String::new()),
            shortcut::Capture::Set(s) => Some(s),
        };
        if let Some(new) = new {
            self.ui.set_shortcut_error("".into());
            self.ui.set_hotkey_display(shortcut::display(&new).into());
            self.ui.set_hotkey(new.into());
            self.note("Save to use the new shortcut");
        }
        // The saved shortcut works again until Save applies the new one.
        self.register_hotkey();
        true
    }

    fn register_hotkey(&mut self) {
        let Some(manager) = &self.hotkeys else {
            self.ui.set_hotkey_hint("".into());
            return;
        };
        if let Some(old) = self.hotkey.take() {
            let _ = manager.unregister(old);
        }
        self.ui.set_hotkey_hint("".into());
        let text = self.cfg.hotkey.trim();
        if text.is_empty() {
            return;
        }
        let words = shortcut::display(text);
        match HotKey::from_str(text)
            .map_err(|e| e.to_string())
            .and_then(|hk| {
                manager.register(hk).map_err(|e| e.to_string())?;
                Ok(hk)
            }) {
            Ok(hk) => {
                self.hotkey = Some(hk);
                self.ui.set_shortcut_error("".into());
                self.ui.set_hotkey_hint(
                    match self.cfg.hotkey_mode {
                        HotkeyMode::Hold => format!("Hold {words} to record"),
                        HotkeyMode::Toggle => format!("Start or pause from anywhere: {words}"),
                        HotkeyMode::StartStop => format!("Start or stop from anywhere: {words}"),
                    }
                    .into(),
                );
            }
            Err(e) => {
                log::warn!("shortcut {text:?}: {e}");
                self.ui
                    .set_shortcut_error(format!("{words} is taken. Pick another shortcut.").into());
            }
        }
    }
}

/// The log's destination: stderr, and a file the user can find and send
/// (a Windows build has no console, so stderr alone goes nowhere).
struct LogSink {
    file: Option<std::fs::File>,
}

impl LogSink {
    /// This run's log file, the last run's kept as `ramble.old.log`. No
    /// file when the folder cannot be made: stderr still gets it all.
    fn open() -> Self {
        let file = Config::log_path().and_then(|path| {
            std::fs::create_dir_all(path.parent()?).ok()?;
            let _ = std::fs::rename(&path, path.with_file_name("ramble.old.log"));
            std::fs::File::create(&path).ok()
        });
        Self { file }
    }
}

impl std::io::Write for LogSink {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let _ = std::io::stderr().write_all(buf);
        if let Some(f) = self.file.as_mut()
            && f.write_all(buf).is_err()
        {
            self.file = None;
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        if let Some(f) = self.file.as_mut() {
            let _ = f.flush();
        }
        std::io::stderr().flush()
    }
}

#[cfg(test)]
mod tests {
    use super::grouped;

    #[test]
    fn groups_thousands() {
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(1_234), "1,234");
        assert_eq!(grouped(1_234_567), "1,234,567");
    }
}
