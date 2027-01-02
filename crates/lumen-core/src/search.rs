//! Date and text search over the index. NFC/NFD filename matching included.

use chrono::{Datelike, Duration, NaiveDate};
use regex::Regex;
use unicode_normalization::UnicodeNormalization;

const MONTHS: &[(&str, u32)] = &[
    ("january", 1), ("jan", 1), ("february", 2), ("feb", 2), ("march", 3), ("mar", 3),
    ("april", 4), ("apr", 4), ("may", 5), ("june", 6), ("jun", 6), ("july", 7), ("jul", 7),
    ("august", 8), ("aug", 8), ("september", 9), ("sep", 9), ("sept", 9),
    ("october", 10), ("oct", 10), ("november", 11), ("nov", 11), ("december", 12), ("dec", 12),
];

fn month_of(s: &str) -> Option<u32> {
    MONTHS.iter().find(|(n, _)| *n == s).map(|(_, m)| *m)
}

fn month_end(y: i32, m: u32) -> NaiveDate {
    let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
    NaiveDate::from_ymd_opt(ny, nm, 1).unwrap() - Duration::days(1)
}

fn leap(y: i32) -> bool {
    y % 4 == 0 && (y % 100 != 0 || y % 400 == 0)
}

#[derive(Debug, Clone)]
pub struct Parsed {
    pub dates: Vec<(NaiveDate, NaiveDate)>,
    pub text: Vec<String>,
}

/// A year a photo could be from, so a stray number isn't taken for a date.
fn year_of(s: &str) -> Option<i32> {
    s.parse().ok().filter(|y| s.len() == 4 && (1800..=2100).contains(y))
}

fn day_of(s: &str) -> Option<u32> {
    s.trim_end_matches(',').parse().ok().filter(|d| s.len() <= 3 && (1..=31).contains(d))
}

/// "july 4" means the latest one that isn't in the future, unless a year follows.
fn on_day(mo: u32, day: u32, year: Option<i32>, today: NaiveDate) -> Option<NaiveDate> {
    match year {
        Some(y) => NaiveDate::from_ymd_opt(y, mo, day),
        None => (0..8).filter_map(|n| NaiveDate::from_ymd_opt(today.year() - n, mo, day)).find(|d| *d <= today),
    }
}

pub fn parse(q: &str, today: NaiveDate) -> Parsed {
    let raw = q.trim();
    if raw.is_empty() {
        return Parsed { dates: vec![], text: vec![] };
    }
    let re = Regex::new(r#""[^"]+"|\S+"#).unwrap();
    let tokens: Vec<String> = re
        .find_iter(raw)
        .map(|m| {
            let p = m.as_str();
            if p.len() >= 2 && p.starts_with('"') && p.ends_with('"') {
                p[1..p.len() - 1].to_string()
            } else {
                p.to_string()
            }
        })
        .collect();
    let low: Vec<String> = tokens.iter().map(|t| t.to_lowercase()).collect();
    let mut used = vec![false; tokens.len()];
    let mut dates = Vec::new();
    let mut text = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        if used[i] {
            i += 1;
            continue;
        }
        let a = &low[i];
        let b = if i + 1 < tokens.len() { low[i + 1].as_str() } else { "" };
        let pair = format!("{a} {b}").trim().to_string();
        if matches!(
            pair.as_str(),
            "last summer" | "this summer" | "last winter" | "this winter" | "last year" | "this year" | "last month" | "this month"
        ) {
            match pair.as_str() {
                "last summer" => {
                    let y = if today.month() < 9 { today.year() - 1 } else { today.year() };
                    dates.push((NaiveDate::from_ymd_opt(y, 6, 1).unwrap(), NaiveDate::from_ymd_opt(y, 8, 31).unwrap()));
                }
                "this summer" => {
                    let y = today.year();
                    dates.push((NaiveDate::from_ymd_opt(y, 6, 1).unwrap(), NaiveDate::from_ymd_opt(y, 8, 31).unwrap()));
                }
                "last winter" => {
                    let y = if today.month() <= 2 { today.year() - 1 } else { today.year() };
                    let end = if leap(y) { 29 } else { 28 };
                    dates.push((NaiveDate::from_ymd_opt(y - 1, 12, 1).unwrap(), NaiveDate::from_ymd_opt(y, 2, end).unwrap()));
                }
                "this winter" => {
                    let y = if today.month() == 12 { today.year() + 1 } else { today.year() };
                    let end = if leap(y) { 29 } else { 28 };
                    dates.push((NaiveDate::from_ymd_opt(y - 1, 12, 1).unwrap(), NaiveDate::from_ymd_opt(y, 2, end).unwrap()));
                }
                p if p.ends_with("year") => {
                    let y = today.year() - i32::from(p.starts_with("last"));
                    dates.push((NaiveDate::from_ymd_opt(y, 1, 1).unwrap(), NaiveDate::from_ymd_opt(y, 12, 31).unwrap()));
                }
                p => {
                    let mut first = today.with_day(1).unwrap();
                    if p.starts_with("last") {
                        first = (first - Duration::days(1)).with_day(1).unwrap();
                    }
                    dates.push((first, month_end(first.year(), first.month())));
                }
            }
            used[i] = true;
            used[i + 1] = true;
            i += 2;
            continue;
        }
        if a == "yesterday" || a == "today" {
            let d = if a == "yesterday" { today - Duration::days(1) } else { today };
            dates.push((d, d));
            i += 1;
            continue;
        }
        if let Ok(d) = NaiveDate::parse_from_str(&tokens[i], "%Y-%m-%d") {
            dates.push((d, d));
            i += 1;
            continue;
        }
        if let Some((y, mo)) = a.split_once('-').and_then(|(y, m)| Some((year_of(y)?, m.parse::<u32>().ok().filter(|m| (1..=12).contains(m))?))) {
            dates.push((NaiveDate::from_ymd_opt(y, mo, 1).unwrap(), month_end(y, mo)));
            i += 1;
            continue;
        }
        // "july 4", "4 july", either with a year after it
        let c = low.get(i + 2).and_then(|c| year_of(c));
        let day = month_of(a).zip(day_of(b)).or_else(|| month_of(b).zip(day_of(a)));
        if let Some(d) = day.and_then(|(mo, d)| on_day(mo, d, c, today)) {
            dates.push((d, d));
            i += if c.is_some() { 3 } else { 2 };
            continue;
        }
        if let Some((mo, y)) = month_of(a).zip(year_of(b)).or_else(|| month_of(b).zip(year_of(a))) {
            dates.push((NaiveDate::from_ymd_opt(y, mo, 1).unwrap(), month_end(y, mo)));
            i += 2;
            continue;
        }
        if let Some(mo) = month_of(a) {
            let y = today.year() - i32::from(mo > today.month());
            dates.push((NaiveDate::from_ymd_opt(y, mo, 1).unwrap(), month_end(y, mo)));
            i += 1;
            continue;
        }
        if let Some(y) = year_of(a) {
            dates.push((NaiveDate::from_ymd_opt(y, 1, 1).unwrap(), NaiveDate::from_ymd_opt(y, 12, 31).unwrap()));
            i += 1;
            continue;
        }
        text.push(tokens[i].clone());
        i += 1;
    }
    Parsed { dates, text }
}

