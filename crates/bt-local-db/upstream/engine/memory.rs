//! Memory telemetry plus last-resort backpressure from measured working memory.
//! There are no per-run, cardinality or result-size caps: new requests wait
//! (HTTP 429) only while the process is at its budget, so producers back off
//! instead of the OOM killer ending the store or a neighbouring database.
use std::{fs, sync::{OnceLock,atomic::{AtomicU64,Ordering}}, time::Instant};
const MIB:u64=1024*1024;
static REJECTED:AtomicU64=AtomicU64::new(0);

pub(crate) fn limit()->u64 {
    static LIMIT:OnceLock<u64>=OnceLock::new();
    *LIMIT.get_or_init(|| {
        let configured=std::env::var("BT_MEMORY_LIMIT_BYTES").ok().and_then(|v|v.parse().ok());
        let container=number("/sys/fs/cgroup/memory.max").filter(|n|*n<1u64<<60);
        if let Some(limit)=configured.into_iter().chain(container).min() {return limit/100*95;}
        // Use physical capacity rather than a fixed share reserved for this service.
        // Host availability below provides backpressure when neighbours need RAM.
        #[cfg(target_os="macos")]
        let host=mac::physical_bytes().map(|n|n/1024);
        #[cfg(windows)]
        let host=crate::host_memory_bytes().map(|(total,_)|total/1024);
        #[cfg(all(unix, not(target_os="macos")))]
        let host=fs::read_to_string("/proc/meminfo").ok().and_then(|s|s.lines().find(|l|l.starts_with("MemTotal:")).and_then(|l|l.split_whitespace().nth(1)).and_then(|n|n.parse::<u64>().ok()));
        host.map_or(1024*MIB*95/100,|kib|kib*1024/100*95)
    })
}
// Queries yield first so incoming test data keeps headroom. Control, barriers
// and finalize are never refused: they are how pressure drains.
const QUERY_SHARE:u64=95;
fn admits(path:&str,working:u64,limit:u64)->bool {
    let query=path.ends_with("/query") || path.ends_with("/verify");
    let work=path.ends_with("/ingest/batch") || path.ends_with("/create");
    if query {working<=limit/100*QUERY_SHARE} else if work {working<=limit} else {true}
}
pub(crate) fn admit(path:&str)->Result<(),String> {
    let path = if path.starts_with("/monitoring/") && (path.ends_with("/trend") || path.ends_with("/scenario-trend") || path.ends_with("/screenshot")) {
        "/query"
    } else { path };
    if admits(path,working(),limit()) && host_admits(path,host_memory()) {return Ok(());}
    REJECTED.fetch_add(1,Ordering::Relaxed);
    Err("429 process memory pressure; retry after pressure subsides".into())
}
fn host_memory()->Option<(u64,u64)> {
    static START:OnceLock<Instant>=OnceLock::new();
    static AT:AtomicU64=AtomicU64::new(u64::MAX);
    static TOTAL:AtomicU64=AtomicU64::new(0);
    static AVAILABLE:AtomicU64=AtomicU64::new(0);
    let now=START.get_or_init(Instant::now).elapsed().as_millis() as u64;
    let at=AT.load(Ordering::Relaxed);
    if at!=u64::MAX && now.saturating_sub(at)<50 {
        let total=TOTAL.load(Ordering::Relaxed);
        return (total>0).then(||(total,AVAILABLE.load(Ordering::Relaxed)));
    }
    let value=read_host_memory();
    let (total,available)=value.unwrap_or((0,0));
    TOTAL.store(total,Ordering::Relaxed);AVAILABLE.store(available,Ordering::Relaxed);AT.store(now,Ordering::Relaxed);
    value
}
#[cfg(windows)]
fn read_host_memory()->Option<(u64,u64)> {crate::host_memory_bytes().map(|(total,free)|(total/1024,free/1024))}
#[cfg(all(unix, not(target_os="macos")))]
fn read_host_memory()->Option<(u64,u64)> {
    let info=fs::read_to_string("/proc/meminfo").ok()?;
    let field=|key:&str|info.lines().find(|l|l.starts_with(key)).and_then(|l|l.split_whitespace().nth(1)).and_then(|v|v.parse::<u64>().ok());
    Some((field("MemTotal:")?,field("MemAvailable:")?))
}
#[cfg(target_os="macos")]
mod mac {
    pub(super) fn physical_bytes() -> Option<u64> {
        let mut total=0u64;
        let mut len=size_of::<u64>();
        let code=unsafe { libc::sysctlbyname(c"hw.memsize".as_ptr(), (&raw mut total).cast(), &mut len, std::ptr::null_mut(), 0) };
        (code==0 && len==size_of::<u64>()).then_some(total)
    }
    // Free plus inactive pages leaves out purgeable, file-backed and compressible
    // memory, so a busy Mac reads under 10% while the kernel sees no shortage.
    // kern.memorystatus_level is the kernel's own available percentage: the figure
    // `memory_pressure` prints and the one jetsam acts on.
    pub(super) fn available_bytes() -> Option<u64> {
        let mut level=0u32;
        let mut len=size_of::<u32>();
        let code=unsafe { libc::sysctlbyname(c"kern.memorystatus_level".as_ptr(), (&raw mut level).cast(), &mut len, std::ptr::null_mut(), 0) };
        (code==0 && len==size_of::<u32>() && level<=100).then(||physical_bytes().map(|total|total/100*u64::from(level))).flatten()
    }
}
#[cfg(target_os="macos")]
fn read_host_memory()->Option<(u64,u64)> {Some((mac::physical_bytes()?/1024,mac::available_bytes()?/1024))}
#[cfg(target_os="macos")]
fn rss()->u64 {
    let mut info=std::mem::MaybeUninit::<libc::mach_task_basic_info>::zeroed();
    let mut count=libc::MACH_TASK_BASIC_INFO_COUNT;
    let code=unsafe {libc::task_info(libc::mach_task_self(),libc::MACH_TASK_BASIC_INFO,info.as_mut_ptr().cast(),&mut count)};
    if code==0 {unsafe {info.assume_init().resident_size}} else {0}
}
fn host_admits(path:&str,memory:Option<(u64,u64)>)->bool {
    let reserve=if path.ends_with("/query") || path.ends_with("/verify") {10}
        else if path.ends_with("/ingest/batch") || path.ends_with("/create") {5}
        else {return true;};
    memory.is_none_or(|(total,available)|available>=total/100*reserve)
}
fn number(path:&str)->Option<u64>{fs::read_to_string(path).ok()?.trim().parse().ok()}
#[cfg(windows)]
fn rss()->u64 {crate::platform::windows::process_memory().WorkingSetSize as u64}
#[cfg(all(unix, not(target_os="macos")))]
fn rss()->u64 {
    fs::read_to_string("/proc/self/status").ok().and_then(|s|s.lines().find(|l|l.starts_with("VmRSS:")).and_then(|l|l.split_whitespace().nth(1)).and_then(|n|n.parse::<u64>().ok())).unwrap_or(0)*1024
}
/// Cache telemetry briefly to avoid repeated procfs/cgroup reads during polling.
fn working()->u64 {

    static START:OnceLock<Instant>=OnceLock::new();
    static AT:AtomicU64=AtomicU64::new(u64::MAX);
    static VALUE:AtomicU64=AtomicU64::new(0);
    let now=START.get_or_init(Instant::now).elapsed().as_millis() as u64;
    let at=AT.load(Ordering::Relaxed);
    if at!=u64::MAX && now.saturating_sub(at)<50 {return VALUE.load(Ordering::Relaxed);}
    let value=read_working();
    VALUE.store(value,Ordering::Relaxed);AT.store(now,Ordering::Relaxed);
    value
}
#[cfg(any(windows,target_os="macos"))]
fn read_working()->u64 {rss()}
#[cfg(all(unix, not(target_os="macos")))]
fn read_working()->u64 {
    let reclaimable=fs::read_to_string("/sys/fs/cgroup/memory.stat").ok().and_then(|s|s.lines().find(|l|l.starts_with("inactive_file ")).and_then(|l|l.split_whitespace().nth(1)).and_then(|n|n.parse::<u64>().ok())).unwrap_or(0);
    rss().max(number("/sys/fs/cgroup/memory.current").unwrap_or(0).saturating_sub(reclaimable))
}

