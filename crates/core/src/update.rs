//! New versions, published as releases of the repository on GitHub.
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::{net, paths};

const LATEST: &str = "https://api.github.com/repos/iLazlow/VeloSonic-Windows/releases/latest";
const PAGES: &str = "https://github.com/iLazlow/VeloSonic-Windows/releases/";

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    /// The web page about it.
    pub page: String,
    installer: String,
    sha256: String,
}

/// Development builds can be pointed at a server of their own to try an update.
fn addresses() -> (String, String) {
    #[cfg(debug_assertions)]
    if let Ok(own) = std::env::var("VELOSONIC_UPDATE_URL") {
        return (format!("{own}latest"), own);
    }
    (LATEST.into(), PAGES.into())
}

/// The latest release if it is newer than `current`.
pub fn newer_than(current: &str) -> Result<Option<Release>, String> {
    let (latest, pages) = addresses();
    let mut response = net::agent()
        .get(&latest)
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| e.to_string())?;
    let text = response
        .body_mut()
        .read_to_string()
        .map_err(|e| e.to_string())?;
    let value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let release = parse(&value, &pages).ok_or("the release is incomplete")?;
    Ok((numbers(&release.version) > numbers(current)).then_some(release))
}

/// Only installers from the pages of the repository count, and only with a checksum.
fn parse(value: &Value, pages: &str) -> Option<Release> {
    let version = value["tag_name"].as_str()?.trim_start_matches('v');
    numbers(version)?;
    let name = file_name(version);
    let installer = value["assets"]
        .as_array()?
        .iter()
        .find(|a| a["name"] == name.as_str())?;
    let ours = |address: &Value| {
        let address = address.as_str()?;
        address.starts_with(pages).then(|| address.to_string())
    };
    Some(Release {
        version: version.into(),
        page: ours(&value["html_url"])?,
        installer: ours(&installer["browser_download_url"])?,
        sha256: installer["digest"]
            .as_str()?
            .strip_prefix("sha256:")?
            .to_lowercase(),
    })
}

fn file_name(version: &str) -> String {
    format!("VeloSonic-{version}.exe")
}

fn numbers(version: &str) -> Option<[u32; 3]> {
    let parts: Vec<u32> = version
        .split('.')
        .map(|part| part.parse().ok())
        .collect::<Option<_>>()?;
    parts.try_into().ok()
}

fn folder() -> PathBuf {
    paths::data_dir().join("update")
}

/// Removes the installer of an update that is through.
pub fn clean() {
    let _ = std::fs::remove_dir_all(folder());
}

/// Gives the installer, checked against the release.
pub fn download(
    release: &Release,
    progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<PathBuf, String> {
    clean();
    let file = folder().join(file_name(&release.version));
    net::download_with(&release.installer, &file, &AtomicBool::new(false), progress)?;
    match checksum(&file) {
        Ok(sum) if sum == release.sha256 => Ok(file),
        sum => {
            clean();
            Err(sum.map_or_else(|e| e.to_string(), |_| "the checksum differs".into()))
        }
    }
}

fn checksum(file: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(file)?;
    let mut hash = Sha256::new();
    let mut chunk = vec![0; 64 * 1024];
    loop {
        let read = file.read(&mut chunk)?;
        if read == 0 {
            break;
        }
        hash.update(&chunk[..read]);
    }
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn release(tag: &str, installer: &str, digest: Value) -> Value {
        json!({
            "tag_name": tag,
            "html_url": format!("{PAGES}tag/{tag}"),
            "assets": [
                {"name": "notes.txt"},
                {"name": "VeloSonic-1.2.3.exe", "browser_download_url": installer, "digest": digest},
            ],
        })
    }

    #[test]
    fn versions_are_compared_by_number() {
        assert!(numbers("0.22.0") > numbers("0.9.12"));
        assert!(numbers("1.0.0") > numbers("0.99.99"));
        for odd in ["", "1.2", "1.2.3.4", "1.2.x", "1.2.3-beta", "../1.2.3"] {
            assert_eq!(numbers(odd), None, "{odd}");
        }
    }

    #[test]
    fn only_complete_releases_of_the_repository_count() {
        let address = format!("{PAGES}download/v1.2.3/VeloSonic-1.2.3.exe");
        let sum = || json!("sha256:AB12");
        let found = parse(&release("v1.2.3", &address, sum()), PAGES).unwrap();
        assert_eq!(
            (found.version.as_str(), found.sha256.as_str()),
            ("1.2.3", "ab12")
        );
        let foreign = "https://github.com/someone/else/releases/VeloSonic-1.2.3.exe";
        for bad in [
            release("v1.2.3", foreign, sum()),
            release("v1.2.3", &address, Value::Null),
            release("v1.2.4", &address, sum()),
            json!({"message": "Not Found"}),
        ] {
            assert_eq!(parse(&bad, PAGES), None);
        }
    }

    #[test]
    fn checksums_are_those_of_the_file() {
        let file = std::env::temp_dir().join(format!("velosonic-sum-{}", std::process::id()));
        std::fs::write(&file, "abc").unwrap();
        assert_eq!(
            checksum(&file).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        std::fs::remove_file(file).unwrap();
    }
}
