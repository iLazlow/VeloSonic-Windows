//! Passwords live in the Windows Credential Manager, never in the database or settings file.
/// The app from the Store keeps its own, so that removing a server here does not log out there.
fn service() -> &'static str {
    match crate::paths::package() {
        Some(_) => "VeloSonicStore",
        None => "VeloSonicRust",
    }
}

fn entry(host: &str, username: &str) -> keyring::Result<keyring::Entry> {
    keyring::Entry::new(service(), &format!("{host}:{username}"))
}

pub fn save(host: &str, username: &str, password: &str) -> Result<(), String> {
    entry(host, username)
        .and_then(|e| e.set_password(password))
        .map_err(|e| e.to_string())
}

pub fn load(host: &str, username: &str) -> Option<String> {
    entry(host, username).ok()?.get_password().ok()
}

pub fn delete(host: &str, username: &str) {
    if let Ok(e) = entry(host, username) {
        let _ = e.delete_credential();
    }
}
