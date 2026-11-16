//! Memoize one small, successfully decoded gzip body per worker thread.
//!
//! Every response still arrives over the network and runs its checks. Hits require equality
//! of every compressed byte. A cheap fingerprint is only an admission hint: distinct bodies
//! with the same fingerprint can never produce a hit. Unique responses incur no cache copies.
use bytes::Bytes;
use http::{HeaderMap, header::CACHE_CONTROL};
use std::cell::RefCell;

const INPUT_LIMIT: usize = 64 * 1024;
const OUTPUT_LIMIT: usize = 256 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Fingerprint {
    len: usize,
    head: [u8; 8],
    tail: [u8; 8],
}

impl Fingerprint {
    fn new(input: &[u8]) -> Self {
        let n = input.len().min(8);
        let mut fingerprint = Self {
            len: input.len(),
            head: [0; 8],
            tail: [0; 8],
        };
        fingerprint.head[..n].copy_from_slice(&input[..n]);
        fingerprint.tail[..n].copy_from_slice(&input[input.len() - n..]);
        fingerprint
    }
}

#[derive(Default)]
struct Cache {
    candidate: Option<Fingerprint>,
    entry: Option<(Bytes, Bytes)>,
}

impl Cache {
    fn get(&self, input: &[u8]) -> Option<Bytes> {
        self.entry
            .as_ref()
            .filter(|(key, _)| key.as_ref() == input)
            .map(|(_, body)| body.clone())
    }

    fn observe(&mut self, input: &[u8], output: &[u8]) {
        if input.len() > INPUT_LIMIT || output.len() > OUTPUT_LIMIT {
            return;
        }
        let fingerprint = Fingerprint::new(input);
        if self.candidate == Some(fingerprint) {
            // Tight copies bound retained storage even if Bytes originally sliced a larger
            // allocation. Only likely repeats pay this cost; failures are never observed.
            self.entry = Some((
                Bytes::copy_from_slice(input),
                Bytes::copy_from_slice(output),
            ));
        }
        self.candidate = Some(fingerprint);
    }

    fn forget(&mut self, input: &[u8]) {
        if self
            .entry
            .as_ref()
            .is_some_and(|(key, _)| key.as_ref() == input)
        {
            self.entry = None;
        }
        if self.candidate == Some(Fingerprint::new(input)) {
            self.candidate = None;
        }
    }
}

thread_local! {
    static CACHE: RefCell<Cache> = RefCell::new(Cache::default());
}

pub(super) fn decode(
    headers: &HeaderMap,
    input: &[u8],
    decode: impl FnOnce() -> Result<Bytes, String>,
) -> Result<Bytes, String> {
    // Respect explicit retention restrictions even though this is not an HTTP cache.
    // A no-cache response is still fetched on every request, so it remains eligible.
    let retain = headers.get_all(CACHE_CONTROL).iter().all(|value| {
        value.to_str().is_ok_and(|value| {
            value.split(',').all(|directive| {
                let name = directive.split('=').next().unwrap_or("").trim();
                !name.eq_ignore_ascii_case("no-store") && !name.eq_ignore_ascii_case("private")
            })
        })
    });
    if !retain {
        CACHE.with(|cache| cache.borrow_mut().forget(input));
        return decode();
    }
    if input.len() > INPUT_LIMIT {
        return decode();
    }
    if let Some(body) = CACHE.with(|cache| cache.borrow().get(input)) {
        return Ok(body);
    }
    let body = decode()?; // No errors, partial output or decoded-limit failures are cached.
    CACHE.with(|cache| cache.borrow_mut().observe(input, &body));
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn admit_repeats_but_do_not_copy_unique_responses() {
        let mut cache = Cache::default();
        cache.observe(b"encoded-a", b"decoded-a");
        assert!(cache.get(b"encoded-a").is_none());
        cache.observe(b"encoded-b", b"decoded-b");
        assert!(cache.get(b"encoded-b").is_none());
        cache.observe(b"encoded-b", b"decoded-b");
        let held = cache.get(b"encoded-b").unwrap();
        assert_eq!(held, &b"decoded-b"[..]);
        cache.observe(b"encoded-c", b"decoded-c");
        cache.observe(b"encoded-c", b"decoded-c");
        assert!(cache.get(b"encoded-b").is_none());
        assert_eq!(cache.get(b"encoded-c").unwrap(), &b"decoded-c"[..]);
        assert_eq!(held, &b"decoded-b"[..]); // Eviction cannot mutate an in-flight response.
    }

    #[test]
    fn fingerprint_collision_cannot_substitute_a_body() {
        let first = b"sameheadAAAAAAAAsametail";
        let second = b"sameheadBBBBBBBBsametail";
        assert!(Fingerprint::new(first) == Fingerprint::new(second));
        let mut cache = Cache::default();
        cache.observe(first, b"first");
        cache.observe(second, b"second");
        assert!(cache.get(first).is_none());
        assert_eq!(cache.get(second).unwrap(), &b"second"[..]);
    }

    #[test]
    fn limits_bound_retention() {
        let mut cache = Cache::default();
        for _ in 0..2 {
            cache.observe(&vec![1; INPUT_LIMIT], &vec![2; OUTPUT_LIMIT]);
        }
        assert_eq!(
            cache.get(&vec![1; INPUT_LIMIT]).unwrap().len(),
            OUTPUT_LIMIT
        );
        for _ in 0..2 {
            cache.observe(&vec![3; INPUT_LIMIT + 1], b"small");
        }
        assert!(cache.get(&vec![3; INPUT_LIMIT + 1]).is_none());
        for _ in 0..2 {
            cache.observe(b"small", &vec![4; OUTPUT_LIMIT + 1]);
        }
        assert!(cache.get(b"small").is_none());
    }

    #[test]
    fn retention_restrictions_bypass_and_invalidate_cached_content() {
        for directive in ["no-store", "max-age=60, PRIVATE", "private=\"Set-Cookie\""] {
            CACHE.with(|cache| *cache.borrow_mut() = Cache::default());
            let input = b"restricted";
            for _ in 0..2 {
                decode(&HeaderMap::new(), input, || Ok(Bytes::from_static(b"old"))).unwrap();
            }
            assert!(CACHE.with(|cache| cache.borrow().get(input)).is_some());
            let mut headers = HeaderMap::new();
            headers.insert(CACHE_CONTROL, directive.parse().unwrap());
            assert_eq!(
                decode(&headers, input, || Ok(Bytes::from_static(b"new"))).unwrap(),
                &b"new"[..]
            );
            assert!(CACHE.with(|cache| cache.borrow().get(input)).is_none());
            assert!(decode(&headers, input, || Err("must call decoder again".into())).is_err());
        }
    }

    #[test]
    fn errors_are_retried_and_success_is_reused() {
        CACHE.with(|cache| *cache.borrow_mut() = Cache::default());
        assert!(decode(&HeaderMap::new(), b"key", || Err("damaged".into())).is_err());
        assert!(decode(&HeaderMap::new(), b"key", || Err("damaged again".into())).is_err());
        for _ in 0..2 {
            assert_eq!(
                decode(&HeaderMap::new(), b"key", || Ok(Bytes::from_static(
                    b"body"
                )))
                .unwrap(),
                &b"body"[..]
            );
        }
        assert_eq!(
            decode(&HeaderMap::new(), b"key", || panic!(
                "must use successful result"
            ))
            .unwrap(),
            &b"body"[..]
        );
        assert_eq!(
            decode(&HeaderMap::new(), b"key2", || Ok(Bytes::from_static(
                b"changed"
            )))
            .unwrap(),
            &b"changed"[..]
        );
    }
}
