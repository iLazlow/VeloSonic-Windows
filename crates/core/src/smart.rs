//! The rules of a Navidrome smart playlist.
//!
//! Rules this app cannot show, such as nested groups, are kept as they are, so that saving a
//! playlist made elsewhere does not lose any.
use serde_json::{Map, Value as Json, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Text,
    Number,
    Rating,
    Bool,
    Date,
}

pub struct Field {
    pub name: &'static str,
    /// Key of the translated name.
    pub label: &'static str,
    pub kind: Kind,
}

const fn field(name: &'static str, label: &'static str, kind: Kind) -> Field {
    Field { name, label, kind }
}

pub const FIELDS: [Field; 19] = [
    field("title", "song_info.field.title", Kind::Text),
    field("artist", "song_info.field.artist", Kind::Text),
    field("album", "song_info.field.album", Kind::Text),
    field("genre", "song_info.field.genre", Kind::Text),
    field("comment", "song_info.field.comment", Kind::Text),
    field("year", "song_info.field.year", Kind::Number),
    field("tracknumber", "song_info.field.track", Kind::Number),
    field("duration", "song_info.field.duration", Kind::Number),
    field("bpm", "song_info.field.bpm", Kind::Number),
    field("bitrate", "song_info.field.bitrate", Kind::Number),
    field("playcount", "song_info.field.play_count", Kind::Number),
    field("rating", "song_info.field.user_rating", Kind::Rating),
    field("loved", "song_info.field.starred", Kind::Bool),
    field("hascoverart", "playlists.artwork", Kind::Bool),
    field(
        "compilation",
        "playlists.smart.field.compilation",
        Kind::Bool,
    ),
    field("dateadded", "playlists.smart.field.date_added", Kind::Date),
    field("dateloved", "playlists.smart.field.date_loved", Kind::Date),
    field("lastplayed", "song_info.field.played", Kind::Date),
    field("datemodified", "playlists.sort.last_modified", Kind::Date),
];

/// What a rule compares with.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Text(String),
    /// `None` while the box is empty.
    Number(Option<f64>),
    Range(Option<f64>, Option<f64>),
    Bool(bool),
    Days(Option<f64>),
    /// `yyyy-MM-dd`
    Date(String),
}

#[derive(Clone, Copy, PartialEq)]
enum Shape {
    Text,
    Number,
    Range,
    Bool,
    Days,
    Date,
}

pub struct Operator {
    pub name: &'static str,
    pub label: &'static str,
    shape: Shape,
}

const fn op(name: &'static str, label: &'static str, shape: Shape) -> Operator {
    Operator { name, label, shape }
}

const TEXT: &[Operator] = &[
    op("contains", "playlists.smart.op.contains", Shape::Text),
    op(
        "notContains",
        "playlists.smart.op.not_contains",
        Shape::Text,
    ),
    op("is", "playlists.smart.op.is", Shape::Text),
    op("isNot", "playlists.smart.op.is_not", Shape::Text),
    op("startsWith", "playlists.smart.op.starts_with", Shape::Text),
    op("endsWith", "playlists.smart.op.ends_with", Shape::Text),
];
const NUMBER: &[Operator] = &[
    op("is", "playlists.smart.op.is", Shape::Number),
    op("isNot", "playlists.smart.op.is_not", Shape::Number),
    op("gt", "playlists.smart.op.greater", Shape::Number),
    op("lt", "playlists.smart.op.less", Shape::Number),
    op("inTheRange", "playlists.smart.op.in_range", Shape::Range),
];
const BOOL: &[Operator] = &[op("is", "playlists.smart.op.is", Shape::Bool)];
const DATE: &[Operator] = &[
    op("inTheLast", "playlists.smart.op.in_the_last", Shape::Days),
    op(
        "notInTheLast",
        "playlists.smart.op.not_in_the_last",
        Shape::Days,
    ),
    op("before", "playlists.smart.op.before", Shape::Date),
    op("after", "playlists.smart.op.after", Shape::Date),
];

impl Kind {
    pub fn operators(self) -> &'static [Operator] {
        match self {
            Kind::Text => TEXT,
            Kind::Number => NUMBER,
            // Everything a number can do except the range.
            Kind::Rating => &NUMBER[..4],
            Kind::Bool => BOOL,
            Kind::Date => DATE,
        }
    }
}

