//! Sharing, the shares a user has made, and the page of one server.
use std::time::Duration;

use velosonic_core::api::{Client, ServerInfo};
use velosonic_core::db::Counts;
use velosonic_core::l10n::t;
pub use velosonic_core::links::Kind as ShareKind;
use velosonic_core::models::*;
use velosonic_core::{links, secrets};
use windows_reactor::{ComponentContext, ComponentTimer};

use crate::app::{Message, SyncKind, VeloSonic, background};
use crate::state::{Dialog, LoginForm, Page};
use crate::{clipboard, dates};

/// How long a link works, in the order of the choice.
pub const EXPIRY: [&str; 4] = [
    "common.status.never",
    "share.seven_days",
    "share.thirty_days",
    "common.label.custom",
];

#[derive(Clone)]
pub struct ShareForm {
    pub server: i64,
    pub kind: ShareKind,
    pub id: String,
    pub name: String,
    pub description: String,
    /// Index into [`EXPIRY`].
    pub expiry: usize,
    /// The chosen last day, `yyyy-MM-dd`.
    pub until: String,
    pub downloads: bool,
}

impl ShareForm {
    pub fn new(server: i64, kind: ShareKind, id: String, name: String) -> Self {
        Self {
            server,
            kind,
            id,
            name,
            description: String::new(),
            expiry: 0,
            until: dates::in_days(7),
            downloads: false,
        }
    }

    /// Milliseconds since 1970.
    fn expires(&self) -> Option<i64> {
        const DAY: i64 = 24 * 60 * 60 * 1000;
        match self.expiry {
            1 => Some(dates::now_millis() + 7 * DAY),
            2 => Some(dates::now_millis() + 30 * DAY),
            // The chosen day still counts.
            3 => dates::noon_millis(&self.until).map(|noon| noon + DAY / 2 - 1000),
            _ => None,
        }
    }
}

#[derive(Clone)]
pub enum ShareEdit {
    /// Whether to give a `velosonic://` link. Remembered, as on iOS.
    AppLink(bool),
    Description(String),
    Expiry(usize),
    Until(String),
    Downloads(bool),
}

/// What is known about the server whose page is open.
#[derive(Default)]
pub struct ServerDetail {
    pub id: i64,
    pub counts: Counts,
    /// `None` until the first answer.
    pub online: Option<bool>,
    pub info: ServerInfo,
    pub admin: bool,
    pub scan: Option<ScanStatus>,
    pub playing: Vec<NowPlaying>,
    /// A scan was asked for and has not been answered yet.
    pub starting: bool,
    /// Runs until the next look at the server.
    timer: Option<ComponentTimer>,
    /// Counts visits; the polling of an earlier one ends.
    visit: u64,
}

/// One look at the server.
#[derive(Clone)]
pub struct ServerLook {
    info: Option<ServerInfo>,
    admin: bool,
    scan: Option<ScanStatus>,
    playing: Vec<NowPlaying>,
}

#[derive(Clone)]
pub enum ServerStep {
    /// Time to look again.
    Look,
    Looked(u64, Box<ServerLook>),
    /// Asks for a scan; `true` reads every file again.
    Scan(bool),
    ScanStarted(u64, Result<ScanStatus, String>),
    Edit(i64),
}

fn look(client: &Client, admin: bool) -> ServerLook {
    let info = client.ping().ok();
    let admin = admin || info.is_some() && client.is_admin().unwrap_or(false);
    // Only administrators see more than themselves, and only they may scan.
    let ask = admin && info.is_some();
    ServerLook {
        scan: ask.then(|| client.scan_status().ok()).flatten(),
        playing: ask
            .then(|| client.now_playing().ok())
            .flatten()
            .unwrap_or_default(),
        info,
        admin,
    }
}

impl VeloSonic {
    // ---- shares ---------------------------------------------------------

    pub fn share_edited(&mut self, edit: ShareEdit) {
        if let ShareEdit::AppLink(on) = edit {
            if self.settings.share_app_link != on {
                self.settings.share_app_link = on;
                self.settings.save();
            }
            return;
        }
        let Some(Dialog::Share(form)) = &mut self.dialog else {
            return;
        };
        match edit {
            ShareEdit::Description(text) => form.description = text,
            ShareEdit::Expiry(index) => form.expiry = index,
            ShareEdit::Until(date) => form.until = date,
            ShareEdit::Downloads(on) => form.downloads = on,
            ShareEdit::AppLink(_) => {}
        }
    }

    pub fn create_share(&mut self, context: &ComponentContext<Self>, form: ShareForm) {
        if self.settings.share_app_link {
            // The app needs no public access, so none is created.
            if let Some(server) = self.servers.iter().find(|s| s.id == form.server) {
                self.copy(&links::write(&server.host, form.kind, &form.id));
            }
            return;
        }
        if !self.online() {
            return;
        }
        let Some((client, host, user)) = self.account(form.server) else {
            return;
        };
        let expires = form.expires();
        background(context, move || {
            let password = secrets::load(&host, &user).unwrap_or_default();
            let share = client
                .create_share(
                    &password,
                    &form.id,
                    form.description.trim(),
                    expires,
                    form.downloads,
                )
                .map_err(|e| e.to_string());
            Message::Shared(Box::new(share))
        });
    }

