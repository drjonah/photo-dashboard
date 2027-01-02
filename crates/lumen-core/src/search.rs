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

/// The three months of a season that starts in a year, so winter 2023 ends in 2024.
fn season(name: &str, y: i32) -> Option<(NaiveDate, NaiveDate)> {
    let first = match name {
        "spring" => 3,
        "summer" => 6,
        "fall" | "autumn" => 9,
        "winter" => 12,
        _ => return None,
    };
    let (ey, em) = if first == 12 { (y + 1, 2) } else { (y, first + 2) };
    Some((NaiveDate::from_ymd_opt(y, first, 1)?, month_end(ey, em)))
}

/// Words people type around what they mean. They would only hide photos if they had to match.
const FILLER: &[&str] = &[
    "a", "all", "an", "and", "any", "at", "by", "during", "find", "for", "from", "i", "image", "images", "in", "is",
    "me", "my", "of", "on", "our", "photo", "photos", "pic", "pics", "picture", "pictures", "show", "some", "taken",
    "that", "the", "to", "we", "were", "with",
];

#[derive(Debug, Clone)]
pub struct Parsed {
    pub dates: Vec<(NaiveDate, NaiveDate)>,
    /// What has to match.
    pub text: Vec<String>,
    /// Everything that isn't a date, in the order it was typed.
    said: Vec<String>,
}

