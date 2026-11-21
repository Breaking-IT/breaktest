//! Exact PostgreSQL-compatible integer averages.
// PostgreSQL integer AVG selects at least NUMERIC_MIN_SIG_DIGITS=16 in base 10000,
// then rounds half away from zero. Store the exact resulting decimal, never float.
pub fn mean(sum: i64, n: i64) -> Option<Vec<u8>> {
    if n == 0 {
        return None;
    }
    let digit = |mut x: i128| {
        let mut weight = 0;
        while x >= 10000 {
            x /= 10000;
            weight += 1;
        }
        (weight, x)
    };
    let a = (sum as i128).abs();
    let (w1, d1) = digit(a);
    let (w2, d2) = digit(n as i128);
    let qweight = w1 - w2 - if d1 <= d2 { 1 } else { 0 };
    let scale = (16 - qweight * 4).max(0) as u32;
    let factor = 10i128.checked_pow(scale).unwrap();
    let scaled = a.checked_mul(factor).unwrap();
    let rounded = (scaled + (n as i128) / 2) / (n as i128);
    let sign = if sum < 0 && rounded != 0 { "-" } else { "" };
    Some(
        format!(
            "{sign}{}.{:0width$}",
            rounded / factor,
            rounded % factor,
            width = scale as usize
        )
        .into_bytes(),
    )
}
