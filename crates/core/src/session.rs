//! The engine: one controller thread that records, pauses, resumes and
//! stops a session, and one transcription thread that keeps the
//! Parakeet model loaded between sessions.
//!
//! The UI talks to it with [`Engine::start`], [`Engine::pause`],
//! [`Engine::resume`], [`Engine::stop`] and [`Engine::summarize`];
//! everything comes back as [`Event`]s through the sink given to
//! [`Engine::new`], called on the engine's threads.
//!
//! The transcript belongs to the UI: the engine sends each new piece as
//! [`Event::Text`] and never sends the whole text back, so whatever the
//! person deleted or fixed while paused stays deleted and fixed.
//! Stopping never calls the LLM; [`Engine::summarize`] does, with the
//! transcript the UI hands it.

use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, bounded, never, select, unbounded};
use transcribe_rs::onnx::Quantization;
use transcribe_rs::onnx::parakeet::{ParakeetModel, ParakeetParams};

use crate::Error;
use crate::capture::{self, Chunk};
use crate::config::Config;
use crate::llm;
use crate::models;
use crate::segmenter::{Segmenter, To16k, best_vad, smoothed};

/// Where the engine is; each change arrives as [`Event::State`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// No session: ready to record or to summarize.
    Idle,
    /// Downloading or loading models, opening the mic.
    Preparing,
    /// Recording.
    Listening,
    /// A session is open but the mic is closed; the transcript can be
    /// edited before resuming.
    Paused,
    /// The mic just closed; the last words are being transcribed.
    Finishing,
    /// Waiting for the LLM.
    Summarizing,
}

/// Why a session ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
    /// The person stopped it.
    Asked,
    /// Nobody spoke for the silence timeout.
    Silence,
    /// The microphone failed or went away.
    Failed,
}

/// What the engine tells the UI.
#[derive(Debug, Clone)]
pub enum Event {
    /// The engine moved to another [`State`].
    State(State),
    /// A line for the status bar.
    Status(String),
    /// Mic level 0..1, about ten times a second while listening.
    Level(f32),
    /// Seconds without speech, once a second while listening.
    Quiet {
        /// Seconds since speech was last heard.
        secs: u32,
        /// The silence timeout: recording stops when `secs` reaches it.
        stop_at: u32,
    },
    /// A newly transcribed piece, to append to the transcript.
    Text(String),
    /// The session ended and every piece has been sent.
    Stopped {
        /// Why it ended.
        reason: StopReason,
        /// Whether any speech was transcribed in the whole session.
        heard_speech: bool,
    },
    /// What the model made of the transcript, ready to copy, and the
    /// tokens it took when the provider said.
    Result {
        /// The text.
        text: String,
        /// Tokens in and out.
        usage: Option<llm::Usage>,
    },
    /// A model download moved on: "Downloading the speech model, part 1
    /// of 4: 120 of 622 MB".
    ModelProgress(String),
    /// The models on disk changed (downloaded or deleted): look again.
    ModelsChanged,
    /// A download or delete asked for from the settings failed; the
    /// text says what to do. Shown there, not in the status line.
    ModelError(String),
    /// The speech model is loaded: the next recording starts at once.
    ModelReady,
    /// Something failed; the text says what to do about it.
    Error(String),
}

/// Where events go. Called on the engine's threads, so a UI hands each
/// event over to its own loop.
pub type Sink = Arc<dyn Fn(Event) + Send + Sync>;

enum Cmd {
    Start(Box<Config>),
    Pause,
    Resume,
    Stop,
    Summarize(Box<Config>, String),
    Preload,
    DownloadModels,
    DeleteModels,
}

/// The handle the UI keeps. Dropping it closes the command channel,
/// which ends the controller once it is idle; nothing waits for that,
/// so quitting never waits out an LLM call.
pub struct Engine {
    tx: Sender<Cmd>,
}

impl Engine {
    /// Starts the engine's threads; events go to `sink`.
    ///
    /// # Panics
    ///
    /// When the OS cannot start a thread.
    pub fn new(sink: Sink) -> Self {
        let (tx, rx) = unbounded();
        thread::Builder::new()
            .name("ramble-engine".into())
            .spawn(move || Controller::new(sink).run(&rx))
            .expect("the OS starts the engine thread");
        Self { tx }
    }

