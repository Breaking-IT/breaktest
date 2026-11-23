//! Host-wide utilization for the Run screen.
use std::sync::Mutex;
use std::time::{Duration, Instant};
use sysinfo::{MemoryRefreshKind, System};

#[derive(Default)]
pub(crate) struct Monitor(Mutex<Option<Sampler>>);

struct Sampler {
    system: System,
    previous: Option<Instant>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Usage {
    cpu_percent: Option<f32>,
    used_bytes: u64,
    total_bytes: u64,
}

impl Sampler {
    fn new() -> Result<Self, sysinfo::Error> {
        Ok(Self {
            system: System::new()?,
            previous: None,
        })
    }

    fn sample(&mut self) -> Usage {
        let now = Instant::now();
        self.system.refresh_cpu_usage();
        self.system
            .refresh_memory_specifics(MemoryRefreshKind::nothing().with_ram());
        // CPU is a delta. Start a fresh interval when the panel reopens after a gap.
        let cpu_percent = self.previous.replace(now).and_then(|last| {
            let elapsed = now.duration_since(last);
            (elapsed >= sysinfo::MINIMUM_CPU_UPDATE_INTERVAL
                && elapsed <= Duration::from_secs(5)
                && !self.system.cpus().is_empty())
            .then(|| self.system.global_cpu_usage().clamp(0.0, 100.0))
        });
        Usage {
            cpu_percent,
            used_bytes: self.system.used_memory(),
            total_bytes: self.system.total_memory(),
        }
    }
}

#[tauri::command]
pub(crate) fn resource_usage(monitor: tauri::State<'_, Monitor>) -> Result<Usage, String> {
    let mut slot = monitor.0.lock().map_err(|e| e.to_string())?;
    let sampler = match slot.as_mut() {
        Some(sampler) => sampler,
        None => slot.insert(Sampler::new().map_err(|e| e.to_string())?),
    };
    Ok(sampler.sample())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn samples_host_capacity_and_waits_for_a_cpu_interval() {
        let mut sampler = Sampler::new().unwrap();
        let first = sampler.sample();
        assert_eq!(first.cpu_percent, None);
        assert!(first.total_bytes > 0 && first.used_bytes <= first.total_bytes);
        std::thread::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL + Duration::from_millis(50));
        assert!((0.0..=100.0).contains(&sampler.sample().cpu_percent.unwrap()));
    }
}
