//! Prepared call sites: what a worker keeps per call site, so JavaScript sends only the
//! options that change and a call reuses the request prepared for it.

use super::shape::{flow_target, flow_url, scalar};
use super::*;

impl<'p> User<'p> {
    /// The prepared request of a call. The worker keeps what it prepared for a call site:
    /// with options that never change, the same method and address give the same request;
    /// otherwise the kept request gets the address and the options that changed. JavaScript
    /// sends the full options only the first time.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn site_shape(
        &self,
        flow: &JsFlow,
        site: u32,
        mode: crate::script::SiteMode,
        method: &str,
        path: &str,
        options: Option<Value>,
        keys: Vec<String>,
        changing: Vec<Option<Value>>,
    ) -> Result<(Rc<Shape>, bool), String> {
        let discards = |o: &Value| o.get("__discard").and_then(Value::as_bool).unwrap_or(false);
        if mode == crate::script::SiteMode::Unprepared {
            let o = options.ok_or("request options are missing")?;
            return Ok((
                Rc::new(self.flow_shape(flow, method, path, &o)?),
                discards(&o),
            ));
        }
        let key = (flow.id, site);
        let Some(o) = options else {
            let kept = SITE_OPTIONS
                .with(|c| c.borrow().get(&site).cloned())
                .ok_or("request call site is not prepared")?;
            let hit = SITE_SHAPES.with(|c| {
                c.borrow()
                    .get(&key)
                    .filter(|e| e.method == method)
                    .map(|e| (e.path == path, e.shape.clone(), e.discard))
            });
            let (same_path, shape, discard) = match hit {
                Some(hit) => hit,
                None => {
                    // Another flow uses the site, or the method changed: prepare from the kept options.
                    let shape = Rc::new(self.flow_shape(flow, method, path, &kept.options)?);
                    let discard = discards(&kept.options);
                    SiteShape::keep(key, method, path, &shape, discard);
                    (true, shape, discard)
                }
            };
            if kept.keys.is_empty() && same_path {
                return Ok((shape, discard));
            }
            // The same few values come back (a name per page, an address per asset): the
            // requests made for them are kept, the most recent first.
            // A site whose values are new on almost every call (a token, a timestamp) stops
            // being looked up.
            let (recent, keep) = SITE_RECENT.with(|c| {
                let mut c = c.borrow_mut();
                let site = c.entry(key).or_default();
                if site.misses > 64 && site.hits * 4 < site.misses {
                    return (None, false);
                }
                let Some(at) = site
                    .list
                    .iter()
                    .position(|(p, values, _)| p == path && *values == changing)
                else {
                    site.misses += 1;
                    return (None, true);
                };
                site.hits += 1;
                if at > 0 {
                    let hit = site.list.remove(at);
                    site.list.insert(0, hit);
                }
                (Some(site.list[0].2.clone()), true)
            });
            if let Some(shape) = recent {
                return Ok((shape, discard));
            }
            let remember = keep && changing.iter().flatten().all(small);
            let large_json = kept.keys.iter().zip(&changing).any(|(key, value)| {
                key == "json" && value.as_ref().is_some_and(|json| !small(json))
            });
            if !remember && !large_json {
                // Not kept for later calls: bind a request of the site's pool that no call
                // in flight holds, instead of copying the whole request every call.
                if let Some(next) =
                    self.pooled(flow, key, &shape, path, same_path, &kept, &changing)?
                {
                    return Ok((next, discard));
                }
            }
            let mut next = (*shape).clone();
            if !self.rebind(flow, &mut next, path, same_path, &kept, &changing)? {
                // The options do not have the form they had: prepare this call in full.
                let mut full = (*kept.options).clone();
                for (name, value) in kept.keys.iter().zip(&changing) {
                    match value {
                        Some(value) => full[name.as_str()] = value.clone(),
                        None => {
                            full.as_object_mut()
                                .map(|fields| fields.remove(name.as_str()));
                        }
                    }
                }
                return Ok((
                    Rc::new(self.flow_shape(flow, method, path, &full)?),
                    discard,
                ));
            }
            let next = Rc::new(next);
            // Values too large to be worth comparing on every call are not kept.
            if remember {
                SITE_RECENT.with(|c| {
                    let mut c = c.borrow_mut();
                    let site = c.entry(key).or_default();
                    site.list
                        .insert(0, (path.to_owned(), changing, next.clone()));
                    site.list.truncate(8);
                });
            }
            return Ok((next, discard));
        };
        // Cache the JSON body kind, but keep this invocation's value on its own shape.
        let mut o = o;
        let json = if keys.iter().any(|key| key == "json") {
            o.get_mut("json").map(Value::take)
        } else {
            None
        };
        let mut shape = Rc::new(self.flow_shape(flow, method, path, &o)?);
        let discard = discards(&o);
        // Only options that made a valid request are kept: an error is reported on every call.
        SITE_OPTIONS.with(|c| {
            c.borrow_mut().insert(
                site,
                Rc::new(SiteOptions {
                    options: Rc::new(o),
                    keys: keys.into(),
                }),
            )
        });
        SiteShape::keep(key, method, path, &shape, discard);
        if let Some(json) = json {
            Rc::make_mut(&mut shape).request.body = Body::Json(json);
        }
        Ok((shape, discard))
    }
    /// A request of the site's pool bound to this call; None when the pool is full and every
    /// request in it is in flight, or when the options do not fit the kept request.
    #[allow(clippy::too_many_arguments)]
    fn pooled(
        &self,
        flow: &JsFlow,
        key: (u64, u32),
        base: &Rc<Shape>,
        path: &str,
        same_path: bool,
        kept: &SiteOptions,
        changing: &[Option<Value>],
    ) -> Result<Option<Rc<Shape>>, String> {
        SITE_POOLS.with(|pools| {
            let mut pools = pools.borrow_mut();
            let pool = pools.entry(key).or_insert_with(|| Pool::new(base));
            if !Rc::ptr_eq(&pool.base, base) {
                // The site's request was prepared again (another method): start over.
                *pool = Pool::new(base);
            }
            let n = pool.list.len();
            // Requests finish about in the order they start: look from after the last one taken.
            let free = (0..n)
                .map(|k| (pool.at + k) % n)
                .find(|&i| Rc::strong_count(&pool.list[i].0) == 1);
            let index = match free {
                Some(index) => index,
                None if n < 256 => {
                    pool.list.push((Rc::new((**base).clone()), false));
                    n
                }
                None => return Ok(None),
            };
            pool.at = index + 1;
            let (shape, readdressed) = &mut pool.list[index];
            let next = Rc::get_mut(shape).expect("a free pooled request has no other owner");
            if *readdressed {
                // A previous call gave it another address: rebind only sets the address and the
                // name when they differ from the site's.
                next.request.url = base.request.url.clone();
                // Not the base's kept URL: that is a copy, and rebind usually readdresses again.
                next.request.parsed_url = Default::default();
                next.request.name = base.request.name.clone();
            }
            // Assume the worst until rebind has finished.
            *readdressed = true;
            if !self.rebind(flow, next, path, same_path, kept, changing)? {
                return Ok(None);
            }
            *readdressed = !same_path;
            Ok(Some(shape.clone()))
        })
    }
    /// Gives a kept request the address and the changed options of this call. False when a
    /// changed option no longer fits the kept request (other header names, another type).
    fn rebind(
        &self,
        flow: &JsFlow,
        shape: &mut Shape,
        path: &str,
        same_path: bool,
        kept: &SiteOptions,
        changing: &[Option<Value>],
    ) -> Result<bool, String> {
        let get = |name: &str| match kept.keys.iter().position(|key| key == name) {
            Some(index) => changing.get(index).and_then(Option::as_ref),
            None => kept.options.get(name),
        };
        let name = match get("name") {
            Some(Value::String(name)) => name.as_str(),
            None => path,
            Some(_) => return Ok(false),
        };
        let query = match get("query") {
            Some(Value::Object(query)) => Some(query),
            None => None,
            Some(_) => return Ok(false),
        };
        // The address is the kept one unless the path or the query can differ.
        if !same_path || kept.keys.iter().any(|key| key == "query") {
            if flow.base_tpl.is_none() {
                let url = flow_url(flow, path, query)?;
                shape.request.set_resolved_url(url);
            } else {
                shape.request.url = flow_target(flow, path, query)?;
                shape.request.parsed_url = Default::default();
            }
        }
        if kept.keys.iter().any(|key| key == "name") || !same_path {
            set_literal(&mut shape.request.name, name);
        }
        if kept.keys.iter().any(|key| key == "id") {
            shape.request.id = match get("id") {
                Some(Value::String(id)) => Some(id.as_str().into()),
                None => None,
                Some(_) => return Ok(false),
            };
        }
        if kept.keys.iter().any(|key| key == "headers") {
            let (Some(Value::Object(now)), Some(Value::Object(first))) =
                (get("headers"), kept.options.get("headers"))
            else {
                return Ok(false);
            };
            if now.len() != first.len() || !now.keys().all(|name| first.contains_key(name)) {
                return Ok(false);
            }
            for (name, value) in now {
                match shape
                    .request
                    .headers
                    .iter_mut()
                    .find(|(header, _)| header.as_str().eq_ignore_ascii_case(name))
                {
                    Some((_, kept)) => match value {
                        Value::String(text) => kept.set_literal(text),
                        other => kept.set_literal(&scalar(other)),
                    },
                    None => return Ok(false),
                }
            }
        }
        if kept.keys.iter().any(|key| key == "json") {
            let Some(json) = get("json") else {
                return Ok(false);
            };
            if !matches!(shape.request.body, Body::Json(_)) {
                return Ok(false);
            }
            shape.request.body = Body::Json(json.clone());
        }
        if kept.keys.iter().any(|key| key == "body") {
            let Some(Value::String(text)) = get("body") else {
                return Ok(false);
            };
            if !matches!(shape.request.body, Body::Text(_)) {
                return Ok(false);
            }
            set_literal(
                match &mut shape.request.body {
                    Body::Text(tpl) => tpl,
                    _ => unreachable!(),
                },
                text,
            );
        }
        Ok(true)
    }
}

