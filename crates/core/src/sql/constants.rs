//! Constants that PostgreSQL computes when it reads them, and gives back in its own form: `'30 min'` as
//! `'00:30:00'`, `1e3` as `1000`. Only what is the same on every server: not `'now'`, nor a time without
//! its offset where one counts.

/// Digits only: `parse` takes a sign too.
fn digits(s: &str) -> Option<i64> {
    if s.is_empty() || s.len() > 9 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

/// A number written in any way, in decimals as `numeric` keeps them: `1e3` is `1000`, `.50` is `0.50`.
pub(super) fn number(s: &str) -> Option<String> {
    let (sign, s) = s.strip_prefix('-').map_or(("", s), |s| ("-", s));
    let (mantissa, exponent) = s.split_once(['e', 'E']).unwrap_or((s, "0"));
    let exponent: i64 = exponent.parse().ok().filter(|e: &i64| e.abs() < 100)?;
    let (whole, decimals) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    // `1_000`: one between two digits.
    let part = |s: &str| (s.is_empty() || s.split('_').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))).then(|| s.replace('_', ""));
    let (whole, decimals) = (part(whole)?, part(decimals)?);
    if whole.is_empty() && decimals.is_empty() {
        return None;
    }
    let scale = (decimals.len() as i64 - exponent).max(0) as usize;
    let mut all = whole + &decimals;
    all.extend(std::iter::repeat_n('0', (exponent - decimals.len() as i64).max(0) as usize));
    let all = format!("{}{}", "0".repeat((scale + 1).saturating_sub(all.len())), all);
    let (whole, decimals) = all.split_at(all.len() - scale);
    let whole = Some(whole.trim_start_matches('0')).filter(|w| !w.is_empty()).unwrap_or("0");
    let zero = whole == "0" && decimals.bytes().all(|b| b == b'0');
    Some(format!("{}{whole}{}{decimals}", if zero { "" } else { sign }, if scale > 0 { "." } else { "" }))
}

/// `2022-04-01 01:00:00+01` in seconds; `None` without a date, a time and an offset in digits.
pub(crate) fn instant(s: &str) -> Option<i64> {
    let (day, rest) = s.split_once(' ')?;
    let at = rest.rfind(['+', '-'])?;
    let numbers = |s: &str, by: char| s.split(by).map(|n| n.parse::<i64>().ok().filter(|_| n.bytes().all(|b| b.is_ascii_digit()))).collect::<Option<Vec<_>>>();
    let ([y, m, d], [h, min, s]) = (numbers(day, '-')?.try_into().ok()?, numbers(&rest[..at], ':')?.try_into().ok()?);
    let (hours, minutes) = match numbers(&rest[at + 1..], ':')?[..] {
        [h] => (h, 0),
        [h, m] => (h, m),
        _ => return None,
    };
    if !((1..=12).contains(&m) && (1..=31).contains(&d) && hours < 16) {
        return None;
    }
    // Days from the civil calendar, with years that start in March.
    let (y, m) = if m > 2 { (y, m - 3) } else { (y - 1, m + 9) };
    let days = y * 365 + y / 4 - y / 100 + y / 400 + (153 * m + 2) / 5 + d;
    let offset = (hours * 60 + minutes) * if rest.as_bytes()[at] == b'-' { -60 } else { 60 };
    Some(days * 86400 + h * 3600 + min * 60 + s - offset)
}

/// As a `double precision` with no more digits than it keeps.
fn float(s: &str) -> Option<String> {
    let n = number(s).filter(|n| n.bytes().filter(u8::is_ascii_digit).count() <= 15)?;
    Some(if n.contains('.') { n.trim_end_matches('0').trim_end_matches('.').to_string() } else { n })
}

