use super::{BTreeMap, Field, Status};
use crate::library::{EventDate, EventKind, PublicationEvent};

pub(super) fn events(fields: &mut BTreeMap<String, Field>) -> Vec<PublicationEvent> {
    [
        ("PD", "PY", EventKind::Published),
        ("EA", "EY", EventKind::PublishedOnline),
    ]
    .into_iter()
    .filter_map(|(tag, year_tag, kind)| {
        let y = fields.get_mut(year_tag).unwrap();
        let year_text = y.values.join(" ");
        let year = parse_year(&year_text);
        if !y.values.is_empty() && year.is_none() {
            y.status = Status::ParseInvalid;
        }
        let field = fields.get_mut(tag).unwrap();
        let value = field.values.join(" ");
        let (date, label, raw) = if let Some(date) = parse(&value, year) {
            if year.is_some() {
                (
                    date,
                    format!("{tag}/{year_tag}"),
                    format!("{value} / {year_text}"),
                )
            } else {
                (date, tag.into(), value)
            }
        } else {
            if !field.values.is_empty() {
                field.status = Status::ParseInvalid;
            }
            (EventDate::Year(year?), year_tag.into(), year_text)
        };
        Some(PublicationEvent {
            date,
            label,
            raw,
            kind,
            native: false,
            revision: None,
            first_version: false,
        })
    })
    .collect()
}

fn parse_year(s: &str) -> Option<u16> {
    s.parse().ok().filter(|v| (1000..=2999).contains(v))
}

fn month(s: &str) -> Option<u8> {
    const MONTHS: [&str; 12] = [
        "JANUARY",
        "FEBRUARY",
        "MARCH",
        "APRIL",
        "MAY",
        "JUNE",
        "JULY",
        "AUGUST",
        "SEPTEMBER",
        "OCTOBER",
        "NOVEMBER",
        "DECEMBER",
    ];
    MONTHS
        .iter()
        .position(|m| *m == s || &m[..3] == s)
        .map(|i| i as u8 + 1)
        .or_else(|| s.parse().ok())
}

fn parse(value: &str, year: Option<u16>) -> Option<EventDate> {
    let value = value.to_ascii_uppercase().replace('-', " ");
    let mut parts: Vec<_> = value.split_whitespace().collect();
    if parts.is_empty() {
        return None;
    }
    let y = if let Some(y) = parse_year(parts[0]) {
        parts.remove(0);
        y
    } else if let Some(y) = parse_year(parts.last()?) {
        parts.pop();
        y
    } else {
        year?
    };
    if year.is_some_and(|v| v != y) {
        return None;
    }
    let date = match parts.as_slice() {
        [] => EventDate::Year(y),
        [m] => EventDate::Month(y, month(m)?),
        [d, m] if m.starts_with(|c: char| c.is_ascii_alphabetic()) => {
            EventDate::Day(y, month(m)?, d.parse().ok()?)
        }
        [m, d] => EventDate::Day(y, month(m)?, d.parse().ok()?),
        _ => return None,
    };
    date.valid().then_some(date)
}
