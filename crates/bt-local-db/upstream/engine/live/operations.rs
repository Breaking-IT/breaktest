//! Bounded authenticated operational status; no scans or payload decoding.
use super::*;
use std::sync::atomic::{AtomicBool,AtomicU64};
pub(super) static STOP:AtomicBool=AtomicBool::new(false);
pub(super) static ACTIVE:AtomicUsize=AtomicUsize::new(0);
static REQUESTS:AtomicU64=AtomicU64::new(0);
static REJECTED:AtomicU64=AtomicU64::new(0);
static FAILED:AtomicU64=AtomicU64::new(0);
static BATCHES:AtomicU64=AtomicU64::new(0);
static BYTES:AtomicU64=AtomicU64::new(0);
static SAMPLES:AtomicU64=AtomicU64::new(0);
static DUPLICATES:AtomicU64=AtomicU64::new(0);
static BACKLOG:AtomicU64=AtomicU64::new(0);
/// Ingest refused because this run's unpublished backlog reached its bound.
pub(super) fn backlog_rejected() {BACKLOG.fetch_add(1,Ordering::Relaxed);}
extern "C" fn stop(_:libc::c_int) {STOP.store(true,Ordering::SeqCst);}
#[cfg(unix)]
pub(super) fn install() {unsafe {libc::signal(libc::SIGTERM,stop as *const () as libc::sighandler_t);libc::signal(libc::SIGINT,stop as *const () as libc::sighandler_t);}}
pub(super) fn response(code:u16) {REQUESTS.fetch_add(1,Ordering::Relaxed);if code==429 {REJECTED.fetch_add(1,Ordering::Relaxed);}if code>=500 {FAILED.fetch_add(1,Ordering::Relaxed);}}
pub(super) fn accepted(bytes:usize,samples:usize,duplicate:bool) {
    if duplicate {DUPLICATES.fetch_add(1,Ordering::Relaxed);}else {BATCHES.fetch_add(1,Ordering::Relaxed);BYTES.fetch_add(bytes as u64,Ordering::Relaxed);SAMPLES.fetch_add(samples as u64,Ordering::Relaxed);}
}
pub(super) fn counters()->Value {json!({"http_responses_total":REQUESTS.load(Ordering::Relaxed),"http_429_total":REJECTED.load(Ordering::Relaxed),"http_5xx_total":FAILED.load(Ordering::Relaxed),"accepted_batches_total":BATCHES.load(Ordering::Relaxed),"accepted_wire_bytes_total":BYTES.load(Ordering::Relaxed),"accepted_request_samples_total":SAMPLES.load(Ordering::Relaxed),"duplicate_batches_total":DUPLICATES.load(Ordering::Relaxed),"backlog_429_total":BACKLOG.load(Ordering::Relaxed),"active_requests":ACTIVE.load(Ordering::SeqCst)})}
#[cfg(windows)]
pub(super) use crate::platform::windows::disk;
#[cfg(unix)]
pub(super) fn disk(root:&Path)->Value {
    use std::os::unix::ffi::OsStrExt;
    let Ok(path)=std::ffi::CString::new(root.as_os_str().as_bytes()) else {return Value::Null;};
    let mut s=std::mem::MaybeUninit::<libc::statvfs>::uninit();
    if unsafe {libc::statvfs(path.as_ptr(),s.as_mut_ptr())}!=0 {return Value::Null;}
    let s=unsafe{s.assume_init()};
    json!({"available_bytes":(s.f_bavail as u64).saturating_mul(s.f_frsize as u64),"total_bytes":(s.f_blocks as u64).saturating_mul(s.f_frsize as u64),"available_inodes":s.f_favail})
}
pub(super) fn run(s:&State)->Value {
    let now=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_micros() as i64-946684800_000000;
    json!({"sealed":s.sealed,"halted":s.halted,"recovered":s.recovered,"unknown_coverage":s.unknown,"gap_count":s.gaps.len(),"pending_samples":s.pending.values().sum::<usize>(),"open_seconds":s.open_groups.len(),"exposure_bytes":s.exposure,"checkpoint_age_seconds":s.last_checkpoint.elapsed().as_secs_f64(),"frontier_us":s.frontier*1_000_000,"watermark_lag_seconds":if s.sealed {Value::Null}else{json!((now-s.frontier*1_000_000).max(0) as f64/1e6)},"sources":s.sources.iter().enumerate().map(|(i,x)|json!({"source":i,"accepted_sequence":x.seq,"checkpoint_sequence":s.checkpoint_seq[i],"finished":x.finished,"watermark_us":x.watermark})).collect::<Vec<_>>()})
}

pub(super) fn probe() {
    let result=(|| -> std::io::Result<bool> {
        let token=std::env::var("BREAKTEST_DB_ADMIN_TOKEN").map_err(std::io::Error::other)?;
        let mut s=TcpStream::connect_timeout(&"127.0.0.1:8099".parse().unwrap(),Duration::from_secs(2))?;
        s.set_read_timeout(Some(Duration::from_secs(2)))?;s.set_write_timeout(Some(Duration::from_secs(2)))?;
        write!(s,"POST /health HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {token}\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}")?;
        let mut line=String::new();BufReader::new(s).read_line(&mut line)?;Ok(line.starts_with("HTTP/1.1 200 "))
    })();
    if !matches!(result,Ok(true)) {eprintln!("storage health probe failed; inspect authenticated /status");std::process::exit(1);}
}