const FAV: &[&str] = &["fav", "favorite", "favorites", "favourite", "favourites"];
/// Matched anywhere in the text. What is in a picture is matched by whole words instead, because
/// "car" inside "card" is noise.
const FIELDS: &[&str] = &["name", "dir", "camera", "city", "region", "country", "albums"];

pub fn clause(q: &str, today: NaiveDate) -> (String, Vec<String>) {
    let parsed = parse(q, today);
    let mut where_ = Vec::new();
    let mut args: Vec<String> = Vec::new();
    for (start, end) in parsed.dates {
        where_.push("substr(taken,1,10)>=? AND substr(taken,1,10)<=?".into());
        args.push(start.to_string());
        args.push(end.to_string());
    }
    let cols: Vec<String> = FIELDS
        .iter()
        .map(|f| format!("ifnull({f},'')"))
        .collect();
    let mut text_where = Vec::new();
    let mut text_args = Vec::new();
    for token in &parsed.text {
        if FAV.contains(&token.to_lowercase().as_str()) {
            text_where.push("fav=1".into());
            continue;
        }
        if token.to_lowercase().starts_with("album:") {
            let album = token[6..].trim();
            if album.is_empty() {
                text_where.push("ifnull(albums,'')!=''".into());
            } else {
                text_where.push("instr(lower(ifnull(albums,'')), lower(?))>0".into());
                text_args.push(album.to_string());
            }
            continue;
        }
        let mut forms = Vec::new();
        for form in [
            token.clone(),
            token.nfc().collect::<String>(),
            token.nfd().collect::<String>(),
        ] {
            if !forms.contains(&form) {
                forms.push(form);
            }
        }
        let mut bits = Vec::new();
        for c in &cols {
            for _ in &forms {
                bits.push(format!("instr(lower({c}), lower(?))>0"));
            }
        }
        bits.push("source IN (SELECT id FROM sources WHERE instr(lower(name), lower(?))>0)".into());
        bits.push("id IN (SELECT rowid FROM smart_fts WHERE smart_fts MATCH ?)".into());
        text_where.push(format!("({})", bits.join(" OR ")));
        for _c in &cols {
            text_args.extend(forms.clone());
        }
        text_args.push(token.clone());
        text_args.push(format!("{{place labels ocr}} : \"{}\"", token.replace('"', " ")));
    }
    where_.extend(text_where);
    args.extend(text_args);
    (where_.join(" AND "), args)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parse_dates() {
        let today = NaiveDate::from_ymd_opt(2027, 1, 1).unwrap();
        assert_eq!(parse("2024", today).dates, vec![(
            NaiveDate::from_ymd_opt(2024, 1, 1).unwrap(),
            NaiveDate::from_ymd_opt(2024, 12, 31).unwrap()
        )]);
        assert_eq!(parse("june 2024", today).dates[0].0, NaiveDate::from_ymd_opt(2024, 6, 1).unwrap());
        assert_eq!(parse("july 2022 beach", today).text, vec!["beach"]);
        let d = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).unwrap();
        assert_eq!(parse("july 4", today).dates, vec![(d(2026, 7, 4), d(2026, 7, 4))]);
        assert_eq!(parse("4 July 2023 party", today).dates, vec![(d(2023, 7, 4), d(2023, 7, 4))]);
        assert_eq!(parse("2023-02", today).dates, vec![(d(2023, 2, 1), d(2023, 2, 28))]);
        // Numbers that aren't dates are text, and never a crash.
        assert_eq!(parse("may 300000", today).text, vec!["300000"]);
        assert_eq!(parse("99999999999 feb", today).text, vec!["99999999999"]);
        assert_eq!(parse("iphone 15", today).text, vec!["iphone", "15"]);
        assert_eq!(parse("last summer", today).dates[0].0, NaiveDate::from_ymd_opt(2026, 6, 1).unwrap());
    }
}