    /// Starts a session with `cfg`'s device and silence timeout.
    pub fn start(&self, cfg: Config) {
        let _ = self.tx.send(Cmd::Start(Box::new(cfg)));
    }

    /// Closes the mic but keeps the session: what was said so far is
    /// transcribed first, so it can be edited before [`Engine::resume`].
    pub fn pause(&self) {
        let _ = self.tx.send(Cmd::Pause);
    }

    /// Opens the mic again in the paused session.
    pub fn resume(&self) {
        let _ = self.tx.send(Cmd::Resume);
    }

    /// Ends the session; [`Event::Stopped`] follows once every word is
    /// transcribed. Nothing goes to the LLM.
    pub fn stop(&self) {
        let _ = self.tx.send(Cmd::Stop);
    }

    /// Sends `transcript` to the LLM under `cfg`'s mode, language and
    /// provider; the answer comes as [`Event::Result`]. Only when idle.
    pub fn summarize(&self, cfg: Config, transcript: String) {
        let _ = self.tx.send(Cmd::Summarize(Box::new(cfg), transcript));
    }

    /// Loads the speech model in the background, if it is on disk, so
    /// the first recording doesn't wait for it; [`Event::ModelReady`]
    /// follows. Called at startup.
    pub fn preload(&self) {
        let _ = self.tx.send(Cmd::Preload);
    }

    /// Downloads whatever model files are missing, now rather than at
    /// the first recording. Progress comes as [`Event::ModelProgress`],
    /// then [`Event::ModelsChanged`]. Only when idle.
    pub fn download_models(&self) {
        let _ = self.tx.send(Cmd::DownloadModels);
    }

    /// Unloads the speech model and deletes its files; then
    /// [`Event::ModelsChanged`]. Only when idle.
    pub fn delete_models(&self) {
        let _ = self.tx.send(Cmd::DeleteModels);
    }
}

// ── Transcription worker ───────────────────────────────────────────────

enum Job {
    /// Loads the model if it is not loaded yet, and starts counting the
    /// new session's pieces from zero.
    Begin(Sender<Result<(), String>>),
    Segment(Vec<f32>),
    /// Answers, once every segment sent before it is done, with how
    /// many pieces of text the session has produced.
    Flush(Sender<usize>),
    /// Drops the loaded model, so its files can be deleted; answers once
    /// it is gone.
    Unload(Sender<()>),
    /// Loads the model ahead of the first recording.
    Preload,
}

/// Owns the model; transcribes segments in order.
fn stt_worker(rx: &Receiver<Job>, sink: &Sink) {
    let mut model: Option<ParakeetModel> = None;
    let mut pieces = 0usize;
    let params = ParakeetParams::default();
    for job in rx {
        match job {
            Job::Begin(reply) => {
                pieces = 0;
                let result = if model.is_some() {
                    Ok(())
                } else {
                    let started = Instant::now();
                    match ParakeetModel::load(&models::parakeet_dir(), &Quantization::Int8) {
                        Ok(m) => {
                            log::info!("Parakeet loaded in {:.1?}", started.elapsed());
                            model = Some(m);
                            Ok(())
                        }
                        Err(e) => {
                            log::error!("loading Parakeet: {e}");
                            Err(
                                "Could not load the speech model. Delete it from the models \
                                 folder to download it again."
                                    .to_owned(),
                            )
                        }
                    }
                };
                let _ = reply.send(result);
            }
            Job::Segment(samples) => {
                let Some(m) = model.as_mut() else { continue };
                let started = Instant::now();
                match m.transcribe_with(&samples, &params) {
                    Ok(r) => {
                        let text = r.text.trim().to_owned();
                        log::debug!(
                            "{:.1} s of audio in {:.2?}: {text:?}",
                            samples.len() as f32 / 16_000.0,
                            started.elapsed()
                        );
                        if !text.is_empty() {
                            pieces += 1;
                            sink(Event::Text(text));
                        }
                    }
                    Err(e) => {
                        log::error!("transcribing a segment: {e}");
                        sink(Event::Error(
                            "Part of the recording could not be transcribed. Restart Ramble \
                             if it keeps happening."
                                .into(),
                        ));
                    }
                }
            }
            Job::Flush(reply) => {
                let _ = reply.send(pieces);
            }
            Job::Unload(reply) => {
                model = None;
                let _ = reply.send(());
            }
            Job::Preload => {
                if model.is_none() && models::parakeet_ready() {
                    let started = Instant::now();
                    match ParakeetModel::load(&models::parakeet_dir(), &Quantization::Int8) {
                        Ok(m) => {
                            log::info!("Parakeet preloaded in {:.1?}", started.elapsed());
                            model = Some(m);
                            sink(Event::ModelReady);
                        }
                        // A recording will try again and say what failed.
                        Err(e) => log::warn!("preloading Parakeet: {e}"),
                    }
                }
            }
        }
    }
}

