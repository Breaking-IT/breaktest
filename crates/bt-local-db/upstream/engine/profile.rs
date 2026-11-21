//! Opt-in benchmark instrumentation. Inclusive wall/thread CPU, never per-row.
use std::sync::{Mutex,OnceLock};
use std::collections::BTreeMap;
use std::time::Instant;
use serde_json::{Value,json};
fn enabled()->bool {*OnceLock::get_or_init(&ENABLED,||std::env::var("BT_STORAGE_PROFILE").as_deref()==Ok("1"))}
static ENABLED:OnceLock<bool>=OnceLock::new();
static STATS:OnceLock<Mutex<BTreeMap<&'static str,(u64,f64,f64)>>>=OnceLock::new();
#[cfg(windows)]
use crate::platform::windows::thread_cpu as cpu;
#[cfg(unix)]
fn cpu()->f64 {let mut t=libc::timespec{tv_sec:0,tv_nsec:0};unsafe{libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID,&mut t)};t.tv_sec as f64+t.tv_nsec as f64/1e9}
pub(crate) struct Span(Option<(&'static str,Instant,f64)>);
pub(crate) fn span(name:&'static str)->Span {Span(enabled().then(||(name,Instant::now(),cpu())))}
impl Drop for Span {fn drop(&mut self) {if let Some((name,start,c))=self.0.take(){let used=cpu()-c;let elapsed=start.elapsed().as_secs_f64();let mut s=STATS.get_or_init(Default::default).lock().unwrap();let x=s.entry(name).or_default();x.0+=1;x.1+=elapsed;x.2+=used;}}}
pub(crate) fn snapshot()->Value {let s=STATS.get_or_init(Default::default).lock().unwrap();json!({"enabled":enabled(),"scope":"inclusive scopes; do not sum nested CPU times","scopes":s.iter().map(|(k,(n,w,c))|((*k).to_string(),json!({"calls":n,"wall_seconds":w,"thread_cpu_seconds":c}))).collect::<BTreeMap<_,_>>()})}
