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
        if tokens[i].len() == 7 && tokens[i].as_bytes().get(4) == Some(&b'-') {
            if let (Ok(y), Ok(mo)) = (tokens[i][..4].parse::<i32>(), tokens[i][5..].parse::<u32>()) {
                if (1..=12).contains(&mo) {
                    dates.push((NaiveDate::from_ymd_opt(y, mo, 1).unwrap(), month_end(y, mo)));
                    i += 1;
                    continue;
                }
            }
        }
        if let (Some(mo), Ok(y)) = (month_of(a), b.parse::<i32>()) {
            dates.push((NaiveDate::from_ymd_opt(y, mo, 1).unwrap(), month_end(y, mo)));
            i += 2;
            continue;
        }
        if let (Ok(y), Some(mo)) = (a.parse::<i32>(), month_of(b)) {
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
        if let Ok(y) = a.parse::<i32>() {
            if (1800..=2100).contains(&y) && a.len() == 4 {
                dates.push((NaiveDate::from_ymd_opt(y, 1, 1).unwrap(), NaiveDate::from_ymd_opt(y, 12, 31).unwrap()));
                i += 1;
                continue;
            }
        }
        text.push(tokens[i].clone());
        i += 1;
    }
    Parsed { dates, text }
}

const FAV: &[&str] = &["fav", "favorite", "favorites", "favourite", "favourites"];
const FIELDS: &[&str] = &["name", "dir", "camera", "place", "city", "region", "country", "labels", "ocr", "albums"];
const PLACE_SQL: &str = "CASE WHEN lat IS NULL THEN '' ELSE (CAST(lat AS TEXT) || ',' || CAST(lon AS TEXT)) END";

pub fn clause(q: &str, today: NaiveDate, extra_ids: &[i64]) -> (String, Vec<String>) {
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
        .map(|f| if *f == "place" { PLACE_SQL.into() } else { format!("ifnull({f},'')") })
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
        text_where.push(format!("({})", bits.join(" OR ")));
        for _c in &cols {
            text_args.extend(forms.clone());
        }
        text_args.push(token.clone());
    }
    if !text_where.is_empty() && !extra_ids.is_empty() {
        let marks = extra_ids.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",");
        where_.push(format!("(({}) OR id IN ({marks}))", text_where.join(" AND ")));
        args.extend(text_args);
    } else if !text_where.is_empty() {
        where_.extend(text_where);
        args.extend(text_args);
    } else if !extra_ids.is_empty() {
        let marks = extra_ids.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",");
        where_.push(format!("id IN ({marks})"));
    }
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
        assert_eq!(parse("last summer", today).dates[0].0, NaiveDate::from_ymd_opt(2026, 6, 1).unwrap());
    }
}
