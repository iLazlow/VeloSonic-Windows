//! The log files and a look into the database.
use std::collections::BTreeMap;
use std::sync::Arc;

use velosonic_core::db::{Db, Row};
use velosonic_core::l10n::t;
use velosonic_core::log::{self, Session};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, w};
use windows_reactor::ComponentContext;

use crate::app::{Message, VeloSonic, background};
use crate::state::Page;

/// Rows of a table fetched at a time.
pub const ROWS: usize = 50;

#[derive(Clone, Copy)]
pub enum LogOption {
    Enabled,
    HideHost,
    HideUser,
    Memory,
    Radiant,
    RadiantTiming,
}

#[derive(Clone)]
pub enum DebugStep {
    Set(LogOption, bool),
    Refresh,
    /// Number of the reading, the sessions, whose lines these are, and the lines.
    LogRead(u64, Arc<Vec<Session>>, String, Arc<Vec<String>>),
    Filter(String),
    CopyShown,
    CopySession(String),
    Copied(Arc<String>),
    OpenFolder,
    FilterTables(String),
    /// The column by its place, and its new value.
    Cell(usize, String),
    StopEditing,
    TablesRead(Result<Arc<Vec<(String, i64)>>, String>),
    MoreRows,
    /// Table, the row they follow, and the rows.
    RowsRead(String, i64, Result<Vec<Row>, String>),
}

#[derive(Default)]
pub struct Debug {
    /// The latest first.
    pub sessions: Arc<Vec<Session>>,
    /// The session the lines are from.
    pub session: String,
    lines: Arc<Vec<String>>,
    /// Counts readings; only the latest is shown.
    reading: u64,
    pub filter: String,
    /// The lines that match the filter.
    pub shown: Arc<Vec<String>>,
    pub tables: Option<Arc<Vec<(String, i64)>>>,
    pub table_filter: String,
    pub table: String,
    pub rows: Arc<Vec<Row>>,
    /// Changed values of the open row, by the place of their columns, while it can be edited.
    pub edit: Option<BTreeMap<usize, String>>,
    pub more_rows: bool,
    loading: bool,
}

