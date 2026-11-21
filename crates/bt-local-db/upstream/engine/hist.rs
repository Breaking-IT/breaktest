//! Exact value histogram. Most values sit in a dense counts window, so adding
//! or merging a value is an array increment instead of a B-tree search under
//! the run lock; values outside the window stay in a short sorted list.
//! Iteration is always in ascending value order, as with the BTreeMap it replaces.
use super::*;

/// Sorted values kept before a dense window is placed. A batch's histogram per
/// second and sampler stays sparse, so merging it costs its own values only.
const SPARSE_LIMIT: usize = 128;
/// Largest dense window (512 KiB of counts).
const MAX_WINDOW: usize = 1 << 16;

#[derive(Clone, Default, Debug)]
pub struct Hist {
    lo: i64,
    dense: Vec<u64>,
    dense_len: usize,
    // Sorted, never inside the dense window.
    sparse: Vec<(i32, u64)>,
    sparse_limit: usize,
}
impl Hist {
    pub fn len(&self) -> usize {
        self.dense_len + self.sparse.len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    fn slot(&self, k: i32) -> Option<usize> {
        let i = k as i64 - self.lo;
        (i >= 0 && (i as usize) < self.dense.len()).then_some(i as usize)
    }
    pub fn add(&mut self, k: i32, n: u64) {
        if n == 0 {
            return;
        }
        if let Some(i) = self.slot(k) {
            let c = &mut self.dense[i];
            self.dense_len += usize::from(*c == 0);
            *c += n;
            return;
        }
        match self.sparse.binary_search_by_key(&k, |&(x, _)| x) {
            Ok(i) => self.sparse[i].1 += n,
            Err(i) => {
                self.sparse.insert(i, (k, n));
                if self.sparse.len() > self.sparse_limit.max(SPARSE_LIMIT) {
                    self.rebalance();
                }
            }
        }
    }
    pub fn merge(&mut self, other: &Hist) {
        for &(k, n) in &other.sparse {
            self.add(k, n);
        }
        if other.dense_len > 0 {
            for (i, &n) in other.dense.iter().enumerate() {
                if n != 0 {
                    self.add((other.lo + i as i64) as i32, n);
                }
            }
        }
    }
    /// Place the window over the densest run of values, sized to the distinct
    /// count so a sparse spread never allocates a large window.
    fn rebalance(&mut self) {
        let all: Vec<_> = self.iter().collect();
        let cap = (all.len() * 8).clamp(1024, MAX_WINDOW) as i64;
        let (mut best, mut start, mut j) = (0, 0, 0);
        for i in 0..all.len() {
            while j < all.len() && (all[j].0 as i64) - (all[i].0 as i64) < cap {
                j += 1;
            }
            if j - i > best {
                (best, start) = (j - i, i);
            }
        }
        let lo = all[start].0 as i64;
        let span = all[start + best - 1].0 as i64 - lo + 1;
        // Headroom for neighbouring values, within the cap.
        let width = (span + span / 4 + 16).min(cap).max(span) as usize;
        self.lo = lo;
        self.dense = vec![0; width];
        self.dense_len = 0;
        self.sparse.clear();
        for &(k, n) in &all {
            match self.slot(k) {
                Some(i) => {
                    self.dense[i] = n;
                    self.dense_len += 1;
                }
                None => self.sparse.push((k, n)),
            }
        }
        // Outliers that do not fit may stay; rebalance again only when they double.
        self.sparse_limit = self.sparse.len() * 2;
    }
    pub fn iter(&self) -> impl Iterator<Item = (i32, u64)> + '_ {
        let split = self.sparse.partition_point(|&(k, _)| (k as i64) < self.lo);
        let lo = self.lo;
        self.sparse[..split]
            .iter()
            .copied()
            .chain(
                self.dense
                    .iter()
                    .enumerate()
                    .filter(|&(_, &c)| c > 0)
                    .map(move |(i, &c)| ((lo + i as i64) as i32, c)),
            )
            .chain(self.sparse[split..].iter().copied())
    }
    pub fn total(&self) -> u64 {
        self.iter().map(|(_, n)| n).sum()
    }
    pub fn first(&self) -> Option<(i32, u64)> {
        self.iter().next()
    }
    pub fn last(&self) -> Option<(i32, u64)> {
        self.iter().last()
    }
    pub fn to_json(&self) -> Value {
        Value::Object(self.iter().map(|(k, n)| (k.to_string(), json!(n))).collect())
    }
}
impl PartialEq for Hist {
    fn eq(&self, other: &Self) -> bool {
        self.iter().eq(other.iter())
    }
}
impl FromIterator<(i32, u64)> for Hist {
    fn from_iter<I: IntoIterator<Item = (i32, u64)>>(pairs: I) -> Self {
        let mut h = Hist::default();
        for (k, n) in pairs {
            h.add(k, n);
        }
        h
    }
}
impl From<BTreeMap<i32, u64>> for Hist {
    fn from(map: BTreeMap<i32, u64>) -> Self {
        map.into_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn matches_btreemap_for_spread_outliers_and_extremes() {
        let mut seed = 7u64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for spread in [3u64, 50, 2_000, 100_000, u32::MAX as u64] {
            let (mut h, mut parts, mut map) = (Hist::default(), vec![Hist::default(); 4], BTreeMap::new());
            for i in 0..20_000 {
                let v = if i % 97 == 0 { [i32::MIN, i32::MAX, -5, 60_000][i % 4] } else { 400i32.wrapping_add((next() % spread) as i32) };
                h.add(v, 1);
                parts[i % 4].add(v, 1);
                *map.entry(v).or_insert(0u64) += 1;
            }
            let mut merged = Hist::default();
            for p in &parts {
                merged.merge(p);
            }
            let expected: Vec<_> = map.iter().map(|(&k, &n)| (k, n)).collect();
            assert_eq!(h.iter().collect::<Vec<_>>(), expected, "spread {spread}");
            assert_eq!(merged, h);
            assert_eq!(h.len(), map.len());
            assert_eq!(Hist::from(map.clone()), h);
            assert!(h.dense.len() <= MAX_WINDOW);
        }
    }
}
