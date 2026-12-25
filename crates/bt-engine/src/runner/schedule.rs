//! Scenario end times are independent of VU execution. Only the scheduler waits on
//! the pause-aware clock. It signals retirement or hard stop when that time arrives.
use super::*;
use tokio::sync::{Notify, oneshot};
use tokio::time::Instant as Deadline;

#[derive(Default)]
pub(super) struct End {
    reached: AtomicBool,
    notify: Notify,
}

impl End {
    pub fn reached(&self) -> bool {
        self.reached.load(Ordering::Acquire)
    }

    pub async fn wait(&self) {
        let notified = self.notify.notified();
        if !self.reached() {
            notified.await;
        }
    }
}

async fn wait_until(pause: Option<Arc<crate::Pause>>, deadline: Deadline) {
    match pause {
        Some(clock) => clock.wait_until(deadline).await,
        None => tokio::time::sleep_until(deadline).await,
    }
}

pub(super) struct Alarm {
    pub end: Arc<End>,
    timer: tokio::task::JoinHandle<()>,
}

impl Drop for Alarm {
    fn drop(&mut self) {
        self.timer.abort();
    }
}

pub(super) struct Schedule {
    runtime: tokio::runtime::Handle,
    pause: Option<Arc<crate::Pause>>,
    pub hard_stop: Alarm,
    _shutdown: oneshot::Sender<()>,
}

impl Schedule {
    pub fn new(deadline: Deadline, pause: Option<Arc<crate::Pause>>) -> std::io::Result<Self> {
        // Keep the scheduler independent even of compute-only VUs on saturated workers.
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()?;
        let handle = runtime.handle().clone();
        let (shutdown, finished) = oneshot::channel();
        std::thread::Builder::new()
            .name("bt-schedule".into())
            .spawn(move || {
                let _ = runtime.block_on(finished);
            })?;
        let hard_stop = Self::alarm(&handle, pause.clone(), deadline);
        Ok(Self {
            runtime: handle,
            pause,
            hard_stop,
            _shutdown: shutdown,
        })
    }

    pub fn retire_at(&self, deadline: Deadline) -> Alarm {
        Self::alarm(&self.runtime, self.pause.clone(), deadline)
    }

    /// Notes the wall-clock time at which the workload timeline reaches `deadline`, until the
    /// returned guard is dropped.
    pub fn note_at(
        &self,
        deadline: Deadline,
        reached: Arc<OnceLock<std::time::SystemTime>>,
    ) -> Alarm {
        let pause = self.pause.clone();
        let timer = self.runtime.spawn(async move {
            wait_until(pause, deadline).await;
            let _ = reached.set(std::time::SystemTime::now());
        });
        Alarm {
            end: Default::default(),
            timer,
        }
    }

    fn alarm(
        runtime: &tokio::runtime::Handle,
        pause: Option<Arc<crate::Pause>>,
        deadline: Deadline,
    ) -> Alarm {
        let end = Arc::new(End::default());
        let signal = end.clone();
        let timer = runtime.spawn(async move {
            wait_until(pause, deadline).await;
            signal.reached.store(true, Ordering::Release);
            signal.notify.notify_waiters();
        });
        Alarm { end, timer }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_noted_time_waits_for_a_paused_run_and_never_comes_once_dropped() {
        let pause = Arc::new(crate::Pause::new());
        pause.set(true);
        let now = pause.schedule_now();
        let far = now + Duration::from_secs(60);
        let schedule = Schedule::new(far.into(), Some(pause.clone())).unwrap();
        let (reached, dropped) = (Arc::new(OnceLock::new()), Arc::new(OnceLock::new()));
        let soon = now + Duration::from_millis(20);
        let _guard = schedule.note_at(soon.into(), reached.clone());
        drop(schedule.note_at(soon.into(), dropped.clone()));
        std::thread::sleep(Duration::from_millis(60));
        assert!(reached.get().is_none());
        pause.set(false);
        std::thread::sleep(Duration::from_millis(300));
        assert!(reached.get().is_some());
        assert!(dropped.get().is_none());
    }
}