fn date(s: &str) -> Option<String> {
    let [y, m, d] = s.split('-').map(digits).collect::<Option<Vec<_>>>()?.try_into().ok()?;
    let last = match m {
        2 if y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    // With four digits first, the order does not depend on the settings.
    (s.find('-') == Some(4) && y > 0 && (1..=12).contains(&m) && (1..=last).contains(&d)).then(|| format!("{y:04}-{m:02}-{d:02}"))
}

/// Hours, and the rest in microseconds.
fn clock(s: &str) -> Option<(i64, i64)> {
    let (s, fraction) = s.split_once('.').unwrap_or((s, "0"));
    let micros = digits(fraction).filter(|_| fraction.len() <= 6)? * 10i64.pow(6 - fraction.len() as u32);
    let parts = s.split(':').map(digits).collect::<Option<Vec<_>>>()?;
    let (h, m, sec) = match parts[..] {
        [h, m] if fraction == "0" => (h, m, 0),
        [h, m, sec] => (h, m, sec),
        _ => return None,
    };
    (m < 60 && sec < 60).then_some((h, (m * 60 + sec) * 1_000_000 + micros))
}

fn time(s: &str) -> Option<String> {
    let (h, rest) = clock(s).filter(|(h, _)| *h < 24)?;
    let (seconds, micros) = (rest / 1_000_000, rest % 1_000_000);
    let fraction = if micros == 0 { String::new() } else { format!(".{micros:06}").trim_end_matches('0').to_string() };
    Some(format!("{h:02}:{:02}:{:02}{fraction}", seconds / 60, seconds % 60))
}

fn timestamp(s: &str) -> Option<String> {
    let (day, at) = s.split_once([' ', 'T']).unwrap_or((s, "00:00"));
    Some(format!("{} {}", date(day)?, time(at)?))
}

fn time_with_offset(s: &str) -> Option<String> {
    let (at, offset) = s.split_at(s.rfind(['+', '-'])?);
    digits(&offset[1..]).filter(|_| offset.len() == 3)?;
    Some(format!("{}{offset}", time(at)?))
}

/// Months, days and microseconds: PostgreSQL keeps them apart.
fn interval(s: &str) -> Option<String> {
    let (mut months, mut days, mut micros) = (0i64, 0i64, 0i64);
    let mut words = s.split_whitespace();
    let mut signs = vec![];
    while let Some(word) = words.next() {
        let (sign, n) = match word.as_bytes().first()? {
            b'-' => (-1, &word[1..]),
            b'+' => (1, &word[1..]),
            _ => (1, word),
        };
        signs.push((sign, n.len() < word.len()));
        if n.contains(':') {
            let (h, rest) = clock(n)?;
            micros += sign * (h * 3_600_000_000 + rest);
            continue;
        }
        let n = sign * digits(n)?;
        let unit = match words.next() {
            Some(u) => u.to_lowercase(),
            // A number alone is in seconds.
            None if signs.len() == 1 => "second".into(),
            None => return None,
        };
        match unit.as_str() {
            "year" | "years" => months += n * 12,
            "month" | "months" | "mon" | "mons" => months += n,
            "week" | "weeks" => days += n * 7,
            "day" | "days" => days += n,
            "hour" | "hours" => micros += n * 3_600_000_000,
            "minute" | "minutes" | "min" | "mins" => micros += n * 60_000_000,
            "second" | "seconds" | "sec" | "secs" => micros += n * 1_000_000,
            _ => return None,
        }
    }
    // With some settings a first `-` counts for what follows without a sign.
    let unclear = signs.first().is_some_and(|s| s.0 < 0) && signs.iter().skip(1).any(|s| !s.1);
    (!signs.is_empty() && !unclear).then(|| format!("{months} months {days} days {micros} microseconds"))
}

fn uuid(s: &str) -> Option<String> {
    let usual = s.len() == 36 && s.char_indices().all(|(i, c)| if matches!(i, 8 | 13 | 18 | 23) { c == '-' } else { c.is_ascii_hexdigit() });
    usual.then(|| s.to_lowercase())
}

/// `{a, b}`, with nothing in quotes and no array inside.
fn array(s: &str) -> Option<String> {
    let items = s.trim().strip_prefix('{')?.strip_suffix('}')?;
    (!items.contains(['"', '\\', '{', '}'])).then(|| format!("{{{}}}", items.split(',').map(str::trim).collect::<Vec<_>>().join(",")))
}

/// The keys of a `jsonb` have no order. Decimal numbers keep digits that would be lost here.
fn jsonb(s: &str) -> Option<String> {
    fn whole(v: &serde_json::Value) -> bool {
        match v {
            serde_json::Value::Number(n) => !n.is_f64(),
            serde_json::Value::Array(a) => a.iter().all(whole),
            serde_json::Value::Object(m) => m.values().all(whole),
            _ => true,
        }
    }
    let mut v: serde_json::Value = serde_json::from_str(s).ok().filter(whole)?;
    v.sort_all_objects();
    Some(v.to_string())
}

/// A constant of this type in one form; `None` for the types and the texts that are not known.
pub(super) fn canonical(s: &str, data_type: &str) -> Option<String> {
    match data_type {
        "date" => date(s),
        "time" => time(s),
        "timetz" => time_with_offset(s),
        "timestamp" => timestamp(s),
        "timestamptz" => instant(s).map(|n| format!("{n} seconds")),
        "interval" => interval(s),
        "float4" | "float8" => float(s),
        "uuid" => uuid(s),
        "jsonb" => jsonb(s),
        t if t.ends_with("[]") => array(s),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_in_decimals() {
        for (a, b) in [("1e3", "1000"), ("1.5e-3", "0.0015"), ("5.", "5"), (".50", "0.50"), ("1_000.5", "1000.5"), ("1.50E1", "15.0"), ("007", "7"), ("-1e2", "-100"), ("-0.0", "0.0"), ("12", "12"), ("1.25e1", "12.5"), ("0", "0")] {
            assert_eq!(number(a).as_deref(), Some(b), "{a}");
        }
        for s in ["", ".", "e3", "1e", "1__0", "_1", "NaN", "Infinity", "1e999", "0x10", "1 0", "--1"] {
            assert_eq!(number(s), None, "{s}");
        }
    }

    #[test]
    fn the_same_value_has_one_form() {
        for (t, a, b) in [
            ("date", "2020-1-5", "2020-01-05"),
            ("time", "9:00", "09:00:00"),
            ("time", "09:00:00.50", "09:00:00.5"),
            ("timetz", "10:30+02", "10:30:00+02"),
            ("timestamp", "2020-01-05", "2020-01-05 00:00:00"),
            ("timestamp", "2020-01-05T10:30", "2020-01-05 10:30:00"),
            ("timestamptz", "2020-01-05 10:00:00+01", "2020-01-05 09:00:00+00"),
            ("interval", "30 min", "00:30:00"),
            ("interval", "1 week", "7 days"),
            ("interval", "90 minutes", "01:30:00"),
            ("interval", "1 year 2 months", "1 year 2 mons"),
            ("interval", "1 month 2 days 3 seconds", "1 mon 2 days 00:00:03"),
            ("interval", "-1 day", "-1 days"),
            ("interval", "0", "00:00:00"),
            ("float8", "1e3", "1000"),
            ("float8", "1.50", "1.5"),
            ("uuid", "A0EEBC99-9C0B-4EF8-BB6D-6BB9BD380A11", "a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11"),
            ("int4[]", "{1, 2}", "{1,2}"),
            ("jsonb", r#"{"b":1,"a":[2]}"#, r#"{"a": [2], "b": 1}"#),
        ] {
            assert!(canonical(a, t).is_some() && canonical(a, t) == canonical(b, t), "{t} {a} {b}");
        }
        for (t, a, b) in [("interval", "1 mon", "30 days"), ("interval", "24 hours", "1 day"), ("time", "1:00", "10:00"), ("jsonb", "[1,2]", "[2,1]"), ("interval", "-1 days +02:00", "-1 days -02:00")] {
            assert!(canonical(a, t).is_some() && canonical(a, t) != canonical(b, t), "{t} {a} {b}");
        }
    }

    /// What depends on the server, or is not known, stays as it is.
    #[test]
    fn the_rest_has_none() {
        for (t, s) in [
            ("date", "now"), ("date", "today"), ("date", "1/2/2020"), ("date", "2023-02-29"), ("date", "20-1-5"), ("time", "24:00"), ("time", "10:60"), ("time", "10:30 PM"), ("time", "10"),
            ("timestamp", "2020-01-05 10:00:00+01"), ("timestamptz", "2020-01-05 10:00:00"), ("timestamptz", "2020-01-05"), ("timetz", "10:30"), ("interval", "1 day ago"), ("interval", "P1D"),
            ("interval", "1 2:03"), ("interval", "-1 day 02:00"), ("interval", "1.5 hours"), ("interval", ""), ("float8", "0.1234567890123456"), ("uuid", "{a0eebc99}"), ("text[]", "{\"a, b\"}"),
            ("jsonb", "{\"a\": 1.0}"), ("text", "a"), ("json", "{ }"),
        ] {
            assert_eq!(canonical(s, t), None, "{t} {s}");
        }
    }
}
