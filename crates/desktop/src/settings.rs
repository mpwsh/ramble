//! The settings sheet (General, Recording, Models; Prompts is in
//! `prompts.rs`) and the model picker in the result's header: filling
//! the sheet from the draft, reading it back, saving or cancelling, and
//! looking for a local server. `impl App` continued from `main.rs`.
//!
//! The sheet is the only place the draft is edited, and it closes two
//! ways: Save, which writes the draft, and Cancel, which drops it. So
//! no edit outlives the sheet half-kept.

use std::str::FromStr;

use global_hotkey::hotkey::HotKey;
use ramble_core::config::MIN_SILENCE_STOP_SECS;
use ramble_core::{HotkeyMode, Provider, SpeechModel, Theme, capture, llm, models};
use slint::{ModelRc, VecModel};

use crate::{App, SpeechModelOnDisk, short_label, shortcut, strings, with_app};

impl App {
    // ── Settings page ──

    /// The speech model section: the model picked above the transcript
    /// (is it on disk, and how big), then every model on disk, each with
    /// its bin.
    pub(crate) fn show_speech_model(&self) {
        let model = self.cfg.speech_model;
        let ready = models::ready(model);
        self.ui.set_speech_model_name(model.name().into());
        self.ui.set_speech_model_ready(ready);
        let on_disk: Vec<SpeechModelOnDisk> = SpeechModel::ALL
            .iter()
            .enumerate()
            .filter(|&(_, &m)| models::on_disk(m))
            .map(|(i, &m)| {
                let mb = models::disk_usage(m) / 1_000_000;
                SpeechModelOnDisk {
                    model: i32::try_from(i).expect("two models"),
                    name: m.name().into(),
                    size: if models::ready(m) {
                        format!("{mb} MB")
                    } else {
                        format!("Partly downloaded · {mb} MB")
                    }
                    .into(),
                    // "1 GB" never breaks between the two.
                    download_size: m.download_size().replace(' ', "\u{a0}").into(),
                }
            })
            .collect();
        self.ui
            .set_speech_models_on_disk(ModelRc::new(VecModel::from(on_disk)));
        // Decimal megabytes, the unit of the "about 670 MB" below: the two
        // lines describe the same files and should not disagree by 30.
        let mb = models::disk_usage(model) / 1_000_000;
        self.ui.set_speech_model_status(
            if ready {
                format!("Downloaded · {mb} MB")
            } else {
                format!(
                    "Not downloaded. It downloads on your first recording, or now: about {}",
                    model.download_size()
                )
            }
            .into(),
        );
    }

