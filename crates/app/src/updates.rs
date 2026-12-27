//! Looks for new versions and hands over to their installer.
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use velosonic_core::update::{self, Release};
use velosonic_core::{log, paths};
use windows_reactor::ComponentContext;

use crate::app::{Message, VeloSonic, background};
use crate::shell;
use crate::state::External;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// An app that is never closed asks again after this time.
const AGAIN: Duration = Duration::from_secs(24 * 60 * 60);

/// The Store updates its apps itself.
pub fn by_store() -> bool {
    paths::package().is_some()
}

#[derive(Default, PartialEq)]
pub enum UpdateState {
    #[default]
    Unknown,
    Checking,
    Current,
    CheckFailed,
    Found,
    /// In percent.
    Loading(u32),
    LoadFailed,
}

#[derive(Default)]
pub struct Updates {
    pub state: UpdateState,
    pub release: Option<Release>,
    /// The notice was closed; the settings still offer the update.
    pub hidden: bool,
    checked: Option<Instant>,
}

#[derive(Clone)]
pub enum UpdateStep {
    Check,
    Checked(bool, Arc<Result<Option<Release>, String>>),
    Install,
    Downloaded(Arc<Result<PathBuf, String>>),
    Hide,
    News,
    Automatic(bool),
}

impl VeloSonic {
    /// Asks by itself, now and then. Failing stays silent.
    pub fn look_for_update(&mut self, context: &ComponentContext<Self>) {
        let due = self.updates.checked.is_none_or(|at| at.elapsed() >= AGAIN);
        if due && self.settings.check_updates && !self.settings.offline && !by_store() {
            self.check_for_update(context, false);
        }
    }

    fn check_for_update(&mut self, context: &ComponentContext<Self>, asked: bool) {
        if matches!(
            self.updates.state,
            UpdateState::Checking | UpdateState::Loading(_)
        ) {
            return;
        }
        self.updates.checked = Some(Instant::now());
        self.updates.state = UpdateState::Checking;
        background(context, move || {
            let found = Arc::new(update::newer_than(VERSION));
            Message::Update(UpdateStep::Checked(asked, found))
        });
    }

    pub fn update_step(&mut self, context: &ComponentContext<Self>, step: UpdateStep) {
        match step {
            UpdateStep::Check => self.check_for_update(context, true),
            UpdateStep::Checked(asked, found) => {
                self.updates.state = match &*found {
                    Ok(Some(release)) => {
                        if self.updates.release.as_ref() != Some(release) {
                            self.updates.release = Some(release.clone());
                            self.updates.hidden = false;
                        }
                        UpdateState::Found
                    }
                    Ok(None) => {
                        self.updates.release = None;
                        UpdateState::Current
                    }
                    Err(error) => {
                        log::write(|| format!("[Update] Check failed: {error}"));
                        if self.updates.release.is_some() {
                            UpdateState::Found
                        } else if asked {
                            UpdateState::CheckFailed
                        } else {
                            UpdateState::Unknown
                        }
                    }
                };
            }
            UpdateStep::Install => self.load_update(context),
            UpdateStep::Downloaded(result) => {
                let started = result.as_ref().as_ref().map_err(String::clone);
                let started = started.and_then(|file| {
                    // It waits for this app to end and starts the new one.
                    let installer = Command::new(file)
                        .args(["/SILENT", "/NORESTART", "/UPDATE=1"])
                        .spawn();
                    installer.map_err(|e| e.to_string())
                });
                match started {
                    Ok(_) => shell::close(self.window),
                    Err(error) => {
                        log::write(|| format!("[Update] Failed: {error}"));
                        self.updates.state = UpdateState::LoadFailed;
                    }
                }
            }
            UpdateStep::Hide => self.updates.hidden = true,
            UpdateStep::News => {
                if let Some(release) = &self.updates.release {
                    shell::open_web(&release.page);
                }
            }
            UpdateStep::Automatic(on) => {
                // The switch also reports the state it is given.
                if self.settings.check_updates != on {
                    self.settings.check_updates = on;
                    self.settings.save();
                    self.look_for_update(context);
                }
            }
        }
    }

    fn load_update(&mut self, context: &ComponentContext<Self>) {
        let Some(release) = self.updates.release.clone() else {
            return;
        };
        if matches!(
            self.updates.state,
            UpdateState::Checking | UpdateState::Loading(_)
        ) {
            return;
        }
        self.updates.state = UpdateState::Loading(0);
        let events = self.events_in.clone();
        background(context, move || {
            let mut told = 0;
            let result = update::download(&release, &mut |done, total| {
                let percent = total.map_or(0, |total| (done * 100 / total.max(1)) as u32);
                if percent > told {
                    told = percent;
                    let _ = events.send(External::UpdateProgress(percent));
                }
            });
            Message::Update(UpdateStep::Downloaded(Arc::new(result)))
        });
    }

    pub fn update_progress(&mut self, percent: u32) {
        if let UpdateState::Loading(now) = &mut self.updates.state {
            *now = percent;
        }
    }
}
