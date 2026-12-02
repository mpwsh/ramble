//! Settings → Prompts: the list, the editor below it, adding, deleting
//! and restoring the built-ins. `impl App` continued from `main.rs`.

use ramble_core::Prompt;
use slint::{Model, ModelRc, StandardListViewItem, VecModel};

use crate::App;

impl App {
    // ── Settings → Prompts ──

    /// "Edit" beside the Prompt picker: Settings → Prompts, with the
    /// picked prompt open. Unsaved edits on the page stay; the prompt is
    /// found in them by name.
    pub(crate) fn edit_prompt(&mut self) {
        self.ui.set_settings_tab(2);
        self.ui.set_settings_open(true);
        self.settings_opened();
        let i = self
            .draft
            .prompts
            .iter()
            .position(|p| p.name == self.cfg.prompt)
            .unwrap_or(0);
        self.show_prompt_editor(i as i32);
    }

    /// The prompt list on the settings page, from the draft.
    pub(crate) fn show_prompt_list(&self) {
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
    pub(crate) fn show_prompt_editor(&mut self, index: i32) {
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
    pub(crate) fn prompt_edited(&mut self) {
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
        self.show_dirty();
    }

    pub(crate) fn prompt_add(&mut self) {
        let name = self.draft.unused_prompt_name("New prompt");
        self.draft.prompts.push(Prompt {
            name,
            text: String::new(),
        });
        self.show_prompt_list();
        self.show_prompt_editor(self.draft.prompts.len() as i32 - 1);
        self.show_dirty();
    }

    /// Deletes the prompt in the editor. One always stays.
    pub(crate) fn prompt_delete(&mut self) {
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
        self.show_dirty();
    }

    /// Puts the built-in prompts back as they came: edited ones get
    /// their text back, deleted ones return at the end. Prompts of your
    /// own stay. Discard changes undoes it.
    pub(crate) fn prompts_restore(&mut self) {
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
        self.show_dirty();
        if self.ui.get_settings_dirty() {
            self.note("Built-in prompts restored. Save to keep them");
        } else {
            self.note("The built-in prompts are already as they came");
        }
    }

    /// Before saving: every prompt has a name, and no two share one.
    pub(crate) fn tidy_prompt_names(&mut self) {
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
}
