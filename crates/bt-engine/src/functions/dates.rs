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
            // The week-based year, as in ISO weeks.
            ('Y', 2) => "%g",
            ('Y', _) => "%G",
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
    let (months, millis) = duration(amount)?;
    let date = match months {
        0 => Some(date),
        m if m > 0 => date.checked_add_months(chrono::Months::new(m.unsigned_abs())),
        m => date.checked_sub_months(chrono::Months::new(m.unsigned_abs())),
    }
    .and_then(|date| date.checked_add_signed(chrono::Duration::milliseconds(millis)))
    .ok_or("timeShift date overflow")?;
    formatted(date, format)
}
/// An ISO duration as whole months (its years and months, applied by the calendar as a day of
/// a month that is too short becomes the month's last day) and milliseconds.
fn duration(value: &str) -> Result<(i32, i64), String> {
    if value.is_empty() {
        return Ok((0, 0));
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
    let mut months = 0i32;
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
            ('Y' | 'M', false) => {
                if n.fract() != 0. || n.abs() > 1e6 {
                    return Err("timeShift takes whole years and months".into());
                }
                months += n as i32 * if c == 'Y' { 12 } else { 1 };
                fields += 1;
                continue;
            }
            ('W', false) => 7. * 86400.,
            ('D', false) => 86400.,
            ('H', true) => 3600.,
            ('M', true) => 60.,
            ('S', true) => 1.,
            _ => {
                return Err(
                    "timeShift supports years, months, weeks, days, hours, minutes and seconds"
                        .into(),
                );
            }
        };
        total += n * seconds;
        fields += 1;
    }
    let ms = total * 1000. * sign;
    if !number.is_empty() || fields == 0 || !ms.is_finite() || ms.abs() > i64::MAX as f64 {
        return Err("invalid ISO duration".into());
    }
    Ok(((months as f64 * sign) as i32, ms.round() as i64))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_take_calendar_months_and_years() {
        assert_eq!(duration("P3M"), Ok((3, 0)));
        assert_eq!(duration("P-1M"), Ok((-1, 0)));
        assert_eq!(duration("-P1Y2M"), Ok((-14, 0)));
        assert_eq!(duration("P1MT2H"), Ok((1, 7_200_000)));
        assert_eq!(duration("P2W"), Ok((0, 14 * 86_400_000)));
        assert_eq!(duration("PT-0.25S"), Ok((0, -250)));
        assert!(duration("P1.5M").is_err());
        let base = "2026-01-31";
        assert_eq!(
            shift("yyyy-MM-dd", "P1M", Some(base)).unwrap(),
            "2026-02-28"
        );
        assert_eq!(
            shift("yyyy-MM-dd", "P-2M", Some(base)).unwrap(),
            "2025-11-30"
        );
        assert_eq!(
            shift("yyyy-MM-dd", "P1Y", Some(base)).unwrap(),
            "2027-01-31"
        );
    }

    #[test]
    fn the_week_based_year_is_a_pattern() {
        assert_eq!(pattern("YYYY-MM-dd").unwrap(), "%G-%m-%d");
        assert_eq!(pattern("YY").unwrap(), "%g");
    }
}
