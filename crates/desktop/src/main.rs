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

mod flow;
mod instance;
mod prompts;
mod settings;
mod shortcut;
mod titlebar;
mod update;

use std::cell::RefCell;
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use ramble_core::config::LANGUAGES;
use ramble_core::{
    Config, Engine, Event, HotkeyMode, Language, LoadProblem, Provider, SpeechModel, StartOptions,
    State, Theme, capture, models,
};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

/// Whether the window is on screen, for the engine's threads: the mic
/// level, ten times a second, isn't sent to a window nobody sees.
static WINDOW_SHOWN: AtomicBool = AtomicBool::new(false);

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
    // A panic in a build with no console (Windows) would leave no trace
    // otherwise: it goes to the log first.
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log::error!(
            "panic: {info}\n{}",
            std::backtrace::Backtrace::force_capture()
        );
        default_hook(info);
    }));

    // Before the first window exists: the title bar is set at creation.
    let frame = titlebar::setup();
    let ui = MainWindow::new().expect("create the window");
    ui.set_custom_titlebar(frame != titlebar::Frame::System);
    ui.set_own_controls(frame == titlebar::Frame::Own);
    let ramble_core::Loaded {
        config: cfg,
        problem: load_problem,
    } = Config::load();

    let sink: ramble_core::Sink = Arc::new(|event: Event| {
        if matches!(event, Event::Level(_)) && !WINDOW_SHOWN.load(Ordering::Relaxed) {
            return;
        }
        let _ = slint::invoke_from_event_loop(move || with_app(|app| app.on_event(event)));
    });
    let app = App {
        ui: ui.clone_strong(),
        tray: None,
        engine: Engine::new(sink),
        draft: cfg.clone(),
        page_saved: cfg.clone(),
        cfg,
        phase: State::Idle,
        saving_off: matches!(load_problem, Some(LoadProblem::Stuck(_))),
        load_problem,
        summary_pending: false,
        restart_into: None,
        devices: Vec::new(),
        languages: Vec::new(),
        clipboard: None,
        hotkeys: None,
        hotkey: None,
        hotkey_handler_set: false,
        recorded: Duration::ZERO,
        listening_since: None,
        send_after_stop: false,
        hotkey_down: false,
        start_asked: false,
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
    ui.on_mic_list_wanted(|| with_app(App::refresh_devices));
    ui.on_mic_picked(|i| with_app(move |app| app.mic_picked(i)));
    ui.on_open_model_settings(|| {
        with_app(|app| {
            app.ui.set_settings_tab(3);
            app.ui.set_settings_open(true);
            app.settings_opened();
        });
    });
    ui.on_edit_prompt(|| with_app(App::edit_prompt));
    ui.on_prompt_edit_selected(|i| with_app(move |app| app.show_prompt_editor(i)));
    ui.on_prompt_edited(|| with_app(App::prompt_edited));
    ui.on_prompt_add(|| with_app(App::prompt_add));
    ui.on_prompt_delete(|| with_app(App::prompt_delete));
    ui.on_prompts_restore(|| with_app(App::prompts_restore));
    ui.on_quick_options_changed(|| with_app(App::quick_options_changed));
    ui.on_speech_options_changed(|| with_app(App::speech_options_changed));
    ui.on_provider_switched(|i| with_app(move |app| app.provider_switched(i)));
    ui.on_fetch_models(|| with_app(App::fetch_models));
    ui.on_settings_opened(|| with_app(App::settings_opened));
    ui.on_drag_window(|| with_app(|app| titlebar::drag(app.ui.window())));
    ui.on_zoom_window(|| with_app(|app| titlebar::zoom(app.ui.window())));
    ui.on_minimize_window(|| with_app(|app| titlebar::minimize(app.ui.window())));
    ui.on_close_window(|| with_app(|app| titlebar::close(app.ui.window())));
    ui.on_resize_window(|edge| with_app(move |app| titlebar::resize(app.ui.window(), edge)));
    ui.on_save_settings(|| with_app(App::save_settings));
    ui.on_revert_settings(|| with_app(App::revert_settings));
    ui.on_settings_edited(|| with_app(App::settings_edited));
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
    read_shortcut_keys(&ui);
    ui.on_download_models(|| {
        with_app(|app| {
            if app.phase == State::Idle {
                app.ui.set_speech_model_error("".into());
                app.engine.download_models(app.cfg.speech_model);
            }
        });
    });
    ui.on_delete_speech_model(|i| {
        let model = usize::try_from(i)
            .ok()
            .and_then(|i| SpeechModel::ALL.get(i).copied());
        with_app(move |app| {
            if let Some(model) = model
                && app.phase == State::Idle
            {
                app.ui.set_speech_model_error("".into());
                app.engine.delete_models(model);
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
        WINDOW_SHOWN.store(false, Ordering::Relaxed);
        let _ = slint::quit_event_loop();
        slint::CloseRequestResponse::HideWindow
    });

    let start_hidden = with_app_ret(|app| app.cfg.start_in_tray).unwrap_or(false);
    if !start_hidden {
        ui.show().expect("show the window");
        WINDOW_SHOWN.store(true, Ordering::Relaxed);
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
                app.show_window();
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

/// The shortcut field takes its keys from winit, before Slint: Slint
/// names a key by the text it types (Option+P on macOS is "π", Option+E
/// types nothing at all) and swaps Command and Control on macOS. A
/// global shortcut needs the key and the modifiers as they are
/// (`shortcut::capture`). Keys go on to Slint as usual whenever the
/// field isn't listening.
///
/// Escape is read here too: on the settings sheet it is Cancel, and
/// Slint hands a key only to what has the keyboard, which on a sheet
/// just opened, or one whose focused field went with its tab, is
/// nothing.
fn read_shortcut_keys(ui: &MainWindow) {
    use slint::winit_030::winit::event::{ElementState, WindowEvent};
    use slint::winit_030::winit::keyboard::{Key, ModifiersState, NamedKey};
    use slint::winit_030::{EventResult, WinitWindowAccessor};

    let weak = ui.as_weak();
    let mut held = ModifiersState::empty();
    ui.window()
        .on_winit_window_event(move |_, event| match event {
            WindowEvent::ModifiersChanged(m) => {
                held = m.state();
                EventResult::Propagate
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } => {
                let Some(ui) = weak.upgrade() else {
                    return EventResult::Propagate;
                };
                if !ui.get_capturing_shortcut() {
                    let escape = matches!(event.logical_key, Key::Named(NamedKey::Escape))
                        && event.state == ElementState::Pressed
                        && !event.repeat;
                    if escape && ui.invoke_escape() {
                        return EventResult::PreventDefault;
                    }
                    return EventResult::Propagate;
                }
                let capture =
                    shortcut::capture(&event.logical_key, event.physical_key, held.into());
                if capture == shortcut::Capture::Pending {
                    // A modifier: Slint keeps its own count of them.
                    return EventResult::Propagate;
                }
                if event.state == ElementState::Pressed && !event.repeat {
                    with_app(move |app| app.shortcut_key(capture));
                }
                EventResult::PreventDefault
            }
            _ => EventResult::Propagate,
        });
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
    /// The settings sheet's edits, until Save writes them or Cancel
    /// drops them.
    draft: Config,
    /// The draft as the sheet read when it last matched `cfg`: a draft
    /// that differs has unsaved changes.
    page_saved: Config,
    phase: State,
    /// What was wrong with the settings file at start, said once the
    /// window is up.
    load_problem: Option<LoadProblem>,
    /// The settings file could not be read nor moved aside: nothing is
    /// saved this run, so it isn't overwritten.
    saving_off: bool,
    /// A result was asked for and the engine hasn't taken it up yet: the
    /// engine's next `Idle` is not the end of it.
    summary_pending: bool,
    /// An update is installed and waits for the recording, or the
    /// result, to finish before it restarts into this.
    restart_into: Option<PathBuf>,
    /// Input devices as listed on the settings page (after "System default").
    devices: Vec<String>,
    /// Languages as listed on the record page (after "As spoken").
    languages: Vec<String>,
    /// Kept open: on Linux the copied text lives only as long as this.
    clipboard: Option<arboard::Clipboard>,
    /// Made when there is a shortcut to listen for, dropped when there
    /// is none: on X11 it keeps a thread polling 20 times a second.
    hotkeys: Option<GlobalHotKeyManager>,
    hotkey: Option<HotKey>,
    /// The OS's shortcut events are routed to the app (once).
    hotkey_handler_set: bool,
    /// Time recorded in this session before the current stretch.
    recorded: Duration,
    /// When the current stretch of listening began.
    listening_since: Option<Instant>,
    /// Send was pressed during a session: send once it has stopped.
    send_after_stop: bool,
    /// The shortcut is held: the OS may repeat the press, and that must
    /// not count as a new one.
    hotkey_down: bool,
    /// The engine was asked to start and has not answered yet: `phase`
    /// still reads `Idle`, though a recording is on its way.
    start_asked: bool,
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
            std::iter::once("As spoken".to_owned()).chain(self.languages.iter().cloned()),
        ));
        ui.set_hotkey_mode_labels(strings(
            HotkeyMode::ALL.iter().map(|m| m.label().to_owned()),
        ));
        self.show_quick_options();
        self.refresh_picker();
        self.check_local();
        // Only while the window is up: the picker it fills can't be seen
        // otherwise. Showing the window looks once.
        self.local_timer
            .start(slint::TimerMode::Repeated, LOCAL_CHECK_EVERY, || {
                with_app(|app| {
                    if WINDOW_SHOWN.load(Ordering::Relaxed) {
                        app.check_local();
                    }
                });
            });
        self.show_mic();
        // Lists the microphones, too.
        self.fill_settings_page();
        self.set_phase(State::Idle);
        self.show_speech_choice();
        if models::ready(self.cfg.speech_model) {
            // Loads in the background; the first recording starts at once.
            self.set_status(LOADING);
            self.engine.preload(self.cfg.speech_model);
        } else {
            self.set_status(IDLE);
        }
        match &self.load_problem {
            Some(LoadProblem::SetAside(bad)) => self.show_error(&format!(
                "Your settings could not be read, so Ramble started with the defaults. \
                 The old file is kept as {}.",
                bad.display()
            )),
            Some(LoadProblem::Stuck(_)) => self.show_error(
                "Your settings could not be read, so Ramble is using the defaults and \
                 won't save changes until it restarts.",
            ),
            None => {}
        }
    }

    /// Writes the settings, unless the file could not be read at start
    /// and would be lost.
    fn save_config(&self) -> Result<(), ramble_core::Error> {
        if self.saving_off {
            return Err(ramble_core::Error::Config(
                "the settings file could not be read at start".into(),
            ));
        }
        self.cfg.save()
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
        for page in [&mut self.draft, &mut self.page_saved] {
            page.prompt.clone_from(&self.cfg.prompt);
            page.translate_to.clone_from(&self.cfg.translate_to);
        }
        if let Err(e) = self.save_config() {
            log::warn!("saving settings: {e:?}");
        }
    }

    /// The speech model and spoken language above the transcript. A
    /// model not on disk yet says what its download takes, since the
    /// next recording fetches it.
    fn show_speech_choice(&self) {
        self.ui
            .set_speech_model_labels(strings(SpeechModel::ALL.iter().map(|&m| {
                if models::ready(m) {
                    m.label().to_owned()
                } else {
                    format!("{} · {} download", m.label(), m.download_size())
                }
            })));
        let model = SpeechModel::ALL
            .iter()
            .position(|&m| m == self.cfg.speech_model)
            .unwrap_or(0);
        self.ui.set_speech_model_index(model as i32);
        self.ui
            .set_spoken_language_labels(strings(Language::ALL.iter().map(|l| l.name().to_owned())));
        let language = Language::ALL
            .iter()
            .position(|&l| l == self.cfg.spoken_language)
            .unwrap_or(0);
        self.ui.set_spoken_language_index(language as i32);
        self.ui
            .set_language_detected(!self.cfg.speech_model.takes_language());
    }

    /// The speech model or spoken language, as picked above the
    /// transcript: saved at once, like the prompt. A switch to a model on
    /// disk loads it now, so the next recording starts at once.
    fn speech_options_changed(&mut self) {
        let model = usize::try_from(self.ui.get_speech_model_index())
            .ok()
            .and_then(|i| SpeechModel::ALL.get(i).copied())
            .unwrap_or_default();
        let language = usize::try_from(self.ui.get_spoken_language_index())
            .ok()
            .and_then(|i| Language::ALL.get(i).copied())
            .unwrap_or_default();
        let switched = model != self.cfg.speech_model;
        self.cfg.speech_model = model;
        self.cfg.spoken_language = language;
        for page in [&mut self.draft, &mut self.page_saved] {
            page.speech_model = model;
            page.spoken_language = language;
        }
        if let Err(e) = self.save_config() {
            log::warn!("saving settings: {e:?}");
        }
        self.show_speech_choice();
        self.show_speech_model();
        if switched && models::ready(model) {
            self.set_status(LOADING);
            self.engine.preload(model);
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
                self.start_asked = true;
                self.set_status_soon("Starting…");
                self.engine.start(StartOptions::from_config(&self.cfg));
            }
            State::Listening => self.engine.pause(),
            State::Paused => self.engine.resume(),
            State::Preparing | State::Finishing | State::Summarizing => {}
        }
    }

    /// Ends the session. Nothing is sent. While a result is being
    /// written, gives up on it.
    fn stop(&mut self) {
        if matches!(
            self.phase,
            State::Listening | State::Paused | State::Summarizing
        ) {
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
        self.summary_pending = true;
        self.engine.summarize(&self.cfg, transcript);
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

    /// The mic the next recording uses, for the status bar: the one
    /// picked (there or in Settings), or what "System default" is now.
    pub(crate) fn show_mic(&self) {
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
        // Whatever was asked of the engine, this is its answer.
        self.start_asked = false;
        // The engine has the request: its next Idle is the request's end.
        if state == State::Summarizing {
            self.summary_pending = false;
        }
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
        self.show_update_offer();
        if state == State::Idle && !self.summary_pending {
            self.restart_if_waiting();
        }
    }

    /// The line under the status: time recorded (pauses left out), and
    /// how long until the silence timeout stops the session.
    fn update_timing(&mut self) {
        let live = self.listening_since.map_or(Duration::ZERO, |s| s.elapsed());
        self.ui
            .set_duration(mmss((self.recorded + live).as_secs() as u32).into());
        // After the time, on the same line: "0:42 · stops in 0:08 if
        // quiet". Short: it has to fit the narrowest window. Paused, the
        // time stands alone: the status beside it already says "Paused".
        let countdown = if self.phase == State::Paused {
            String::new()
        } else {
            let left = self.stop_after_secs.saturating_sub(self.quiet_secs);
            format!("stops in {} if quiet", mmss(left))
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
                let previous = self.previous_note.take();
                let next = flow::after_stop(flow::Ended {
                    send_asked: std::mem::take(&mut self.send_after_stop),
                    auto_send: self.cfg.auto_send,
                    reason,
                    short_tap: std::mem::take(&mut self.short_tap),
                    transcript_empty: self.ui.get_transcript().trim().is_empty(),
                    heard_speech,
                });
                match next {
                    flow::AfterStop::RestorePrevious { say } => {
                        if let Some((transcript, result)) = previous {
                            self.ui.set_transcript(transcript);
                            self.ui.set_result(result);
                        }
                        match say {
                            flow::Say::Ready => self.set_status(IDLE),
                            flow::Say::NoSpeech => self.show_error(
                                "No speech was heard. Check the microphone in Settings, then \
                                 record again.",
                            ),
                            flow::Say::Nothing => {}
                        }
                    }
                    flow::AfterStop::Send => self.summarize(),
                    flow::AfterStop::Keep => {}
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
                    self.ui
                        .set_total_usage(format!("{} total", grouped(self.tokens_total)).into());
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
            Event::ModelsChanged => {
                self.show_speech_model();
                self.show_speech_choice();
            }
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
                    self.show_window();
                }
            }
        }
    }

    /// A newer release: offer it in the bar.
    fn offer_update(&mut self, release: update::Release) {
        log::info!("Ramble {} is available", release.version);
        self.ui.set_update_offered(true);
        self.ui.set_update_failed(false);
        self.update = Some(release);
        self.show_update_offer();
    }

    /// The offer's words: while a recording or a result is under way the
    /// button is off, and the bar says why.
    fn show_update_offer(&self) {
        let (Some(release), true) = (&self.update, self.ui.get_update_offered()) else {
            return;
        };
        let text = if self.phase == State::Idle {
            format!(
                "Ramble {} is available. You have {}.",
                release.version,
                update::CURRENT
            )
        } else {
            format!(
                "Ramble {} is available. Update when this recording is done.",
                release.version
            )
        };
        self.ui.set_update_text(text.into());
    }

    /// An installed update starts once nothing is under way: a restart
    /// mid-recording would end it.
    fn restart_if_waiting(&mut self) {
        if self.phase != State::Idle || self.summary_pending {
            return;
        }
        let Some(exe) = self.restart_into.take() else {
            return;
        };
        match update::relaunch(&exe) {
            Ok(()) => {
                let _ = slint::quit_event_loop();
            }
            Err(e) => self.update_failed(&e),
        }
    }

    fn update_failed(&self, detail: &str) {
        log::warn!("update: {detail}");
        self.ui.set_update_text(
            "Could not update. Try again at the next start, or get it from the download page."
                .into(),
        );
        self.ui.set_update_failed(true);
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
                    match result {
                        Ok(exe) => {
                            // A recording started during the download:
                            // the restart waits for it (set_phase).
                            app.restart_into = Some(exe);
                            app.ui.set_update_text(
                                "Update installed. Ramble restarts when this recording is done."
                                    .into(),
                            );
                            app.restart_if_waiting();
                        }
                        Err(e) => app.update_failed(&e),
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

    fn show_window(&mut self) {
        use slint::winit_030::WinitWindowAccessor;
        let was_hidden = !WINDOW_SHOWN.swap(true, Ordering::Relaxed);
        let _ = self.ui.show();
        // Bring it forward if it was minimized or behind other windows.
        self.ui.window().set_minimized(false);
        self.ui.window().with_winit_window(|w| w.focus_window());
        if was_hidden {
            // The local server wasn't looked for while hidden.
            self.check_local();
        }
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
        self.ui.window().on_close_requested(|| {
            WINDOW_SHOWN.store(false, Ordering::Relaxed);
            slint::CloseRequestResponse::HideWindow
        });
        let phase = self.phase;
        self.set_phase(phase);
    }

    fn setup_hotkeys(&mut self) {
        // Called on the OS's hotkey thread, on press and on release.
        GlobalHotKeyEvent::set_event_handler(Some(|e: GlobalHotKeyEvent| {
            let pressed = e.state == HotKeyState::Pressed;
            let _ = slint::invoke_from_event_loop(move || with_app(move |app| app.hotkey(pressed)));
        }));
        self.hotkey_handler_set = true;
        self.register_hotkey();
    }

    /// The global shortcut went down or up.
    fn hotkey(&mut self, pressed: bool) {
        if pressed {
            if self.hotkey_down {
                return; // the OS repeating a held key
            }
            self.hotkey_down = true;
            match flow::press(self.cfg.hotkey_mode, self.phase) {
                flow::Press::Record => self.record_action(),
                flow::Press::Stop => self.stop(),
                flow::Press::HoldStart => {
                    self.held_since = Some(Instant::now());
                    self.record_action();
                }
                flow::Press::Nothing => {}
            }
        } else {
            self.hotkey_down = false;
            let held_for = self.held_since.take().map(|since| since.elapsed());
            let release = flow::release(held_for, self.phase, self.start_asked);
            if let flow::Release::Stop { short_tap } = release {
                self.short_tap = short_tap;
                self.engine.stop();
            }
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

    /// A key pressed in the shortcut field, other than a modifier: the
    /// capture is over.
    fn shortcut_key(&mut self, capture: shortcut::Capture) {
        self.ui.set_capturing_shortcut(false);
        let new = match capture {
            shortcut::Capture::Pending => return,
            shortcut::Capture::Cancel => None,
            shortcut::Capture::Clear => Some(String::new()),
            shortcut::Capture::Set(s) => Some(s),
            shortcut::Capture::Unusable => {
                self.ui.set_shortcut_error(shortcut::UNUSABLE.into());
                None
            }
        };
        if let Some(new) = new {
            self.ui.set_shortcut_error("".into());
            self.ui.set_hotkey_display(shortcut::display(&new).into());
            self.ui.set_hotkey(new.into());
        }
        // The saved shortcut works again until Save applies the new one.
        self.register_hotkey();
    }

    fn register_hotkey(&mut self) {
        if let (Some(manager), Some(old)) = (&self.hotkeys, self.hotkey.take()) {
            let _ = manager.unregister(old);
        }
        self.ui.set_hotkey_hint("".into());
        let text = self.cfg.hotkey.trim().to_owned();
        if text.is_empty() || !self.hotkey_handler_set {
            // Nothing to listen for: no listener (on X11, its thread
            // polls 20 times a second).
            self.hotkeys = None;
            return;
        }
        if self.hotkeys.is_none() {
            match GlobalHotKeyManager::new() {
                Ok(m) => self.hotkeys = Some(m),
                Err(e) => {
                    log::warn!("global shortcuts unavailable: {e}");
                    return;
                }
            }
        }
        let Some(manager) = &self.hotkeys else {
            return;
        };
        let text = text.as_str();
        let words = shortcut::display(text);
        // X11 only: on Wayland, apps of its own never pass the key on.
        let from = if cfg!(target_os = "linux") && std::env::var_os("WAYLAND_DISPLAY").is_some() {
            "in X11 apps"
        } else {
            "from any app"
        };
        match HotKey::from_str(text)
            .map_err(|e| e.to_string())
            .and_then(|hk| {
                manager.register(hk).map_err(|e| e.to_string())?;
                Ok(hk)
            }) {
            Ok(hk) => {
                self.hotkey = Some(hk);
                self.ui.set_shortcut_error("".into());
                // The keys first: on a narrow window the line's end is
                // what gets cut, and the keys are what it is for.
                self.ui.set_hotkey_hint(
                    match self.cfg.hotkey_mode {
                        HotkeyMode::Hold => format!("Hold {words} to record, {from}"),
                        HotkeyMode::Toggle => format!("{words} starts or pauses, {from}"),
                        HotkeyMode::StartStop => format!("{words} starts or stops, {from}"),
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
    /// Readable by this account only: at debug level it holds what was
    /// said.
    fn open() -> Self {
        let file = Config::log_path().and_then(|path| {
            std::fs::create_dir_all(path.parent()?).ok()?;
            let _ = std::fs::rename(&path, path.with_file_name("ramble.old.log"));
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create(true).truncate(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            options.open(&path).ok()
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