    pub(crate) fn refresh_devices(&mut self) {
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

    pub(crate) fn fill_settings_page(&mut self) {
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
        // What the page reads as when nothing has been changed: later
        // reads are compared with it (`settings_opened`).
        self.read_settings_page();
        self.page_saved = self.draft.clone();
        self.show_dirty();
    }

    /// A field on the sheet changed (the window's `changed` handlers).
    /// News about an earlier state of the sheet ("Built-in prompts
    /// restored") goes; why it could not be saved stays until it can.
    pub(crate) fn settings_edited(&mut self) {
        self.read_settings_page();
        if !self.ui.get_settings_note_is_error() {
            self.note("");
        }
        self.show_dirty();
    }

    /// Save is on while the sheet differs from what's saved.
    pub(crate) fn show_dirty(&self) {
        self.ui.set_settings_dirty(self.draft != self.page_saved);
    }

    /// The sheet came up (the gear, Edit prompts, Set up a model). It
    /// starts as saved: the last one closed with Save or Cancel.
    pub(crate) fn settings_opened(&mut self) {
        self.read_settings_page();
        self.refresh_devices();
        self.show_speech_model();
        self.note("");
        self.show_dirty();
    }

    pub(crate) fn show_provider_fields(&self) {
        let p = self.draft.provider;
        let s = self.draft.provider_settings(p);
        self.ui.set_api_key(s.api_key.clone().into());
        // An example of the format.
        self.ui.set_api_key_placeholder(
            match p {
                Provider::Anthropic => "sk-ant-…",
                Provider::Google => "AIza…",
                Provider::OpenAi | Provider::DeepSeek => "sk-…",
                Provider::Local => "",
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
    pub(crate) fn read_settings_page(&mut self) {
        let ui = &self.ui;
        let p = self.draft.provider;
        let s = self.draft.provider_settings_mut(p);
        s.api_key = ui.get_api_key().trim().to_owned();
        s.model = ui.get_model().trim().to_owned();
        if p == Provider::Local {
            // The page shows the default address when none is saved, and
            // shows any address without its last slash. Reading that back
            // is not an edit: keep the saved spelling unless the address
            // itself changed, or Save lights up over nothing.
            let typed = ui.get_server_url().trim().to_owned();
            s.base_url = if typed.trim_end_matches('/') == self.page_saved.base_url(p) {
                self.page_saved.provider_settings(p).base_url.clone()
            } else {
                typed
            };
        }
        let d = &mut self.draft;
        d.silence_stop_secs = u32::try_from(ui.get_silence_secs())
            .unwrap_or(MIN_SILENCE_STOP_SECS)
            .clamp(MIN_SILENCE_STOP_SECS, 1800);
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

    pub(crate) fn provider_switched(&mut self, index: i32) {
        self.read_settings_page();
        self.draft.provider = usize::try_from(index)
            .ok()
            .and_then(|i| Provider::ALL.get(i).copied())
            .unwrap_or_default();
        self.show_provider_fields();
        self.ui.set_model_error("".into());
        self.note("");
        self.show_dirty();
    }

    pub(crate) fn fetch_models(&mut self) {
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

    pub(crate) fn models_fetched(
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
            // The window opens them as a dialogue to choose from.
            Ok(models) => {
                self.ui.set_model_error("".into());
                self.ui.set_model_choices(strings(models));
            }
            // Shown on the settings sheet itself: `to_string()`, which
            // says no "in Settings".
            Err(e) => self.ui.set_model_error(e.to_string().into()),
        }
    }

    pub(crate) fn save_settings(&mut self) {
        self.read_settings_page();
        self.ui.set_shortcut_error("".into());
        if !self.draft.hotkey.is_empty()
            && let Err(e) = HotKey::from_str(&self.draft.hotkey)
        {
            log::info!("shortcut {:?}: {e}", self.draft.hotkey);
            self.ui.set_shortcut_error(
                "Shortcut not recognized. Click the field and press the keys again.".into(),
            );
            // Where the field is: the note says what to fix, the tab
            // shows it.
            self.ui.set_settings_tab(1);
            self.note_error("Not saved. Fix the shortcut, then save.");
            return;
        }
        self.tidy_prompt_names();
        // The record page's choices are saved as they change; keep them.
        self.draft.translate_to.clone_from(&self.cfg.translate_to);
        self.draft.speech_model = self.cfg.speech_model;
        self.draft.spoken_language = self.cfg.spoken_language;
        let hotkey_changed =
            self.draft.hotkey != self.cfg.hotkey || self.draft.hotkey_mode != self.cfg.hotkey_mode;
        self.cfg = self.draft.clone();
        self.page_saved = self.draft.clone();
        self.show_dirty();
        self.show_mic();
        match self.save_config() {
            // Saved: the sheet closes, and the record page says so
            // unless it has something of its own to say.
            Ok(()) => {
                let path = ramble_core::Config::path()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default();
                log::info!("settings saved to {path}");
                self.note("");
                self.ui.set_settings_open(false);
                if self.phase == ramble_core::State::Idle {
                    self.set_status("Settings saved");
                }
            }
            // In use, but not on disk: the sheet stays, saying why.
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

    /// Cancel: the sheet goes back to what is saved (the window closes
    /// it).
    pub(crate) fn revert_settings(&mut self) {
        self.draft = self.cfg.clone();
        self.fill_settings_page();
        self.ui.set_model_error("".into());
        self.ui.set_shortcut_error("".into());
        self.note("");
    }

    /// A line of news at the top of the settings sheet.
    pub(crate) fn note(&self, text: &str) {
        self.ui.set_settings_note(text.into());
        self.ui.set_settings_note_is_error(false);
    }

    pub(crate) fn note_error(&self, text: &str) {
        self.ui.set_settings_note(text.into());
        self.ui.set_settings_note_is_error(true);
    }

    // ── Model picker, in the result's header ──

    /// Lists what can write the result now: each service with a key, at
    /// its chosen model, and each model the local server has, when it
    /// answered. The chosen one stays listed even when it can't run, so
    /// the picker never shows something else as chosen.
    pub(crate) fn refresh_picker(&mut self) {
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

    /// Picked in the record page's status bar: the mic the next recording
    /// uses. Saved at once, like the prompt and the language; the
    /// settings sheet shows the same choice.
    pub(crate) fn mic_picked(&mut self, index: i32) {
        let device = usize::try_from(index)
            .ok()
            .and_then(|i| i.checked_sub(1))
            .and_then(|i| self.devices.get(i).cloned())
            .unwrap_or_default();
        for cfg in [&mut self.cfg, &mut self.draft, &mut self.page_saved] {
            cfg.input_device.clone_from(&device);
        }
        if let Err(e) = self.save_config() {
            log::warn!("saving settings: {e:?}");
        }
        self.refresh_devices();
        self.show_mic();
    }

    /// Picked in the result's header: that provider and model write the next
    /// result. Saved at once, like the prompt and the language.
    pub(crate) fn model_picked(&mut self, index: i32) {
        let Some((provider, model)) = usize::try_from(index)
            .ok()
            .and_then(|i| self.picker.get(i).cloned())
        else {
            return;
        };
        for cfg in [&mut self.cfg, &mut self.draft, &mut self.page_saved] {
            cfg.provider = provider;
            cfg.provider_settings_mut(provider).model.clone_from(&model);
        }
        if let Err(e) = self.save_config() {
            log::warn!("saving settings: {e:?}");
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
    pub(crate) fn check_local(&mut self) {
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
}
