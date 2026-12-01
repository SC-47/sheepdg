use crossterm::event::{KeyEvent, KeyModifiers};

use crate::{
    description::{Hit, Job, Update},
    i18n::text,
    Paths, SessionKey,
};

use super::{Action, App, Focus, Shortcut, TextInput};

pub(super) enum Description {
    Input(TextInput),
    Working {
        query: String,
        job: Job,
        stage: &'static str,
    },
    Results {
        query: String,
        hits: Vec<Hit>,
    },
}

impl App {
    pub(super) fn edit_description(&mut self) {
        self.editing = false;
        self.status = None;
        self.opened = None;
        self.preserve_selection(|app| {
            app.description = Some(Description::Input(TextInput::new(String::new())))
        });
    }

    pub(super) fn description_key(
        &mut self,
        event: KeyEvent,
        shortcut: Option<Shortcut>,
    ) -> Option<Action> {
        if event
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
        {
            return None;
        }
        let Some(Description::Input(input)) = &mut self.description else {
            return None;
        };
        match shortcut {
            Some(Shortcut::Escape) => self.description = None,
            Some(Shortcut::Enter) if !input.value.trim().is_empty() => {
                let query = input.value.trim().to_owned();
                self.description = None;
                return Some(Action::Describe(query));
            }
            _ => input.key(event.code, shortcut),
        }
        None
    }

    pub(super) fn dismiss_description(&mut self) -> bool {
        if self.description.is_none() {
            return false;
        }
        let working = self.description_working();
        self.preserve_selection(|app| app.description = None);
        if working {
            self.status(text::DESCRIPTION_CANCELED.get(self.language).into());
        }
        true
    }

    pub fn start_description(&mut self, paths: Paths, query: String) {
        let job = Job::start(paths, query.clone());
        self.description = Some(Description::Working {
            query,
            job,
            stage: text::DESCRIPTION_EXPANDING.get(self.language),
        });
    }

    pub fn description_working(&self) -> bool {
        matches!(self.description, Some(Description::Working { .. }))
    }

    pub fn poll_description(&mut self) -> bool {
        let Some(Description::Working { job, stage, query }) = &mut self.description else {
            return false;
        };
        let mut changed = false;
        while let Ok(update) = job.updates.try_recv() {
            changed = true;
            match update {
                Update::Searching => *stage = text::DESCRIPTION_SEARCHING.get(self.language),
                Update::Ranking => *stage = text::DESCRIPTION_RANKING.get(self.language),
                Update::Done(result) => {
                    match result {
                        Ok(hits) => {
                            self.description = Some(Description::Results {
                                query: query.clone(),
                                hits,
                            });
                            self.selected = 0;
                            self.preview_back = 0;
                            if self.focus != Focus::Terminal {
                                self.opened = None;
                            }
                        }
                        Err(error) => {
                            self.description = None;
                            self.status(self.language.error(error.as_ref()));
                        }
                    }
                    return true;
                }
            }
        }
        changed
    }

    pub(super) fn description_line(&self) -> Option<String> {
        Some(match self.description.as_ref()? {
            Description::Input(input) => {
                let (before, after) = input.value.split_at(input.cursor);
                text::description_input(before, after).get(self.language)
            }
            Description::Working { query, stage, .. } => {
                text::description_stage(stage, query).get(self.language)
            }
            Description::Results { query, .. } => {
                text::description_results(query).get(self.language)
            }
        })
    }

    pub(super) fn description_reason(&self, key: &SessionKey) -> Option<&str> {
        let Some(Description::Results { hits, .. }) = &self.description else {
            return None;
        };
        hits.iter()
            .find(|hit| &hit.key == key)
            .map(|hit| hit.reason.as_str())
    }
}
