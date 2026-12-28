//! The data that fills a template.

use std::fmt;
use std::str::FromStr;

use foliarch_core::calendar::Moment;
use foliarch_core::{Error, Result, TemplateProblem};
use rust_decimal::Decimal;
use scribra::{Array, DateTime, Object, Value};
use serde::de::{Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};

/// An object with this only member is a date, with or without a time of day.
const DATE: &str = "$date";

/// An object with this only member is a decimal number with all its digits.
const DECIMAL: &str = "$decimal";

/// The data that fills a template: an object whose members are the names that the template
/// uses.
///
/// Numbers with a fraction are decimal ones, so that sums of amounts are exact. An object such
/// as `{"$date": "2026-12-26"}` or `{"$date": "2026-12-26T14:30:00"}` is a date, which
/// `date.to_string` can write. Text that looks like a date stays text. An object such as
/// `{"$decimal": "12.50"}` is a number that keeps all its digits, also the zero at the end.
#[derive(Clone, Debug)]
pub struct Model {
    pub(crate) value: Value,
    pub(crate) now: Option<Moment>,
}

impl Model {
    /// Takes the data from a Rust value.
    ///
    /// # Errors
    ///
    /// Fails if the value has no form in JSON.
    pub fn new(data: &(impl serde::Serialize + ?Sized)) -> Result<Self> {
        let value = scribra::to_value(data).map_err(|error| wrong(error.message()))?;
        Self::from_value(&value)
    }

    /// Reads the data from a text in JSON.
    ///
    /// # Errors
    ///
    /// Fails if the text is no JSON or no object.
    pub fn from_json(text: &str) -> Result<Self> {
        let value: Json = serde_json::from_str(text).map_err(wrong)?;
        Self::from_value(&value.0)
    }

    /// Sets what `date.now` gives while this data fills a template, instead of what
    /// [`Templates::now`](crate::Templates::now) says, which still has to allow it.
    #[must_use]
    pub fn now(mut self, now: Moment) -> Self {
        self.now = Some(now);
        self
    }

    fn from_value(value: &Value) -> Result<Self> {
        if !matches!(value, Value::Object(_) | Value::Null) {
            return Err(wrong("the data of a template has to be an object"));
        }
        let value = prepared(value)?;
        value.seal();
        Ok(Self { value, now: None })
    }
}

pub(crate) fn wrong(message: impl fmt::Display) -> Error {
    Error::Template(vec![TemplateProblem {
        file: String::new(),
        line: 0,
        column: 0,
        code: "template.data".into(),
        message: message.to_string(),
    }])
}

/// Makes numbers decimal and reads dates.
fn prepared(value: &Value) -> Result<Value> {
    Ok(match value {
        Value::Double(own) => decimal(*own),
        Value::Float(own) => decimal(own.to_string().parse().unwrap_or(f64::from(*own))),
        Value::Array(own) => {
            let all = own.to_vec();
            Value::Array(Array::from_vec(
                all.iter().map(prepared).collect::<Result<_>>()?,
            ))
        }
        Value::Object(own) => {
            let members = own.entries();
            if let [(name, Value::String(text))] = &members[..] {
                match &**name {
                    DATE => {
                        return date(text)
                            .map(Value::DateTime)
                            .ok_or_else(|| wrong(format!("`{text}` is not a date")));
                    }
                    DECIMAL => {
                        return Decimal::from_str_exact(text)
                            .map(Value::Decimal)
                            .map_err(|error| wrong(format!("`{text}` is no number: {error}")));
                    }
                    _ => {}
                }
            }
            let out = Object::with_capacity(members.len());
            for (name, value) in &members {
                out.insert(name.clone(), prepared(value)?);
            }
            Value::Object(out)
        }
        other => other.clone(),
    })
}

/// The shortest decimal number that stands for a binary one, if there is one.
fn decimal(own: f64) -> Value {
    let found = Decimal::from_str(&own.to_string()).ok();
    // Very small and very large numbers have no place in a decimal one.
    found
        .filter(|found| found.to_string().parse() == Ok(own))
        .map_or(Value::Double(own), Value::Decimal)
}

fn date(text: &str) -> Option<DateTime> {
    let day = text.get(..10)?;
    let mut parts = day.split('-').map(|part| part.parse::<u32>().ok());
    let (year, month, day) = (parts.next()??, parts.next()??, parts.next()??);
    let rest = &text[10..];
    // The time as it is written; a zone after it changes nothing.
    let time = match rest.strip_prefix(['T', ' ']) {
        Some(rest) => {
            let end = rest.find(['Z', '+', '-']).unwrap_or(rest.len());
            &rest[..end]
        }
        None if rest.is_empty() => "00:00:00",
        None => return None,
    };
    let mut parts = time.splitn(3, ':');
    let hour = parts.next()?.parse().ok()?;
    let minute = parts.next()?.parse().ok()?;
    let second = parts
        .next()
        .unwrap_or("0")
        .split('.')
        .next()?
        .parse()
        .ok()?;
    DateTime::from_parts(
        i32::try_from(year).ok()?,
        month,
        day,
        hour,
        minute,
        second,
        0,
    )
}

/// The moment that templates take for the present.
pub(crate) fn present(now: Moment) -> DateTime {
    /// 1970-01-01, counted as a moment counts its days.
    const EPOCH: i64 = 25_569;
    let seconds = (now.days() - EPOCH) * 86_400 + i64::from(now.seconds());
    DateTime::from_unix(seconds, 0).unwrap_or(DateTime::MIN)
}

/// A value read from JSON, whose members keep their order.
struct Json(Value);

impl<'de> Deserialize<'de> for Json {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        deserializer.deserialize_any(JsonVisitor).map(Self)
    }
}

struct JsonVisitor;

impl<'de> Visitor<'de> for JsonVisitor {
    type Value = Value;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a value in JSON")
    }

    fn visit_bool<E>(self, own: bool) -> std::result::Result<Value, E> {
        Ok(Value::Bool(own))
    }

    fn visit_i64<E>(self, own: i64) -> std::result::Result<Value, E> {
        Ok(Value::Int(own))
    }

    fn visit_u64<E>(self, own: u64) -> std::result::Result<Value, E> {
        Ok(Value::from(own))
    }

    fn visit_f64<E>(self, own: f64) -> std::result::Result<Value, E> {
        Ok(Value::Double(own))
    }

    fn visit_str<E>(self, own: &str) -> std::result::Result<Value, E> {
        Ok(Value::string(own))
    }

    fn visit_unit<E>(self) -> std::result::Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut all: A) -> std::result::Result<Value, A::Error> {
        let mut out = Vec::new();
        while let Some(Json(own)) = all.next_element()? {
            out.push(own);
        }
        Ok(Value::Array(Array::from_vec(out)))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut all: A) -> std::result::Result<Value, A::Error> {
        let out = Object::new();
        while let Some((name, Json(own))) = all.next_entry::<String, _>()? {
            out.insert(name, own);
        }
        Ok(Value::Object(out))
    }
}