impl Parsed {
    /// What is in the picture, as it was typed. Small words in the middle stay, because "a man on
    /// a horse" is not "a horse on a man". The names of people are left out, because those are
    /// looked up instead.
    pub fn phrase(&self, names: &[String]) -> String {
        let named: Vec<String> = names.iter().flat_map(|n| n.split_whitespace()).map(str::to_lowercase).collect();
        let limit = |w: &str| FAV.contains(&w) || w.starts_with("album:") || named.iter().any(|n| n == w);
        let said: Vec<String> = self.said.iter().map(|w| w.to_lowercase()).filter(|w| !limit(w)).collect();
        let small = |w: &String| FILLER.contains(&w.as_str());
        let Some(first) = said.iter().position(|w| !small(w)) else { return String::new() };
        let last = said.iter().rposition(|w| !small(w)).unwrap_or(first);
        said[first..=last].join(" ")
    }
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
        return Parsed { dates: vec![], text: vec![], said: vec![] };
    }
    let re = Regex::new(r#""[^"]+"|\S+"#).unwrap();
    let (mut tokens, mut quoted): (Vec<String>, Vec<bool>) = re
        .find_iter(raw)
        .map(|m| {
            let p = m.as_str();
            match p.strip_prefix('"').and_then(|p| p.strip_suffix('"')) {
                Some(inside) => (inside.to_string(), true),
                None => (p.to_string(), false),
            }
        })
        .unzip();
    let mut low: Vec<String> = tokens.iter().map(|t| t.to_lowercase()).collect();
    // "summer of 2023" is "summer 2023".
    for i in (1..low.len().saturating_sub(1)).rev() {
        let named = month_of(&low[i - 1]).is_some() || season(&low[i - 1], 2000).is_some();
        if matches!(low[i].as_str(), "of" | "in") && named && year_of(&low[i + 1]).is_some() {
            low.remove(i);
            tokens.remove(i);
            quoted.remove(i);
        }
    }
    let mut dates = Vec::new();
    let (mut text, mut small, mut said) = (Vec::new(), Vec::new(), Vec::new());
    let mut i = 0;
    while i < tokens.len() {
        let a = &low[i];
        let b = if i + 1 < tokens.len() { low[i + 1].as_str() } else { "" };
        let pair = format!("{a} {b}").trim().to_string();
        let relative = match pair.as_str() {
            "last year" | "this year" => {
                let y = today.year() - i32::from(a == "last");
                NaiveDate::from_ymd_opt(y, 1, 1).zip(NaiveDate::from_ymd_opt(y, 12, 31))
            }
            "last month" | "this month" => {
                let this = today - Duration::days(i64::from(today.day0()));
                let day = if a == "last" { this - Duration::days(1) } else { today };
                let end = month_end(day.year(), day.month());
                Some((end - Duration::days(i64::from(end.day0())), end))
            }
            // The latest one that is over.
            _ if a == "last" => (0..3).filter_map(|n| season(b, today.year() - n)).find(|(_, end)| *end < today),
            // January belongs to the winter that started the year before.
            _ if a == "this" => season(b, today.year() - i32::from(b == "winter" && today.month() < 12)),
            _ => year_of(b).and_then(|y| season(a, y)).or_else(|| year_of(a).and_then(|y| season(b, y))),
        };
        if let Some(range) = relative {
            dates.push(range);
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
        said.push(tokens[i].clone());
        let filler = !quoted[i] && FILLER.contains(&a.as_str());
        if filler { &mut small } else { &mut text }.push(tokens[i].clone());
        i += 1;
    }
    if text.is_empty() && dates.is_empty() {
        text = small;
    }
    Parsed { dates, text, said }
}

const FAV: &[&str] = &["fav", "favorite", "favorites", "favourite", "favourites"];
/// Matched anywhere in the text. What is in a picture is matched by whole words instead, because
/// "car" inside "card" is noise.
const FIELDS: &[&str] = &["name", "dir", "camera", "city", "region", "country", "albums"];

/// A word is one of the words in someone's name.
const NAMED: &str = "instr(' '||lower(p.name)||' ', ' '||lower(?)||' ')>0";
/// Photos of whoever has the word in their name.
const SHOWS: &str = "quick IN (SELECT f.quick FROM people p JOIN bunches b ON b.person=p.id JOIN faces f ON f.bunch=b.id WHERE instr(' '||lower(p.name)||' ', ' '||lower(?)||' ')>0)";

/// The search as a condition. `limits` keeps dates, favorites and albums, and leaves out what
/// would be in the picture.
pub fn clause(q: &str, today: NaiveDate, limits: bool) -> (String, Vec<String>) {
    let parsed = parse(q, today);
    let mut where_ = Vec::new();
    let mut args: Vec<String> = Vec::new();
    for (start, end) in parsed.dates {
        where_.push(format!("substr(taken,1,10)>=? AND {}<=?", crate::dates::LAST_DAY));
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
        if limits {
            // A word that is someone's name still counts.
            text_where.push(format!("(NOT EXISTS (SELECT 1 FROM people p WHERE {NAMED}) OR {SHOWS})"));
            text_args.extend([token.clone(), token.clone()]);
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
        bits.push(SHOWS.into());
        text_where.push(format!("({})", bits.join(" OR ")));
        for _c in &cols {
            text_args.extend(forms.clone());
        }
        text_args.push(token.clone());
        text_args.push(format!("{{place labels ocr}} : \"{}\"", token.replace('"', " ")));
        text_args.push(token.clone());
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

    #[test]
    fn parse_seasons() {
        let d = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).unwrap();
        let on = |q: &str, today| parse(q, today).dates;
        let (january, august, december) = (d(2027, 1, 1), d(2026, 8, 31), d(2026, 12, 5));
        assert_eq!(on("summer 2023", january), [(d(2023, 6, 1), d(2023, 8, 31))]);
        assert_eq!(on("summer of 2023", january), on("summer 2023", january));
        assert_eq!(on("july of 2022", january), [(d(2022, 7, 1), d(2022, 7, 31))]);
        assert_eq!(on("2023 fall", january), [(d(2023, 9, 1), d(2023, 11, 30))]);
        assert_eq!(on("winter 2023", january), [(d(2023, 12, 1), d(2024, 2, 29))]);
        assert_eq!(on("last winter", january), [(d(2025, 12, 1), d(2026, 2, 28))]);
        assert_eq!(on("this winter", january), [(d(2026, 12, 1), d(2027, 2, 28))]);
        assert_eq!(on("this winter", december), on("this winter", january));
        assert_eq!(on("last summer", august), [(d(2025, 6, 1), d(2025, 8, 31))]);
        assert_eq!(on("last autumn", december), [(d(2026, 9, 1), d(2026, 11, 30))]);
        assert_eq!(on("last month", january), [(d(2026, 12, 1), d(2026, 12, 31))]);
        assert_eq!(on("this year", january), [(d(2027, 1, 1), d(2027, 12, 31))]);
        assert!(on("last call", january).is_empty());
        assert_eq!(parse("spring roll", january).text, ["spring", "roll"]);
    }

    #[test]
    fn small_words_do_not_have_to_match() {
        let today = NaiveDate::from_ymd_opt(2027, 1, 1).unwrap();
        let p = parse("Photos of my dog on the beach from summer 2023", today);
        assert_eq!((p.text.join(" ").as_str(), p.dates.len(), p.phrase(&[]).as_str()), ("dog beach", 1, "dog on the beach"));
        let text = |q: &str| parse(q, today).text.join(" ");
        assert_eq!(text("photos from 2023"), "");
        assert_eq!(text("the"), "the", "nothing else to go by");
        assert_eq!(text("\"photos of\" cats"), "photos of cats");
        assert_eq!(parse("favorites album:Trip a red car", today).phrase(&[]), "red car");
        assert_eq!(parse("pictures from 2023", today).phrase(&[]), "");
    }
}