/// Text boxes turn every line break into a carriage return.
fn plain_breaks(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

fn matching(lines: &Arc<Vec<String>>, filter: &str) -> Arc<Vec<String>> {
    let wanted = filter.trim().to_lowercase();
    if wanted.is_empty() {
        return lines.clone();
    }
    let found = lines.iter().filter(|l| l.to_lowercase().contains(&wanted));
    Arc::new(found.cloned().collect())
}

impl VeloSonic {
    pub fn debug_step(&mut self, context: &ComponentContext<Self>, step: DebugStep) {
        match step {
            DebugStep::Set(option, on) => {
                let settings = &mut self.settings;
                let value = match option {
                    LogOption::Enabled => &mut settings.log,
                    LogOption::HideHost => &mut settings.log_hide_host,
                    LogOption::HideUser => &mut settings.log_hide_user,
                    LogOption::Memory => &mut settings.log_memory,
                    LogOption::Radiant => &mut settings.log_radiant,
                    LogOption::RadiantTiming => &mut settings.log_radiant_timing,
                };
                if *value != on {
                    *value = on;
                    self.save_settings();
                    if matches!(option, LogOption::Enabled) {
                        self.note_start();
                        self.read_log(context, None);
                    }
                }
            }
            DebugStep::Refresh => {
                let session = match self.page() {
                    Page::Log(name) => Some(name.clone()),
                    _ => None,
                };
                self.read_log(context, session);
            }
            DebugStep::LogRead(reading, ..) if reading != self.debug.reading => {}
            DebugStep::LogRead(_, sessions, session, lines) => {
                let debug = &mut self.debug;
                debug.sessions = sessions;
                debug.shown = matching(&lines, &debug.filter);
                debug.lines = lines;
                debug.session = session;
                self.revision += 1;
            }
            DebugStep::Filter(text) => {
                if self.debug.filter != text {
                    self.debug.shown = matching(&self.debug.lines, &text);
                    self.debug.filter = text;
                    self.revision += 1;
                }
            }
            DebugStep::CopyShown => {
                let text = self.debug.shown.join("\r\n");
                self.copy(&text);
            }
            DebugStep::CopySession(name) => background(context, move || {
                let text = log::read(&name).join("\r\n");
                Message::Debug(DebugStep::Copied(Arc::new(text)))
            }),
            DebugStep::Copied(text) => self.copy(&text),
            DebugStep::OpenFolder => {
                let folder = HSTRING::from(log::folder().as_os_str());
                unsafe {
                    ShellExecuteW(None, w!("open"), &folder, None, None, SW_SHOWNORMAL);
                }
            }
            DebugStep::FilterTables(text) => self.debug.table_filter = text,
            DebugStep::Cell(place, value) => {
                let before = self.open_row().and_then(|row| row.cells.get(place));
                let Some((_, before)) = before.cloned() else {
                    return;
                };
                let same =
                    plain_breaks(before.as_deref().unwrap_or_default()) == plain_breaks(&value);
                if let Some(edit) = &mut self.debug.edit {
                    if same {
                        edit.remove(&place);
                    } else {
                        edit.insert(place, value);
                    }
                }
            }
            DebugStep::StopEditing => self.debug.edit = None,
            DebugStep::TablesRead(Ok(tables)) => {
                self.debug.tables = Some(tables);
                self.revision += 1;
            }
            DebugStep::TablesRead(Err(e)) => {
                self.debug.tables = Some(Arc::default());
                self.notice = Some(e);
            }
            DebugStep::MoreRows => self.read_rows(context),
            DebugStep::RowsRead(table, after, result) => {
                let debug = &mut self.debug;
                // Another table may have been opened meanwhile.
                if debug.table != table || after != debug.rows.last().map_or(0, |r| r.id) {
                    return;
                }
                debug.loading = false;
                match result {
                    Ok(rows) => {
                        debug.more_rows = rows.len() == ROWS;
                        Arc::make_mut(&mut debug.rows).extend(rows);
                    }
                    Err(e) => {
                        debug.more_rows = false;
                        self.notice = Some(e);
                    }
                }
                self.revision += 1;
            }
        }
    }

    /// Reads this session, or else the running one.
    pub fn read_log(&mut self, context: &ComponentContext<Self>, session: Option<String>) {
        self.debug.reading += 1;
        let reading = self.debug.reading;
        background(context, move || {
            let sessions = log::sessions();
            let current = || sessions.iter().find(|s| s.current).map(|s| s.name.clone());
            let session = session.or_else(current).unwrap_or_default();
            let lines = if session.is_empty() {
                Vec::new()
            } else {
                log::read(&session)
            };
            Message::Debug(DebugStep::LogRead(
                reading,
                Arc::new(sessions),
                session,
                Arc::new(lines),
            ))
        });
    }

    pub fn open_log(&mut self, context: &ComponentContext<Self>, session: Option<String>) {
        self.debug.filter.clear();
        self.debug.lines = Arc::default();
        self.debug.shown = Arc::default();
        self.debug.session.clear();
        self.read_log(context, session);
    }

    pub fn clear_logs(&mut self, context: &ComponentContext<Self>) {
        log::clear();
        self.note_start();
        self.open_log(context, None);
    }

    /// What every session begins with.
    pub fn note_start(&self) {
        log::write(|| {
            let hidden = self.servers.iter().filter(|s| !s.visible).count();
            format!(
                "[App] VeloSonic {} on Windows, {} servers ({hidden} hidden), {} songs, \
                 {} downloads, offline: {}",
                env!("CARGO_PKG_VERSION"),
                self.servers.len(),
                self.library.tracks.len(),
                self.downloads.len(),
                self.settings.offline
            )
        });
    }

    pub fn read_tables(&mut self, context: &ComponentContext<Self>) {
        self.debug.tables = None;
        self.debug.table_filter.clear();
        background(context, || {
            let tables = Db::open().and_then(|db| db.tables());
            Message::Debug(DebugStep::TablesRead(
                tables.map(Arc::new).map_err(|e| e.to_string()),
            ))
        });
    }

    pub fn open_table(&mut self, context: &ComponentContext<Self>, table: String) {
        self.debug.table = table;
        self.debug.rows = Arc::default();
        self.debug.more_rows = false;
        self.debug.loading = false;
        self.read_rows(context);
    }

    /// The row whose page is open.
    fn open_row(&self) -> Option<&Row> {
        let Page::TableRow(table, id) = self.page() else {
            return None;
        };
        let rows = self.debug.rows.iter();
        rows.filter(|_| self.debug.table == *table)
            .find(|r| r.id == *id)
    }

    pub fn edit_row(&mut self) {
        if self.open_row().is_some() {
            self.debug.edit = Some(BTreeMap::new());
        }
    }

    /// Writes the changed values. Runs on the UI thread, so that nothing else changes the
    /// library meanwhile.
    pub fn save_row(&mut self, context: &ComponentContext<Self>) {
        if !self.can_import() {
            self.notice = Some(t("sync.live_activity.title").into());
            return;
        }
        let (Some(row), Some(edit)) = (self.open_row(), &self.debug.edit) else {
            return;
        };
        let id = row.id;
        let changes: Vec<(String, String)> = edit
            .iter()
            .filter_map(|(place, value)| Some((row.cells.get(*place)?.0.clone(), value)))
            .map(|(column, value)| (column, plain_breaks(value)))
            .collect();
        let table = self.debug.table.clone();
        if let Err(e) = self.db.change_row(&table, id, &changes) {
            self.notice = Some(e);
            return;
        }
        log::write(|| format!("[Database] changed {} values in {table}", changes.len()));
        self.debug.edit = None;
        self.notice = None;
        let fresh = self.db.rows(&table, id - 1, 1).unwrap_or_default();
        for new in fresh.into_iter().filter(|r| r.id == id) {
            let rows = Arc::make_mut(&mut self.debug.rows);
            if let Some(old) = rows.iter_mut().find(|r| r.id == id) {
                *old = new;
            }
        }
        self.reload_servers();
        self.reload_library();
        self.reload_analysis();
        self.reload_lyrics_sync();
        self.show_cached_remote();
        self.load_remote(context);
        self.revision += 1;
    }

    fn read_rows(&mut self, context: &ComponentContext<Self>) {
        if std::mem::replace(&mut self.debug.loading, true) {
            return;
        }
        let table = self.debug.table.clone();
        let after = self.debug.rows.last().map_or(0, |r| r.id);
        background(context, move || {
            let rows = Db::open().and_then(|db| db.rows(&table, after, ROWS));
            Message::Debug(DebugStep::RowsRead(
                table,
                after,
                rows.map_err(|e| e.to_string()),
            ))
        });
    }
}
