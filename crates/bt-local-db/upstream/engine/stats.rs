use super::*;
#[derive(Default, Clone)]
pub struct Stats {
    pub count: i64,
    pub errors: i64,
    pub successful: i64,
    pub sum: [i64; 5],
    pub n: [i64; 5],
    pub min: Option<i32>,
    pub max: Option<i32>,
    pub all: Hist,
    pub success: Hist,
}
impl Stats {
    pub fn add(&mut self, r: &Row, success: Option<bool>) {
        self.add_values([6,5,4,3,2].map(|j|r[j].as_ref().map(|v|i32v(v))),success);
    }
    pub fn add_values(&mut self, values:[Option<i32>;5], success:Option<bool>) {
        self.count+=1;self.errors+=i64::from(success==Some(false));self.successful+=i64::from(success==Some(true));
        for (i,value) in values.into_iter().enumerate() {
            if let Some(x)=value {
                if i==2 && x<0 {continue;}
                self.sum[i]+=x as i64;self.n[i]+=1;
                if i==0 {
                    self.min=Some(self.min.map_or(x,|v|v.min(x)));self.max=Some(self.max.map_or(x,|v|v.max(x)));
                    #[cfg(feature = "histogram-bench")]
                    if !super::live::histogram_bench::ENABLED.load(std::sync::atomic::Ordering::Relaxed) {continue;}
                    self.all.add(x,1);
                    if success==Some(true) {self.success.add(x,1);}
                }
            }
        }
    }
    pub fn merge_scalar(&mut self, b: &Self) {
        self.count += b.count;
        self.errors += b.errors;
        self.successful += b.successful;
        for i in 0..5 {
            self.sum[i] += b.sum[i];
            self.n[i] += b.n[i]
        }
        if let Some(x) = b.min {
            self.min = Some(self.min.map_or(x, |a| a.min(x)))
        }
        if let Some(x) = b.max {
            self.max = Some(self.max.map_or(x, |a| a.max(x)))
        }
    }
    pub fn merge(&mut self, b: &Self) {
        self.merge_scalar(b);
        self.all.merge(&b.all);
        self.success.merge(&b.success);
    }
    pub fn row(&self, second: i64, group: u32, hist: bool) -> Row {
        let mut r = vec![
            i64cell(second),
            i32cell(group as i32),
            i64cell(self.count),
            i64cell(self.errors),
            i64cell(self.successful),
        ];
        for i in 0..5 {
            r.push(i64cell(self.sum[i]));
            r.push(i64cell(self.n[i]));
        }
        r.push(self.min.and_then(i32cell));
        r.push(self.max.and_then(i32cell));
        if hist {
            r.push(Some(hist_encode(&self.all)));
            r.push(Some(hist_encode(&self.success)));
        }
        r
    }
    pub fn from_row(r: &Row, hist: bool) -> Self {
        let mut s = Self {
            count: int64(&r[2]),
            errors: int64(&r[3]),
            successful: int64(&r[4]),
            min: r[15].as_ref().map(|v| i32v(v)),
            max: r[16].as_ref().map(|v| i32v(v)),
            ..Default::default()
        };
        for i in 0..5 {
            s.sum[i] = int64(&r[5 + 2 * i]);
            s.n[i] = int64(&r[6 + 2 * i]);
        }
        if hist {
            s.all = hist_decode(r[17].as_ref().unwrap()).into();
            s.success = hist_decode(r[18].as_ref().unwrap()).into()
        }
        s
    }
    pub fn sql_row(&self, second: i64, group: &Row, run: &str) -> Row {
        let mut r = vec![
            i64cell(second),
            Some(run.as_bytes().to_vec()),
            group[1].clone(),
            group[0].clone(),
        ];
        for i in 0..3 {
            r.push(crate::numeric::mean(self.sum[i], self.n[i]));
        }
        r.push(i64cell(self.count));
        r.push(i64cell(self.errors));
        for i in 3..5 {
            r.push(if self.n[i] > 0 {
                i64cell(self.sum[i])
            } else {
                None
            })
        }
        r
    }
}
pub fn columns(hist: bool) -> Vec<(String, String)> {
    let mut c = vec![
        ("bucket".into(), "timestamp with time zone".into()),
        ("group_id".into(), "integer".into()),
    ];
    for n in [
        "count",
        "errors",
        "successful",
        "rt_sum",
        "rt_n",
        "latency_sum",
        "latency_n",
        "connect_sum",
        "connect_n",
        "bytes_in_sum",
        "bytes_in_n",
        "bytes_out_sum",
        "bytes_out_n",
    ] {
        c.push((n.into(), "bigint".into()));
    }
    c.push(("min".into(), "integer".into()));
    c.push(("max".into(), "integer".into()));
    if hist {
        c.push(("all_histogram".into(), "bytea".into()));
        c.push(("success_histogram".into(), "bytea".into()));
    }
    c
}
fn put(mut v: u64, b: &mut Vec<u8>) {
    while v >= 128 {
        b.push((v as u8) | 128);
        v >>= 7
    }
    b.push(v as u8)
}
fn get(b: &mut &[u8]) -> u64 {
    let mut v = 0;
    for shift in (0..=63).step_by(7) {
        let x = take(b, 1)[0];
        assert!(shift < 63 || x <= 1);
        v |= ((x & 127) as u64) << shift;
        if x < 128 {
            return v;
        }
    }
    panic!("varint overflow")
}
/// Ordered (value, count) pairs of an exact histogram.
pub trait Pairs {
    fn pairs(&self) -> impl Iterator<Item = (i32, u64)> + '_;
    fn distinct(&self) -> usize;
}
impl Pairs for Hist {
    fn pairs(&self) -> impl Iterator<Item = (i32, u64)> + '_ {self.iter()}
    fn distinct(&self) -> usize {self.len()}
}
impl Pairs for BTreeMap<i32, u64> {
    fn pairs(&self) -> impl Iterator<Item = (i32, u64)> + '_ {self.iter().map(|(&k, &n)| (k, n))}
    fn distinct(&self) -> usize {self.len()}
}
pub fn hist_encode(h: &impl Pairs) -> Vec<u8> {
    let mut b = vec![];
    put(h.distinct() as u64, &mut b);
    let mut prev = i32::MIN as i64;
    for (x, n) in h.pairs() {
        put((x as i64 - prev) as u64, &mut b);
        put(n, &mut b);
        prev = x as i64;
    }
    b
}
pub fn hist_decode(mut b: &[u8]) -> BTreeMap<i32, u64> {
    let mut h = BTreeMap::new();
    let n = get(&mut b);
    assert!(n <= 1_000_000);
    let mut prev = i32::MIN as i64;
    for _ in 0..n {
        prev += get(&mut b) as i64;
        let x = i32::try_from(prev).unwrap();
        let count = get(&mut b);
        assert!(count > 0 && h.insert(x, count).is_none());
    }
    assert!(b.is_empty());
    h
}
pub fn percentiles(h: &impl Pairs) -> Value {
    let n: u64 = h.pairs().map(|(_, n)| n).sum();
    if n == 0 {
        return Value::Null;
    }
    let rank = |rank: u64| {
        let mut total = 0;
        for (x, count) in h.pairs() {
            total += count;
            if total > rank {
                return x as f64;
            }
        }
        panic!("hist rank")
    };
    json!([0.5, 0.75, 0.9, 0.95, 0.99].map(|p| {
        let x = p * (n - 1) as f64;
        let lo = rank(x.floor() as u64);
        // Match the PostgreSQL benchmark build's single-rounding float8 lerp.
        // Separate multiplication/addition differs by one ULP on real NLO tails.
        (rank(x.ceil() as u64) - lo).mul_add(x - x.floor(), lo)
    }))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn postgres_float8_lerp_large_nlo_tails() {
        let buy = percentiles(&BTreeMap::from([(11536,119),(12220,2)]));
        let tickets = percentiles(&BTreeMap::from([(12120,99),(14094,6)]));
        assert_eq!(buy[4].as_f64().unwrap().to_bits(),12083.199999999999_f64.to_bits());
        assert_eq!(tickets[3].as_f64().unwrap().to_bits(),13699.199999999995_f64.to_bits());
    }

    #[test]
    fn exact_histogram_duplicates_nulls_extremes() {
        let h = BTreeMap::from([(i32::MIN, 1), (2, 3), (i32::MAX, 1)]);
        assert_eq!(hist_decode(&hist_encode(&h)), h);
        assert_eq!(percentiles(&BTreeMap::<i32, u64>::new()), Value::Null);
        assert_eq!(
            percentiles(&BTreeMap::from([(1, 1), (2, 2), (100, 1)]))[0],
            2.0
        );
        let mut a = Stats::default();
        let row = vec![
            i64cell(-1),
            i32cell(0),
            None,
            i32cell(30),
            None,
            None,
            i32cell(100),
        ];
        a.add(&row, Some(true));
        a.add(&vec![None; 7], None);
        assert_eq!(a.count, 2);
        assert_eq!(a.n, [1, 0, 0, 1, 0]);
        assert_eq!(a.successful, 1);
        assert_eq!(Stats::from_row(&a.row(-1, 0, true), true).all, a.all);
    }
}

#[cfg(test)]
mod connect_null_tests {
    use super::*;
    #[test]
    fn unavailable_connect_is_excluded_but_zero_is_kept() {
        let mut stats=Stats::default();
        for value in [Some(-1),Some(0),Some(5),None] {
            stats.add(&vec![i64cell(0),i32cell(0),None,None,value.and_then(i32cell),None,i32cell(10)],Some(true));
        }
        assert_eq!(stats.count,4);assert_eq!(stats.sum[2],5);assert_eq!(stats.n[2],2);
    }
}
