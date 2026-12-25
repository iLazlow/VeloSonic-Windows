use serde::{Deserialize, Serialize};

/// A word, or a syllable of one, with its own timing.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Word {
    pub start_ms: u64,
    pub duration_ms: u64,
    pub text: String,
    /// Otherwise the next piece belongs to the same word.
    pub space_after: bool,
}

impl Word {
    /// How much of it has been sung, from 0 to 1.
    pub fn sung(&self, position_ms: u64) -> f64 {
        (position_ms.saturating_sub(self.start_ms) as f64 / self.duration_ms.max(1) as f64).min(1.0)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub start_ms: Option<u64>,
    pub text: String,
    /// Empty unless the source times single words.
    #[serde(default)]
    pub words: Vec<Word>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Lyrics {
    pub synced: bool,
    pub lines: Vec<Line>,
    /// An AI model made the word timing.
    #[serde(default)]
    pub synthesized: bool,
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

/// Text without timing, one entry per line.
pub(crate) fn plain(text: &str) -> Lyrics {
    Lyrics {
        synthesized: false,
        synced: false,
        lines: text
            .trim()
            .lines()
            .map(|line| Line {
                text: line.trim_end().to_string(),
                ..Default::default()
            })
            .collect(),
    }
}

/// `[mm:ss.xx]text` lines; anything else, such as tags, is skipped.
pub(crate) fn parse_lrc(lrc: &str) -> Lyrics {
    let mut lines: Vec<Line> = lrc
        .lines()
        .filter_map(|raw| {
            let (time, text) = raw.trim().strip_prefix('[')?.split_once(']')?;
            let (minutes, seconds) = time.split_once(':')?;
            let seconds: f64 = seconds.parse().ok()?;
            let ms = minutes.parse::<u64>().ok()? * 60_000 + (seconds * 1000.0).round() as u64;
            Some(Line {
                start_ms: Some(ms),
                text: text.trim().to_string(),
                words: Vec::new(),
            })
        })
        .collect();
    lines.sort_by_key(|l| l.start_ms);
    Lyrics {
        synthesized: false,
        synced: true,
        lines,
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub(crate) struct Structured {
    synced: bool,
    offset: i64,
    line: Vec<StructuredLine>,
    /// Word timing, from servers with version 2 of the lyrics extension.
    #[serde(rename = "cueLine")]
    cue_line: Vec<CueLine>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct CueLine {
    /// Which line it belongs to; without it, the one at the same place.
    index: Option<usize>,
    start: Option<i64>,
    value: Option<String>,
    cue: Vec<Cue>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct Cue {
    start: Option<i64>,
    end: Option<i64>,
    value: String,
    /// Where the word sits in the cue line's text, the end included.
    byte_start: Option<usize>,
    byte_end: Option<usize>,
}

/// The words of a line, timed within `from..to` if the server only says where they are.
fn words(cues: &CueLine, from: i64, to: i64, offset: i64) -> Vec<Word> {
    let text = cues.value.as_deref().filter(|t| !t.is_empty());
    let at = |byte: usize| {
        from + ((to - from) as f64 * byte as f64 / text.map_or(1, str::len) as f64) as i64
    };
    cues.cue
        .iter()
        .enumerate()
        .filter(|(_, cue)| !cue.value.trim().is_empty())
        .map(|(i, cue)| {
            let (start, end) = match (cue.start, cue.byte_start.zip(cue.byte_end)) {
                (Some(start), _) => (start - offset, cue.end.unwrap_or(start) - offset),
                (None, Some((first, last))) if text.is_some() => (at(first), at(last + 1)),
                _ => (from, from),
            };
            // A gap before the next piece means the word ends here.
            let next = cues.cue.get(i + 1);
            let touching = cue
                .byte_end
                .zip(next.and_then(|n| n.byte_start))
                .is_some_and(|(end, start)| start <= end + 1);
            Word {
                start_ms: start.max(0) as u64,
                duration_ms: (end - start).max(1) as u64,
                space_after: next.is_some()
                    && (cue.value.ends_with(char::is_whitespace) || !touching),
                text: cue.value.trim().to_string(),
            }
        })
        .collect()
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
    let offset = chosen.offset;
    // A positive offset means the lyrics appear sooner.
    let start = |ms: i64| (ms - offset).max(0);
    let lines = chosen
        .line
        .iter()
        .enumerate()
        .map(|(i, line)| {
            // Further entries for a line are background voices; the first is the lead.
            let cues = chosen
                .cue_line
                .iter()
                .enumerate()
                .find(|(place, c)| c.index.unwrap_or(*place) == i)
                .map(|(_, c)| c);
            let words = cues
                .filter(|_| chosen.synced)
                .map_or_else(Vec::new, |cues| {
                    let from = start(line.start.or(cues.start).unwrap_or(0));
                    let next = chosen.line.get(i + 1).and_then(|l| l.start);
                    let to = next.map_or(from + 4000, start);
                    words(cues, from, to, offset)
                });
            Line {
                start_ms: line.start.map(|s| start(s) as u64),
                text: line.value.clone(),
                words,
            }
        })
        .collect();
    Lyrics {
        synthesized: false,
        synced: chosen.synced,
        lines,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lrc_lines_and_word_progress() {
        let lyrics = parse_lrc("[ar:x]\n[01:02.50] b\n[00:01.005]a\nplain");
        let found: Vec<_> = lyrics
            .lines
            .iter()
            .map(|l| (l.start_ms, &*l.text))
            .collect();
        assert_eq!(found, [(Some(1005), "a"), (Some(62_500), "b")]);
        let word = Word {
            start_ms: 1000,
            duration_ms: 500,
            ..Default::default()
        };
        assert_eq!(word.sung(900), 0.0);
        assert_eq!(word.sung(1250), 0.5);
        assert_eq!(word.sung(9000), 1.0);
    }

    #[test]
    fn server_cues_become_words() {
        let all: Vec<Structured> = serde_json::from_str(
            r#"[{"synced":true,"offset":100,
                "line":[{"start":1100,"value":"Im mer"},{"start":3100,"value":"x"}],
                "cueLine":[{"index":0,"value":"Im mer","cue":[
                    {"value":"Im","start":1100,"end":1600,"byteStart":0,"byteEnd":1},
                    {"value":"mer","byteStart":3,"byteEnd":5}]}]}]"#,
        )
        .unwrap();
        let lines = from_structured(all).lines;
        let found: Vec<_> = lines[0]
            .words
            .iter()
            .map(|w| (w.text.as_str(), w.start_ms, w.duration_ms, w.space_after))
            .collect();
        assert_eq!(found, [("Im", 1000, 500, true), ("mer", 2000, 1000, false)]);
        assert!(lines[1].words.is_empty());
    }

    #[test]
    fn active_line_follows_position() {
        let line = |start, text: &str| Line {
            start_ms: Some(start),
            text: text.into(),
            words: Vec::new(),
        };
        let lyrics = Lyrics {
            synthesized: false,
            synced: true,
            lines: vec![line(1000, "a"), line(2000, "b")],
        };
        assert_eq!(lyrics.active_line(500), None);
        assert_eq!(lyrics.active_line(1500), Some(0));
        assert_eq!(lyrics.active_line(9000), Some(1));
    }
}