// ── Controller ─────────────────────────────────────────────────────────

/// An open session. `live` is there while the mic is open, and gone
/// while paused.
struct Session {
    cfg: Box<Config>,
    stop_after_secs: u32,
    live: Option<Live>,
}

/// The open mic and what turns its audio into segments.
struct Live {
    capture: capture::Capture,
    resampler: To16k,
    segmenter: Segmenter,
    last_level: Instant,
    last_quiet_report: u32,
}

struct Controller {
    sink: Sink,
    /// The transcription thread's queue. Dropping it, with the
    /// controller, ends that thread too.
    stt: Sender<Job>,
}

impl Controller {
    fn new(sink: Sink) -> Self {
        let (stt, stt_rx) = unbounded();
        let worker_sink = sink.clone();
        thread::Builder::new()
            .name("ramble-stt".into())
            .spawn(move || stt_worker(&stt_rx, &worker_sink))
            .expect("the OS starts the transcription thread");
        Self { sink, stt }
    }

    fn emit(&self, e: Event) {
        (self.sink)(e);
    }

    fn run(self, rx: &Receiver<Cmd>) {
        let mut session: Option<Session> = None;
        loop {
            let audio = session
                .as_ref()
                .and_then(|s| s.live.as_ref())
                .map_or_else(never, |l| l.capture.rx.clone());
            select! {
                recv(rx) -> cmd => match cmd {
                    Ok(Cmd::Start(cfg)) => {
                        if session.is_none() {
                            session = self.begin(cfg);
                        }
                    }
                    Ok(Cmd::Pause) => {
                        if let Some(s) = session.as_mut() {
                            self.pause(s);
                        }
                    }
                    Ok(Cmd::Resume) => {
                        if let Some(s) = session.as_mut()
                            && s.live.is_none()
                            && !self.resume(s)
                        {
                            // The mic would not open again: end the session
                            // with what it has.
                            if let Some(s) = session.take() {
                                self.finish(s, StopReason::Failed);
                            }
                        }
                    }
                    Ok(Cmd::Stop) => {
                        if let Some(s) = session.take() {
                            self.finish(s, StopReason::Asked);
                        }
                    }
                    Ok(Cmd::Summarize(cfg, transcript)) => {
                        if session.is_none() {
                            self.summarize(&cfg, &transcript);
                            self.emit(Event::State(State::Idle));
                        }
                    }
                    Ok(Cmd::Preload) => {
                        let _ = self.stt.send(Job::Preload);
                    }
                    Ok(Cmd::DownloadModels) => {
                        if session.is_none() {
                            self.download_models();
                        }
                    }
                    Ok(Cmd::DeleteModels) => {
                        if session.is_none() {
                            self.delete_models();
                        }
                    }
                    Err(_) => return,
                },
                recv(audio) -> chunk => {
                    let Some(s) = session.as_mut() else { continue };
                    let Some(live) = s.live.as_mut() else { continue };
                    let stop = match chunk {
                        Ok(Chunk::Samples(samples)) => {
                            self.feed(live, s.stop_after_secs, &samples)
                                .then_some(StopReason::Silence)
                        }
                        Ok(Chunk::Failed(e)) => {
                            log::error!("input stream: {e}");
                            self.emit(Event::Error(
                                "The microphone failed. Check that it is connected, then \
                                 record again."
                                    .into(),
                            ));
                            Some(StopReason::Failed)
                        }
                        Err(_) => {
                            self.emit(Event::Error(
                                "The microphone stopped. Check that it is connected, then \
                                 record again."
                                    .into(),
                            ));
                            Some(StopReason::Failed)
                        }
                    };
                    if let Some(reason) = stop
                        && let Some(s) = session.take()
                    {
                        self.finish(s, reason);
                    }
                },
            }
        }
    }