/// Makes a template the literal `text`, reusing its allocation when it already is a literal.
fn set_literal(tpl: &mut Tpl, text: &str) {
    if let [crate::program::Seg::Text(kept)] = tpl.0.as_mut_slice() {
        if **kept != *text {
            *kept = text.into();
        }
        return;
    }
    *tpl = Tpl::literal(text);
}
/// A changed option small enough to compare on every call: short texts, and objects of them.
fn small(value: &Value) -> bool {
    match value {
        Value::String(text) => text.len() <= 256,
        Value::Object(fields) => {
            fields.len() <= 16
                && fields.iter().all(|(name, v)| {
                    name.len() <= 256 && !v.is_object() && !v.is_array() && small(v)
                })
        }
        Value::Array(_) => false,
        _ => true,
    }
}
#[derive(Default)]
struct Recent {
    list: Vec<(String, Vec<Option<Value>>, Rc<Shape>)>,
    hits: u32,
    misses: u32,
}
struct SiteOptions {
    options: Rc<Value>,
    /// The options that can differ between calls of the site; none when they never change.
    keys: Rc<[String]>,
}
struct SiteShape {
    method: String,
    path: String,
    shape: Rc<Shape>,
    discard: bool,
}
impl SiteShape {
    /// Keeps `shape` as the request last prepared for site `key`.
    fn keep(key: (u64, u32), method: &str, path: &str, shape: &Rc<Shape>, discard: bool) {
        SITE_SHAPES.with(|c| {
            c.borrow_mut().insert(
                key,
                SiteShape {
                    method: method.to_owned(),
                    path: path.to_owned(),
                    shape: shape.clone(),
                    discard,
                },
            )
        });
    }
}
/// Requests prepared for a site whose values change on almost every call, each reused once
/// no call in flight holds it. Whether a previous call gave it another address goes with it.
struct Pool {
    base: Rc<Shape>,
    list: Vec<(Rc<Shape>, bool)>,
    at: usize,
}
impl Pool {
    fn new(base: &Rc<Shape>) -> Self {
        Pool {
            base: base.clone(),
            list: Vec::new(),
            at: 0,
        }
    }
}
thread_local! {
    static SITE_POOLS: RefCell<std::collections::HashMap<(u64, u32), Pool>> = RefCell::default();
    /// The options a call site was first called with, by the compiler's site number.
    static SITE_OPTIONS: RefCell<std::collections::HashMap<u32, Rc<SiteOptions>>> = RefCell::default();
    /// Requests recently made at a site from values that changed, newest first.
    static SITE_RECENT: RefCell<std::collections::HashMap<(u64, u32), Recent>> = RefCell::default();
    /// The last request prepared for such a site in a flow.
    static SITE_SHAPES: RefCell<std::collections::HashMap<(u64, u32), SiteShape>> = RefCell::default();
}
/// The options JavaScript still has to send for a call site this worker has prepared:
/// those that can differ between calls. None for a site it has not seen.
pub(crate) fn site_known(site: u32) -> Option<Rc<[String]>> {
    SITE_OPTIONS.with(|c| c.borrow().get(&site).map(|kept| kept.keys.clone()))
}

pub(super) fn reset() {
    SITE_OPTIONS.with(|c| c.borrow_mut().clear());
    SITE_SHAPES.with(|c| c.borrow_mut().clear());
    SITE_RECENT.with(|c| c.borrow_mut().clear());
    SITE_POOLS.with(|c| c.borrow_mut().clear());
}
