//! Hands the Radiant Lyrics credentials to the compiler. They live in `secrets.env` at the
//! workspace root, which is not committed; without them the app builds and the server refuses
//! the calls.
fn main() {
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../secrets.env");
    println!("cargo:rerun-if-changed={}", file.display());
    let content = std::fs::read_to_string(&file).unwrap_or_default();
    for (name, target) in [
        ("RL_API_ID", "VELOSONIC_RL_ID"),
        ("RL_API_KEY", "VELOSONIC_RL_KEY"),
    ] {
        println!("cargo:rerun-if-env-changed={name}");
        let value = std::env::var(name).ok().or_else(|| {
            content.lines().find_map(|line| {
                let (key, value) = line.split_once('=')?;
                (key.trim() == name).then(|| value.to_string())
            })
        });
        println!(
            "cargo:rustc-env={target}={}",
            value.unwrap_or_default().trim()
        );
    }
}