    /// Models, then the mic. On failure: an error event, back to idle.
    fn begin(&self, cfg: Box<Config>) -> Option<Session> {
        self.emit(Event::State(State::Preparing));
        match self.prepare(&cfg) {
            Ok(live) => {
                self.emit(Event::Status(format!(
                    "Listening on {}",
                    live.capture.device_name
                )));
                self.emit(Event::State(State::Listening));
                Some(Session {
                    stop_after_secs: cfg.silence_stop_secs.max(5),
                    cfg,
                    live: Some(live),
                })
            }
            Err(e) => {
                // The message is for the window; the detail, for the log.
                log::warn!("could not start recording: {e:?}");
                self.emit(Event::Error(e.to_string()));
                self.emit(Event::State(State::Idle));
                None
            }
        }
    }

    /// Fetches missing model files, reporting progress both as the
    /// status line and as [`Event::ModelProgress`] for the settings.
    fn fetch_models(&self) -> Result<(), Error> {
        let sink = self.sink.clone();
        let result = models::ensure(&|file, done, total| {
            let mb = |b: u64| b as f64 / 1_048_576.0;
            let msg = if total > 0 {
                format!("Downloading {file}: {:.0} of {:.0} MB", mb(done), mb(total))
            } else {
                format!("Downloading {file}: {:.0} MB", mb(done))
            };
            sink(Event::Status(msg.clone()));
            sink(Event::ModelProgress(msg));
        });
        self.emit(Event::ModelsChanged);
        result
    }

    fn download_models(&self) {
        self.emit(Event::State(State::Preparing));
        match self.fetch_models() {
            Ok(()) => {
                self.emit(Event::Status("Speech model downloaded".into()));
                let _ = self.stt.send(Job::Preload);
            }
            Err(e) => {
                log::warn!("model download: {e:?}");
                self.emit(Event::ModelError(e.to_string()));
                self.emit(Event::Status("Press the button and start talking".into()));
            }
        }
        self.emit(Event::State(State::Idle));
    }

    fn delete_models(&self) {
        let (tx, done) = bounded(1);
        let _ = self.stt.send(Job::Unload(tx));
        let _ = done.recv();
        match models::delete() {
            Ok(()) => self.emit(Event::Status("Speech model deleted".into())),
            Err(e) => {
                log::warn!("deleting models: {e:?}");
                self.emit(Event::ModelError(
                    "Could not delete the speech model. Delete it from the models folder.".into(),
                ));
            }
        }
        self.emit(Event::ModelsChanged);
    }

    fn prepare(&self, cfg: &Config) -> Result<Live, Error> {
        if !models::parakeet_ready() {
            self.fetch_models()?;
        }
        self.emit(Event::Status("Loading the speech model…".into()));
        let (tx, rx) = bounded(1);
        let _ = self.stt.send(Job::Begin(tx));
        rx.recv()
            .map_err(|_| Error::Stt("Transcription stopped working. Restart Ramble.".into()))?
            .map_err(Error::Stt)?;
        open_mic(cfg)
    }

    /// Feeds audio; true when the silence timeout has run out.
    fn feed(&self, live: &mut Live, stop_after_secs: u32, samples: &[f32]) -> bool {
        let audio = live.resampler.push(samples);
        for seg in live.segmenter.push(&audio) {
            let _ = self.stt.send(Job::Segment(seg));
        }
        if live.last_level.elapsed() >= Duration::from_millis(100) {
            live.last_level = Instant::now();
            self.emit(Event::Level(live.segmenter.level()));
        }
        let quiet = live.segmenter.quiet_secs() as u32;
        if quiet != live.last_quiet_report {
            live.last_quiet_report = quiet;
            self.emit(Event::Quiet {
                secs: quiet,
                stop_at: stop_after_secs,
            });
        }
        quiet >= stop_after_secs
    }

