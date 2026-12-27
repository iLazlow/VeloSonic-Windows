#![windows_subsystem = "windows"]

mod analysis;
mod app;
mod clipboard;
mod collections;
mod composition;
mod dates;
mod debug;
mod file_dialog;
mod kept;
mod links;
mod lyrics_sync;
mod media;
mod memo;
mod more;
mod motion;
mod playlist_adds;
mod playlist_tools;
mod resume;
mod search;
mod server_tools;
mod shell;
mod state;
mod transfers;
mod ui;
mod updates;
mod upkeep;

use windows_reactor::{App, WindowPolicy};

fn main() {
    velosonic_core::log::watch_panics();
    velosonic_core::log::watch_memory();
    // Two of them would overwrite each other's files. A running app also opens the link.
    if shell::runs_already(shell::launch_link().as_deref()) {
        return;
    }
    shell::register_app();
    windows_reactor::set_right_to_left(velosonic_core::l10n::right_to_left());
    let policy = WindowPolicy::new()
        .title("VeloSonic")
        .client_size(1280.0, 820.0)
        .minimum_client_size(820.0, 560.0);
    App::run_component_with_policy::<app::VeloSonic>((), policy).unwrap();
}
