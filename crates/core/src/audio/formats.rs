//! What the decoder can handle. Everything else is converted to MP3 by the server.
pub const PLAYABLE: [&str; 8] = ["mp3", "flac", "m4a", "mp4", "aac", "ogg", "oga", "wav"];

pub fn playable(suffix: Option<&str>) -> bool {
    suffix.is_none_or(|s| PLAYABLE.contains(&s.to_ascii_lowercase().as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsupported_suffixes_are_recognised() {
        assert!(playable(Some("FLAC")));
        assert!(!playable(Some("opus")));
        assert!(!playable(Some("wma")));
    }
}
