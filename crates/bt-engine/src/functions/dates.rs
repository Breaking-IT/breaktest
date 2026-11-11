//! Java date-pattern subset used by imported plans; unsupported tokens fail explicitly.
use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, TimeZone};
pub fn pattern(format: &str) -> Result<String, String> {
    let format = match format {
        "YMD" => "yyyyMMdd",
        "HMS" => "HHmmss",
        "YMDHMS" => "yyyyMMdd-HHmmss",
        other => other,
    };
    let chars: Vec<char> = format.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\'' {
            if chars.get(i + 1) == Some(&'\'') {
                out.push('\'');
                i += 2;
                continue;
            }
            i += 1;
            let mut closed = false;
            while i < chars.len() {
                if chars[i] == '\'' {
                    if i + 1 < chars.len() && chars[i + 1] == '\'' {
                        out.push('\'');
                        i += 2;
                        continue;
                    }
                    i += 1;
                    closed = true;
                    break;
                }
                if chars[i] == '%' {
                    out.push('%')
                }
                out.push(chars[i]);
                i += 1;
            }
            if !closed {
                return Err("unclosed date pattern quote".into());
            }
            continue;
        }
        if !c.is_ascii_alphabetic() {
            if c == '%' {
                out.push('%')
            }
            out.push(c);
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && chars[i] == c {
            i += 1;
        }
        let n = i - start;
        out.push_str(match (c, n) {
            ('y' | 'u', 2) => "%y",
            ('y' | 'u', _) => "%Y",
            ('M', 1) => "%-m",
            ('M', 2) => "%m",
            ('M', 3) => "%b",
            ('M', 4) => "%B",
            ('d', 1) => "%-d",
            ('d', 2) => "%d",
            ('D', _) => "%j",
            ('H', 1) => "%-H",
            ('H', 2) => "%H",
            ('h', _) => "%I",
            ('m', 1) => "%-M",
            ('m', 2) => "%M",
            ('s', 1) => "%-S",
            ('s', 2) => "%S",
            ('S', 3) => "%3f",
            ('E', 1..=3) => "%a",
            ('E', 4) => "%A",
            ('a', _) => "%p",
            ('X', 1) => return Err("use XX or XXX for an explicit numeric time-zone offset".into()),
            ('X', 2) | ('Z', _) => "%z",
            ('X', 3) => "%:z",
            ('z', _) => "%Z",
            _ => {
                return Err(format!(
                    "unsupported Java date pattern token {}",
                    std::iter::repeat_n(c, n).collect::<String>()
                ));
            }
        });
    }
    Ok(out)
}
fn formatted(date: DateTime<Local>, format: &str) -> Result<String, String> {
    if format.is_empty() {
        return Ok(date.timestamp_millis().to_string());
    }
    if let Some(divisor) = format.strip_prefix('/') {
        let n = divisor
            .parse::<i64>()
            .map_err(|_| "invalid epoch divisor")?;
        return date
            .timestamp_millis()
            .checked_div(n)
            .map(|n| n.to_string())
            .ok_or_else(|| "invalid epoch divisor".into());
    }
    let format = pattern(format)?;
    let mut out = String::new();
    use std::fmt::Write;
    write!(&mut out, "{}", date.format(&format)).map_err(|_| "invalid date format")?;
    Ok(out)
}
pub fn time(format: &str) -> Result<String, String> {
    formatted(Local::now(), format)
}
pub fn shift(format: &str, amount: &str, base: Option<&str>) -> Result<String, String> {
    let date = match base.filter(|s| !s.is_empty()) {
        None => Local::now(),
        Some(s) if format.is_empty() => Local
            .timestamp_millis_opt(
                s.parse()
                    .map_err(|_| "timeShift base needs epoch milliseconds")?,
            )
            .single()
            .ok_or("invalid epoch")?,
        Some(s) => {
            let p = pattern(format)?;
            if let Ok(dt) = DateTime::parse_from_str(s, &p) {
                dt.with_timezone(&Local)
            } else {
                let dt = NaiveDateTime::parse_from_str(s, &p)
                    .or_else(|_| {
                        NaiveDate::parse_from_str(s, &p).map(|d| d.and_hms_opt(0, 0, 0).unwrap())
                    })
                    .map_err(|_| "timeShift date does not match its format")?;
                Local
                    .from_local_datetime(&dt)
                    .single()
                    .ok_or("timeShift date is ambiguous or invalid in local timezone")?
            }
        }
    };
    let millis = duration_ms(amount)?;
    formatted(
        date.checked_add_signed(chrono::Duration::milliseconds(millis))
            .ok_or("timeShift date overflow")?,
        format,
    )
}
fn duration_ms(value: &str) -> Result<i64, String> {
    if value.is_empty() {
        return Ok(0);
    }
    let (sign, value) = if let Some(s) = value.strip_prefix('-') {
        (-1., s)
    } else {
        (1., value)
    };
    let value = value
        .strip_prefix('P')
        .ok_or("timeShift expects an ISO duration such as P2D or PT1H")?;
    let mut total = 0.;
    let mut number = String::new();
    let mut time = false;
    let mut fields = 0;
    for c in value.chars() {
        if c == 'T' && number.is_empty() && !time {
            time = true;
            continue;
        }
        if c.is_ascii_digit() || c == '.' || c == '-' || c == '+' {
            number.push(c);
            continue;
        }
        let n = number
            .parse::<f64>()
            .map_err(|_| "invalid ISO duration number")?;
        number.clear();
        let seconds = match (c, time) {
            ('D', false) => 86400.,
            ('H', true) => 3600.,
            ('M', true) => 60.,
            ('S', true) => 1.,
            _ => return Err("timeShift supports days, hours, minutes and seconds".into()),
        };
        total += n * seconds;
        fields += 1;
    }
    let ms = total * 1000. * sign;
    if !number.is_empty() || fields == 0 || !ms.is_finite() || ms.abs() > i64::MAX as f64 {
        return Err("invalid ISO duration".into());
    }
    Ok(ms as i64)
}