impl Shape {
    fn start(self, today: &str) -> Value {
        match self {
            Shape::Text => Value::Text(String::new()),
            Shape::Number => Value::Number(None),
            Shape::Range => Value::Range(None, None),
            Shape::Bool => Value::Bool(true),
            Shape::Days => Value::Days(Some(30.0)),
            Shape::Date => Value::Date(today.to_string()),
        }
    }

    fn holds(self, value: &Value) -> bool {
        matches!(
            (self, value),
            (Shape::Text, Value::Text(_))
                | (Shape::Number, Value::Number(_))
                | (Shape::Range, Value::Range(..))
                | (Shape::Bool, Value::Bool(_))
                | (Shape::Days, Value::Days(_))
                | (Shape::Date, Value::Date(_))
        )
    }

    fn read(self, json: &Json) -> Option<Value> {
        Some(match self {
            Shape::Text => Value::Text(json.as_str()?.to_string()),
            Shape::Number => Value::Number(Some(json.as_f64()?)),
            Shape::Range => match json.as_array()?.as_slice() {
                [min, max] => Value::Range(Some(min.as_f64()?), Some(max.as_f64()?)),
                _ => return None,
            },
            Shape::Bool => Value::Bool(json.as_bool()?),
            Shape::Days => Value::Days(Some(json.as_f64()?)),
            Shape::Date => {
                let text = json.as_str()?;
                parse_date(text)?;
                Value::Date(text.to_string())
            }
        })
    }
}

impl Value {
    fn json(&self) -> Json {
        match self {
            Value::Text(text) | Value::Date(text) => json!(text),
            Value::Number(n) | Value::Days(n) => number(*n),
            Value::Range(min, max) => json!([number(*min), number(*max)]),
            Value::Bool(on) => json!(on),
        }
    }
}

/// Whole numbers are written without a fraction.
fn number(n: Option<f64>) -> Json {
    match n {
        Some(n) if n.fract() == 0.0 && n.abs() < 1e15 => json!(n as i64),
        Some(n) => json!(n),
        None => Json::Null,
    }
}

/// Year, month and day of `yyyy-MM-dd`.
pub fn parse_date(text: &str) -> Option<(u16, u16, u16)> {
    let mut parts = text.split('-');
    let mut next = |len: usize| {
        let part = parts.next().filter(|p| p.len() == len)?;
        part.parse::<u16>().ok()
    };
    let date = (next(4)?, next(2)?, next(2)?);
    let valid = (1..=12).contains(&date.1) && (1..=31).contains(&date.2);
    (parts.next().is_none() && valid).then_some(date)
}

#[derive(Clone, Debug, PartialEq)]
pub enum Rule {
    /// Indices into [`FIELDS`] and the operators of the field's kind.
    Known {
        field: usize,
        op: usize,
        value: Value,
    },
    /// Not editable here.
    Other(Json),
}

impl Rule {
    fn read(json: &Json) -> Self {
        Self::known(json).unwrap_or_else(|| Rule::Other(json.clone()))
    }

    fn known(json: &Json) -> Option<Self> {
        let single = |json: &Json| {
            let object = json.as_object().filter(|o| o.len() == 1)?;
            object.iter().next().map(|(k, v)| (k.clone(), v.clone()))
        };
        let (op, body) = single(json)?;
        let (name, value) = single(&body)?;
        let field = FIELDS
            .iter()
            .position(|f| f.name.eq_ignore_ascii_case(&name))?;
        let operators = FIELDS[field].kind.operators();
        let op = operators.iter().position(|o| o.name == op)?;
        let value = operators[op].shape.read(&value)?;
        Some(Rule::Known { field, op, value })
    }

    fn json(&self) -> Json {
        match self {
            Rule::Known { field, op, value } => {
                let field = &FIELDS[*field];
                json!({ field.kind.operators()[*op].name: { field.name: value.json() } })
            }
            Rule::Other(json) => json.clone(),
        }
    }

    /// Another field starts over unless it is of the same kind.
    pub fn set_field(&mut self, index: usize, today: &str) {
        if let Rule::Known { field, op, value } = self
            && let Some(new) = FIELDS.get(index)
        {
            let same = FIELDS[*field].kind == new.kind;
            *field = index;
            if !same {
                *op = 0;
                *value = new.kind.operators()[0].shape.start(today);
            }
        }
    }

