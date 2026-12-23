use serde::Deserialize;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    pub start_ms: Option<u64>,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lyrics {
    pub synced: bool,
    pub lines: Vec<Line>,
}

impl Lyrics {
    /// Index of the line being sung at `position_ms`.
    pub fn active_line(&self, position_ms: u64) -> Option<usize> {
        if !self.synced {
            return None;
        }
        self.lines
            .iter()
            .rposition(|l| l.start_ms.is_some_and(|s| s <= position_ms))
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub(crate) struct Structured {
    synced: bool,
    offset: i64,
    line: Vec<StructuredLine>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct StructuredLine {
    start: Option<i64>,
    value: String,
}

/// Prefers a synced variant when the server offers several.
pub(crate) fn from_structured(mut all: Vec<Structured>) -> Lyrics {
    if all.is_empty() {
        return Lyrics::default();
    }
    let index = all.iter().position(|l| l.synced).unwrap_or(0);
    let chosen = all.swap_remove(index);
    Lyrics {
        synced: chosen.synced,
        lines: chosen
            .line
            .into_iter()
            .map(|l| Line {
                // A positive offset means the lyrics appear sooner.
                start_ms: l.start.map(|s| (s - chosen.offset).max(0) as u64),
                text: l.value,
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_line_follows_position() {
        let line = |start, text: &str| Line {
            start_ms: Some(start),
            text: text.into(),
        };
        let lyrics = Lyrics {
            synced: true,
            lines: vec![line(1000, "a"), line(2000, "b")],
        };
        assert_eq!(lyrics.active_line(500), None);
        assert_eq!(lyrics.active_line(1500), Some(0));
        assert_eq!(lyrics.active_line(9000), Some(1));
    }
}