#[inline] pub(crate) fn allocation(_bytes:usize) {}
#[inline] pub(crate) fn row() {}
pub(crate) fn status()->serde_json::Value {serde_json::json!({"working_bytes":working(),"rss_bytes":rss(),"admission_limit_bytes":limit(),"rejections":REJECTED.load(Ordering::Relaxed)})}
pub(crate) fn encode(value:&serde_json::Value)->Result<Vec<u8>,String> {serde_json::to_vec(value).map_err(|_|"500 response encoding".into())}
#[cfg(test)] mod tests {
 use super::*;
 #[test] fn pressure_refuses_new_work_but_never_control() {
  assert!(admits("/runs/r/ingest/batch",800,800));assert!(!admits("/runs/r/ingest/batch",801,800));
  assert!(!admits("/runs/r/query",770,800));assert!(admits("/runs/r/query",600,800));
  for path in ["/runs/r/watermark","/runs/r/finish","/runs/r/finalize","/runs/r/hello","/health"] {assert!(admits(path,u64::MAX,800));}
  assert!(host_admits("/runs/r/ingest/batch",Some((1000,50))));
  assert!(!host_admits("/runs/r/ingest/batch",Some((1000,49))));
  assert!(!host_admits("/runs/r/query",Some((1000,99))));
  assert!(host_admits("/runs/r/finish",Some((1000,0))));
  allocation(usize::MAX);
 }
}