    pub fn set_operator(&mut self, index: usize, today: &str) {
        if let Rule::Known { field, op, value } = self
            && let Some(new) = FIELDS[*field].kind.operators().get(index)
        {
            *op = index;
            if !new.shape.holds(value) {
                *value = new.shape.start(today);
            }
        }
    }

    pub fn set_value(&mut self, new: Value) {
        if let Rule::Known { field, op, value } = self
            && FIELDS[*field].kind.operators()[*op].shape.holds(&new)
        {
            *value = match new {
                Value::Days(Some(n)) => Value::Days(Some(n.round().max(1.0))),
                new => new,
            };
        }
    }

    /// Whether the rule can be sent.
    pub fn complete(&self) -> bool {
        match self {
            Rule::Other(_) => true,
            Rule::Known { field, op, value } => match value {
                // "Genre is nothing" makes sense, "contains nothing" matches everything.
                Value::Text(text) => {
                    let name = FIELDS[*field].kind.operators()[*op].name;
                    !text.trim().is_empty() || matches!(name, "is" | "isNot")
                }
                Value::Number(n) | Value::Days(n) => n.is_some(),
                Value::Range(min, max) => matches!((min, max), (Some(a), Some(b)) if a <= b),
                Value::Bool(_) => true,
                Value::Date(date) => parse_date(date).is_some(),
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Criteria {
    /// Every rule must hold, or just one.
    pub all: bool,
    /// With a number that stays with the rule while others come and go.
    pub rules: Vec<(u64, Rule)>,
    /// Empty if the playlist does not name one.
    pub sort: String,
    pub descending: bool,
    pub limit: Option<u32>,
    next: u64,
    /// Settings this app does not know.
    other: Map<String, Json>,
}

pub const RANDOM: &str = "+random";
pub const MAX_LIMIT: u32 = 10_000;

impl Default for Criteria {
    fn default() -> Self {
        let mut new = Self {
            all: true,
            rules: Vec::new(),
            sort: "title".into(),
            descending: false,
            limit: None,
            next: 0,
            other: Map::new(),
        };
        new.add_rule();
        new
    }
}

impl Criteria {
    pub fn add_rule(&mut self) {
        self.push(Rule::Known {
            field: 0,
            op: 0,
            value: Value::Text(String::new()),
        });
    }

    fn push(&mut self, rule: Rule) {
        self.rules.push((self.next, rule));
        self.next += 1;
    }

    pub fn remove_rule(&mut self, id: u64) {
        self.rules.retain(|r| r.0 != id);
    }

    pub fn rule(&mut self, id: u64) -> Option<&mut Rule> {
        self.rules.iter_mut().find(|r| r.0 == id).map(|r| &mut r.1)
    }

    pub fn complete(&self) -> bool {
        !self.rules.is_empty() && self.rules.iter().all(|r| r.1.complete())
    }

    /// `None` if these are not the rules of a smart playlist.
    pub fn read(json: &Json) -> Option<Self> {
        let mut other = json.as_object()?.clone();
        let (all, rules) = match (other.remove("all"), other.remove("any")) {
            (Some(rules), None) => (true, rules),
            (None, Some(rules)) => (false, rules),
            _ => return None,
        };
        let mut take = |key: &str, fits: fn(&Json) -> bool| {
            other
                .get(key)
                .is_some_and(fits)
                .then(|| other.remove(key))
                .flatten()
        };
        let sort = take("sort", Json::is_string);
        let order = take("order", Json::is_string);
        let limit = take("limit", |n| {
            n.as_u64().is_some_and(|n| u32::try_from(n).is_ok())
        });
        let mut criteria = Self {
            all,
            rules: Vec::new(),
            sort: sort
                .as_ref()
                .and_then(Json::as_str)
                .unwrap_or_default()
                .into(),
            descending: order
                .as_ref()
                .and_then(Json::as_str)
                .is_some_and(|o| o.eq_ignore_ascii_case("desc")),
            limit: limit
                .and_then(|n| n.as_u64())
                .map(|n| n as u32)
                .filter(|n| *n > 0),
            next: 0,
            other,
        };
        for rule in rules.as_array()? {
            criteria.push(Rule::read(rule));
        }
        Some(criteria)
    }

    pub fn json(&self) -> Json {
        let mut object = self.other.clone();
        let rules: Vec<Json> = self.rules.iter().map(|r| r.1.json()).collect();
        object.insert(if self.all { "all" } else { "any" }.into(), json!(rules));
        if !self.sort.is_empty() {
            object.insert("sort".into(), json!(self.sort));
        }
        let order = if self.descending { "desc" } else { "asc" };
        object.insert("order".into(), json!(order));
        if let Some(limit) = self.limit {
            object.insert("limit".into(), json!(limit));
        }
        Json::Object(object)
    }

    /// Position in the choice of orders: 0 is random, then come the fields.
    pub fn sort_index(&self) -> Option<usize> {
        if self
            .sort
            .trim_start_matches('+')
            .eq_ignore_ascii_case("random")
        {
            return Some(0);
        }
        FIELDS
            .iter()
            .position(|f| f.name.eq_ignore_ascii_case(&self.sort))
            .map(|i| i + 1)
    }

    pub fn set_sort_index(&mut self, index: usize) {
        self.sort = match index.checked_sub(1) {
            None => RANDOM.into(),
            Some(i) => FIELDS.get(i).map_or("title", |f| f.name).into(),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_operator_survives_a_round_trip() {
        for (f, field) in FIELDS.iter().enumerate() {
            for (o, operator) in field.kind.operators().iter().enumerate() {
                let value = match operator.shape {
                    Shape::Text => Value::Text("a \"b\"".into()),
                    Shape::Number => Value::Number(Some(3.0)),
                    Shape::Range => Value::Range(Some(1.5), Some(9.0)),
                    Shape::Bool => Value::Bool(false),
                    Shape::Days => Value::Days(Some(30.0)),
                    Shape::Date => Value::Date("2024-02-29".into()),
                };
                let rule = Rule::Known {
                    field: f,
                    op: o,
                    value,
                };
                assert!(rule.complete());
                assert_eq!(Rule::read(&rule.json()), rule);
            }
        }
    }

    #[test]
    fn foreign_rules_and_settings_are_kept() {
        let source = json!({
            "any": [
                { "all": [{ "is": { "year": 2001 } }, { "gt": { "rating": 3 } }] },
                { "inPlaylist": { "id": "x" } },
                { "is": { "loved": "true" } },
                { "is": { "title": "a", "album": "b" } },
                { "inTheRange": { "year": [1980, 1989] } },
            ],
            "sort": "year,-title",
            "order": "desc",
            "limitPercent": 10,
        });
        let criteria = Criteria::read(&source).unwrap();
        assert_eq!(criteria.sort_index(), None);
        assert!(matches!(criteria.rules[3].1, Rule::Other(_)));
        assert!(matches!(criteria.rules[4].1, Rule::Known { .. }));
        assert_eq!(criteria.json(), source);
    }

    #[test]
    fn new_playlists_need_a_value_first() {
        let mut criteria = Criteria::default();
        assert!(!criteria.complete());
        let id = criteria.rules[0].0;
        let rule = criteria.rule(id).unwrap();
        rule.set_value(Value::Text("love".into()));
        assert!(criteria.complete());
        assert_eq!(
            criteria.json(),
            json!({ "all": [{ "contains": { "title": "love" } }], "sort": "title", "order": "asc" })
        );
    }

    #[test]
    fn another_field_changes_operator_and_value() {
        let mut rule = Rule::Known {
            field: 0,
            op: 4,
            value: Value::Text("x".into()),
        };
        rule.set_field(1, "2026-01-01");
        assert!(matches!(&rule, Rule::Known { op: 4, value: Value::Text(t), .. } if t == "x"));
        let added = FIELDS.iter().position(|f| f.name == "dateadded").unwrap();
        rule.set_field(added, "2026-01-01");
        assert_eq!(rule.json(), json!({ "inTheLast": { "dateadded": 30 } }));
        rule.set_operator(2, "2026-01-01");
        assert_eq!(
            rule.json(),
            json!({ "before": { "dateadded": "2026-01-01" } })
        );
        // A late event of the box that was there before.
        rule.set_value(Value::Days(Some(5.0)));
        assert!(rule.complete());
    }

    #[test]
    fn rules_stay_apart_after_removing_one() {
        let mut criteria = Criteria::default();
        criteria.add_rule();
        criteria.remove_rule(0);
        criteria.add_rule();
        assert_eq!(
            criteria.rules.iter().map(|r| r.0).collect::<Vec<_>>(),
            [1, 2]
        );
    }

    #[test]
    fn other_json_is_no_criteria() {
        for json in [json!(null), json!({}), json!({ "all": 1 })] {
            assert!(Criteria::read(&json).is_none());
        }
    }
}