    pub fn shared(&mut self, context: &ComponentContext<Self>, share: Result<Share, String>) {
        match share {
            Ok(share) if share.url.starts_with("http") => {
                // Another dialog opened meanwhile is not taken away.
                if self.dialog.is_none() {
                    self.dialog = Some(Dialog::Shared(Box::new(share)));
                } else {
                    self.copy(&share.url);
                }
                if *self.page() == Page::Shares {
                    self.load_shares(context);
                }
            }
            Ok(_) => self.notice = Some(t("share.invalid_url").into()),
            Err(e) => self.notice = Some(format!("{} ({e})", t("share.create_failed"))),
        }
    }

    pub fn copy(&mut self, text: &str) {
        if let Err(e) = clipboard::set_text(self.window, text) {
            self.notice = Some(e.message().to_string());
        }
    }

    pub fn load_shares(&mut self, context: &ComponentContext<Self>) {
        let clients = self.visible_clients();
        if !self.online() {
            self.shares = Some(Vec::new());
            return;
        }
        background(context, move || {
            let mut shares = Vec::new();
            let mut error = None;
            for client in &clients {
                match client.shares() {
                    Ok(mut own) => {
                        own.sort_by(|a, b| b.created.cmp(&a.created));
                        shares.extend(own);
                    }
                    Err(e) => error = Some(e.to_string()),
                }
            }
            Message::SharesLoaded(shares, error)
        });
    }

    // ---- one server -----------------------------------------------------

    /// The page of a server was opened.
    pub fn visit_server(&mut self, context: &ComponentContext<Self>, id: i64) {
        let visit = self.server_detail.visit + 1;
        self.server_detail = ServerDetail {
            id,
            visit,
            counts: self.db.counts(id).unwrap_or_default(),
            ..ServerDetail::default()
        };
        self.look_at_server(context);
    }

    fn look_at_server(&self, context: &ComponentContext<Self>) {
        let detail = &self.server_detail;
        let Some(client) = self.client(detail.id).cloned() else {
            return;
        };
        if self.settings.offline {
            return;
        }
        let (visit, admin) = (detail.visit, detail.admin);
        background(context, move || {
            let look = Box::new(look(&client, admin));
            Message::Server(ServerStep::Looked(visit, look))
        });
    }

    pub fn server_step(&mut self, context: &ComponentContext<Self>, step: ServerStep) {
        match step {
            ServerStep::Look => {
                self.server_detail.timer = None;
                if *self.base_page() == Page::Server(self.server_detail.id) {
                    self.look_at_server(context);
                }
            }
            ServerStep::Looked(visit, look) => {
                let shown = *self.base_page() == Page::Server(self.server_detail.id);
                let detail = &mut self.server_detail;
                // Leaving the page ends the polling.
                if visit != detail.visit || !shown {
                    return;
                }
                let online = look.info.is_some();
                detail.online = Some(online);
                if let Some(info) = look.info {
                    detail.info = info;
                    detail.admin = look.admin;
                    detail.scan = look.scan.or(detail.scan.take());
                }
                detail.playing = look.playing;
                let scanning = detail.scan.as_ref().is_some_and(|s| s.scanning);
                // Without admin rights nothing on the page changes by itself.
                let wait = match (online, detail.admin) {
                    (true, true) if scanning => 2,
                    (true, true) => 5,
                    _ => 30,
                };
                let next = Message::Server(ServerStep::Look);
                let timer = context.set_timeout(Duration::from_secs(wait), next);
                self.server_detail.timer = Some(timer);
            }
            ServerStep::Scan(full) => {
                if !self.online() || self.server_detail.starting {
                    return;
                }
                let Some(client) = self.client(self.server_detail.id).cloned() else {
                    return;
                };
                self.server_detail.starting = true;
                let visit = self.server_detail.visit;
                background(context, move || {
                    let result = client.start_scan(full).map_err(|e| e.to_string());
                    Message::Server(ServerStep::ScanStarted(visit, result))
                });
            }
            ServerStep::ScanStarted(visit, result) => {
                let current = visit == self.server_detail.visit;
                if current {
                    self.server_detail.starting = false;
                }
                match result {
                    Ok(scan) if current => self.server_detail.scan = Some(scan),
                    Ok(_) => {}
                    Err(e) => self.notice = Some(e),
                }
            }
            ServerStep::Edit(id) => {
                if !self.online() {
                    return;
                }
                if let Some(server) = self.servers.iter().find(|s| s.id == id) {
                    self.login = LoginForm {
                        editing: Some(id),
                        // There is a client only with a stored password.
                        has_password: self.clients.contains_key(&id),
                        name: server.name.clone(),
                        host: server.host.clone(),
                        username: server.username.clone(),
                        ..LoginForm::default()
                    };
                    self.pages.push(Page::Login);
                }
            }
        }
    }

    /// The changed address or account works; the library stays, as it hangs on the number.
    pub fn server_changed(&mut self, context: &ComponentContext<Self>, server: &Server) {
        let old = self.servers.iter().find(|s| s.id == server.id).cloned();
        if let Err(e) = self.db.update_server(server) {
            self.login.busy = false;
            self.login.error = Some(e.to_string());
            return;
        }
        if let Some(old) = old
            && (&old.host, &old.username) != (&server.host, &server.username)
        {
            secrets::delete(&old.host, &old.username);
            // Ratings belong to the account.
            let _ = self.db.forget_sync(server.id);
        }
        self.login = LoginForm::default();
        self.reload_servers();
        self.more = crate::more::More::default();
        self.forget_answers();
        // With a password, the server's songs can be asked for.
        self.count_analysis();
        self.count_lyrics();
        self.pages.retain(|p| *p != Page::Login);
        self.open(context, Page::Server(server.id));
        self.load_remote(context);
        self.start_sync(context, SyncKind::Asked);
    }
}