    /// Closes the mic, sends what was still open to transcription, and
    /// waits for it, so the transcript is complete before anyone edits it.
    fn close_mic(&self, live: Live) {
        let Live {
            capture,
            mut resampler,
            mut segmenter,
            ..
        } = live;
        let rx = capture.rx.clone();
        drop(capture);
        for chunk in rx.try_iter() {
            if let Chunk::Samples(s) = chunk {
                let audio = resampler.push(&s);
                for seg in segmenter.push(&audio) {
                    let _ = self.stt.send(Job::Segment(seg));
                }
            }
        }
        let tail = resampler.flush();
        for seg in segmenter.push(&tail) {
            let _ = self.stt.send(Job::Segment(seg));
        }
        if let Some(seg) = segmenter.finish() {
            let _ = self.stt.send(Job::Segment(seg));
        }
    }

    /// How many pieces the session has produced, once every segment
    /// sent so far is transcribed.
    fn flush(&self) -> usize {
        let (tx, done) = bounded(1);
        let _ = self.stt.send(Job::Flush(tx));
        done.recv().unwrap_or(0)
    }

    fn pause(&self, s: &mut Session) {
        let Some(live) = s.live.take() else { return };
        self.emit(Event::State(State::Finishing));
        self.emit(Event::Level(0.0));
        self.close_mic(live);
        self.emit(Event::Status("Transcribing the last words…".into()));
        self.flush();
        self.emit(Event::Status("Paused".into()));
        self.emit(Event::State(State::Paused));
    }

    /// Opens the mic again; false when it would not open.
    fn resume(&self, s: &mut Session) -> bool {
        match open_mic(&s.cfg) {
            Ok(live) => {
                self.emit(Event::Status(format!(
                    "Listening on {}",
                    live.capture.device_name
                )));
                s.live = Some(live);
                self.emit(Event::State(State::Listening));
                true
            }
            Err(e) => {
                log::warn!("could not resume: {e:?}");
                self.emit(Event::Error(e.to_string()));
                false
            }
        }
    }

    fn finish(&self, s: Session, reason: StopReason) {
        if let Some(live) = s.live {
            self.emit(Event::State(State::Finishing));
            self.emit(Event::Level(0.0));
            self.close_mic(live);
            self.emit(Event::Status("Transcribing the last words…".into()));
        }
        let heard_speech = self.flush() > 0;
        match reason {
            StopReason::Silence => {
                let secs = s.stop_after_secs;
                self.emit(Event::Status(format!(
                    "Stopped after {}:{:02} of silence",
                    secs / 60,
                    secs % 60
                )));
            }
            StopReason::Asked => self.emit(Event::Status("Stopped".into())),
            // The error already said what happened.
            StopReason::Failed => {}
        }
        self.emit(Event::Stopped {
            reason,
            heard_speech,
        });
        self.emit(Event::State(State::Idle));
    }

    fn summarize(&self, cfg: &Config, transcript: &str) {
        if transcript.trim().is_empty() {
            self.emit(Event::Error(
                "The transcript is empty. Record something first.".into(),
            ));
            return;
        }
        match llm::Request::from_config(cfg, transcript) {
            Ok(req) => {
                self.emit(Event::State(State::Summarizing));
                self.emit(Event::Status(format!("Asking {}…", req.model)));
                let started = Instant::now();
                match req.run() {
                    Ok(llm::Completion { text, usage }) => {
                        // Status first: the UI adds "copied" to it when
                        // the result goes to the clipboard. The model is
                        // named under the result.
                        self.emit(Event::Status(format!(
                            "Done in {:.1} s",
                            started.elapsed().as_secs_f32()
                        )));
                        self.emit(Event::Result { text, usage });
                    }
                    Err(e) => self.emit(Event::Error(e.to_string())),
                }
            }
            Err(e) => self.emit(Event::Error(e.to_string())),
        }
    }
}

/// Opens `cfg`'s microphone with a fresh resampler and segmenter.
fn open_mic(cfg: &Config) -> Result<Live, Error> {
    let capture = capture::start(&cfg.input_device)?;
    let resampler = To16k::new(capture.sample_rate)?;
    Ok(Live {
        capture,
        resampler,
        segmenter: Segmenter::new(smoothed(best_vad())),
        last_level: Instant::now(),
        last_quiet_report: 0,
    })
}
