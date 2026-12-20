//! Shared header sets: what requests of a kind, a method or a page send alike.
use super::correlation::Correlated;
use super::{Connection, Entry, escape, exportable_in, is_form, is_multipart, split_url};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// What kind of request an entry is, for its header set: a page navigation, an API call, or a
/// static asset by type. From `Sec-Fetch-Dest`/`Sec-Fetch-Mode` when recorded, else from the
/// browser's resource type, the `Accept` header and the file extension.
pub(crate) fn kind(
    url: &str,
    resource_type: &str,
    header: impl Fn(&str) -> String,
) -> &'static str {
    let path = url
        .split(['?', '#'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    let extension = path
        .rsplit_once('.')
        .map(|(_, e)| e)
        .filter(|e| !e.contains('/'))
        .unwrap_or("");
    let accept = header("accept");
    match (
        header("sec-fetch-dest").as_str(),
        header("sec-fetch-mode").as_str(),
        resource_type,
    ) {
        ("document" | "iframe" | "frame", ..) | ("", "navigate", _) | ("", _, "document") => "page",
        ("empty", ..) | ("", _, "xhr" | "fetch") => "api",
        ("image", ..) | ("", _, "image") => "image",
        ("script" | "worker" | "sharedworker" | "serviceworker", ..) | ("", _, "script") => {
            "script"
        }
        ("style", ..) | ("", _, "stylesheet") => "style",
        ("font", ..) | ("", _, "font") => "font",
        ("", ..) if accept.contains("text/html") => "page",
        ("", ..)
            if accept.starts_with("image/")
                || ["png", "jpg", "jpeg", "gif", "webp", "avif", "svg", "ico"]
                    .contains(&extension) =>
        {
            "image"
        }
        ("", ..) if accept.starts_with("text/css") || extension == "css" => "style",
        ("", ..) if extension == "js" || extension == "mjs" => "script",
        ("", ..) if ["woff", "woff2", "ttf", "otf"].contains(&extension) => "font",
        ("", ..) => "api",
        _ => "asset",
    }
}

/// Headers that say where a request comes from: they differ per page, so a set holds one only
/// when every request that uses the set sends the same value.
const PAGE_HEADERS: [&str; 2] = ["referer", "origin"];

/// The headers of a request a header set can hold, by lowercase name: not the dropped ones, not
/// the `Content-Type` of a form or multipart body (the engine writes that one), not a value with
/// a correlated variable in it (a set is literal text: the variable would be frozen in it) and
/// not a name sent twice.
fn groupable(
    entry: &Entry,
    connection: &Connection,
    correlated: &Correlated,
) -> BTreeMap<String, String> {
    let structured = entry
        .post
        .as_ref()
        .is_some_and(|p| !p.base64_encoded && (is_multipart(&p.mime) || is_form(&p.mime)));
    let mut seen: BTreeMap<String, Option<String>> = BTreeMap::new();
    for (name, value) in entry
        .headers
        .iter()
        .filter(|(n, _)| exportable_in(n, connection))
    {
        let key = name.to_ascii_lowercase();
        let literal =
            correlated.text(entry, value, crate::correlate::Context::Raw) == escape(value);
        let keep = !(key == "content-type" && structured) && literal && !seen.contains_key(&key);
        seen.insert(key, keep.then(|| value.clone()));
    }
    seen.into_iter()
        .filter_map(|(name, value)| Some((name, value?)))
        .collect()
}

type Set = (String, Vec<(String, String)>);

/// The headers most of `users` share, apart from the names in `skip`, and the users that send
/// every name of them. A request that sends a name with another value still uses the set: its
/// own value is written in the request and wins. A header joins while 90% of the users (of those
/// that send the first header, with `from_first`) still send every name and 80% of them that
/// value; a page header only when every user sends that value.
fn shared(
    users: &[usize],
    headers: &[BTreeMap<String, String>],
    skip: &BTreeSet<String>,
    from_first: bool,
) -> Option<(Vec<(String, String)>, Vec<usize>)> {
    let mut counts: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    for &user in users {
        for (name, value) in headers[user]
            .iter()
            .filter(|(name, _)| !skip.contains(*name))
        {
            *counts.entry((name.as_str(), value.as_str())).or_default() += 1;
        }
    }
    let mut candidates: Vec<((&str, &str), usize)> = counts
        .into_iter()
        .filter(|(_, count)| *count >= 2 && count * 2 >= users.len())
        .collect();
    candidates.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let (mut set, mut current): (Vec<(String, String)>, Vec<usize>) = (Vec::new(), users.to_vec());
    let mut need = (users.len() * 9).div_ceil(10);
    for ((name, value), _) in candidates {
        let with: Vec<usize> = current
            .iter()
            .copied()
            .filter(|&user| headers[user].contains_key(name))
            .collect();
        if set.is_empty() && from_first {
            need = (with.len() * 9).div_ceil(10);
        }
        let same = with
            .iter()
            .filter(|&&user| headers[user][name] == value)
            .count();
        let page = PAGE_HEADERS.contains(&name);
        if set.iter().any(|(n, _)| n == name)
            || with.len() < need.max(2)
            || same * 5 < with.len() * 4
            || (page && same < current.len())
        {
            continue;
        }
        set.push((name.to_owned(), value.to_owned()));
        current = with;
    }
    (!set.is_empty() && current.len() >= 2).then_some((set, current))
}

/// The header sets of a recording and, per entry index, the sets each request uses, in order.
/// Sets build on each other: one of what (nearly) every request sends (`browser-headers`); on it
/// one per kind of request (`page-headers`, `api-headers`, `image-headers`…); on that one per
/// method that sends a body (`api-post-headers`). Besides those, the `Referer` of a page that at
/// least three requests come from (`from-checkout-delivery`), named first. A request uses a set
/// only when it sends every name in it, so each request sends exactly what it recorded.
pub(super) fn header_sets(
    kept: &[&Entry],
    connection: &Connection,
    correlated: &Correlated,
) -> (Vec<Set>, HashMap<usize, Vec<usize>>) {
    let headers: Vec<BTreeMap<String, String>> = kept
        .iter()
        .map(|e| groupable(e, connection, correlated))
        .collect();
    let kinds: Vec<_> = kept
        .iter()
        .map(|entry| {
            kind(&entry.url, &entry.resource_type, |name| {
                entry
                    .headers
                    .iter()
                    .find(|(n, _)| n.eq_ignore_ascii_case(name))
                    .map(|(_, v)| v.to_ascii_lowercase())
                    .unwrap_or_default()
            })
        })
        .collect();
    let verbs: Vec<_> = kept.iter().map(|entry| entry.method.as_str()).collect();
    let (sets, chains) = layers(&headers, &kinds, &verbs);
    (
        sets,
        kept.iter()
            .zip(chains)
            .map(|(entry, chain)| (entry.index, chain))
            .collect(),
    )
}

pub(crate) fn layers(
    headers: &[BTreeMap<String, String>],
    kinds: &[&str],
    verbs: &[&str],
) -> (Vec<Set>, Vec<Vec<usize>>) {
    let mut sets: Vec<Set> = Vec::new();
    let mut chains: Vec<Vec<usize>> = vec![Vec::new(); headers.len()];
    let add = |sets: &mut Vec<Set>,
               chains: &mut Vec<Vec<usize>>,
               name: String,
               set: Vec<(String, String)>,
               users: &[usize]| {
        let unique = std::iter::once(name.clone())
            .chain((2..).map(|n| format!("{name}-{n}")))
            .find(|n| !sets.iter().any(|(s, _)| s == n))
            .unwrap();
        sets.push((unique, set));
        users
            .iter()
            .for_each(|&user| chains[user].push(sets.len() - 1));
        sets.len() - 1
    };
    let mut users: Vec<usize> = (0..headers.len()).collect();
    let mut skip = BTreeSet::new();
    if let Some((base, based)) = shared(&users, headers, &skip, true) {
        skip.extend(base.iter().map(|(name, _)| name.clone()));
        add(
            &mut sets,
            &mut chains,
            "browser-headers".into(),
            base,
            &based,
        );
        users = based;
    }
    // The page a request comes from is a set of its own (below), not part of its kind.
    skip.insert("referer".to_owned());
    let mut distinct: Vec<&str> = users.iter().map(|&user| kinds[user]).collect();
    distinct.dedup();
    let mut seen = BTreeSet::new();
    distinct.retain(|kind| seen.insert(*kind));
    for name in distinct {
        let of_kind: Vec<usize> = users
            .iter()
            .copied()
            .filter(|&user| kinds[user] == name)
            .collect();
        let Some((set, of_kind)) = shared(&of_kind, headers, &skip, false) else {
            continue;
        };
        let mut skip = skip.clone();
        skip.extend(set.iter().map(|(name, _)| name.clone()));
        add(
            &mut sets,
            &mut chains,
            format!("{name}-headers"),
            set,
            &of_kind,
        );
        // Requests of this kind that send a body, by method: what they send more.
        let mut methods: Vec<&str> = of_kind
            .iter()
            .map(|&user| verbs[user])
            .filter(|m| !matches!(*m, "GET" | "HEAD" | "OPTIONS"))
            .collect();
        methods.sort();
        methods.dedup();
        for method in methods {
            let senders: Vec<usize> = of_kind
                .iter()
                .copied()
                .filter(|&user| verbs[user] == method)
                .collect();
            if let Some((set, senders)) = shared(&senders, headers, &skip, false) {
                add(
                    &mut sets,
                    &mut chains,
                    format!("{name}-{}-headers", method.to_ascii_lowercase()),
                    set,
                    &senders,
                );
            }
        }
    }
    // The page a request comes from, unless a set it uses says so already.
    let mut pages: Vec<(&str, Vec<usize>)> = Vec::new();
    for (user, chain) in chains.iter().enumerate() {
        let said = chain
            .iter()
            .any(|&set| sets[set].1.iter().any(|(name, _)| name == "referer"));
        if let Some(referer) = headers[user].get("referer").filter(|_| !said) {
            match pages.iter_mut().find(|(page, _)| page == referer) {
                Some((_, users)) => users.push(user),
                None => pages.push((referer, vec![user])),
            }
        }
    }
    for (referer, users) in pages.into_iter().filter(|(_, users)| users.len() >= 3) {
        let at = add(
            &mut sets,
            &mut chains,
            format!("from-{}", page_name(referer)),
            vec![("referer".into(), referer.to_owned())],
            &[],
        );
        users.iter().for_each(|&user| chains[user].insert(0, at));
    }
    (sets, chains)
}

/// A page by its address, for a set name: the last two segments of its path, `home` for `/`.
fn page_name(url: &str) -> String {
    let (_, rest) = split_url(url);
    let path = rest.split(['?', '#']).next().unwrap_or("");
    let words: Vec<String> = path
        .split('/')
        .map(|s| {
            crate::percent::decode_component(s)
                .to_ascii_lowercase()
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
                .collect::<String>()
                .trim_matches('-')
                .to_owned()
        })
        .filter(|s| !s.is_empty())
        .collect();
    let name: String = words[words.len().saturating_sub(2)..]
        .join("-")
        .chars()
        .take(40)
        .collect();
    if name.is_empty() {
        "home".into()
    } else {
        name.trim_end_matches('-').to_owned()
    }
}
