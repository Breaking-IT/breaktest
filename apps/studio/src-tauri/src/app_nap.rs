//! Keeps macOS from napping Studio while the engine runs.
//!
//! Once Studio's window is hidden or minimized, macOS puts it in App Nap, and the engine it
//! started is scheduled with it: the same load then runs on slower cores, so the engine's CPU
//! roughly doubles and it adds its own delay to the response times it measures. An activity
//! held for as long as the engine runs keeps Studio, and so its engine, scheduled as when the
//! window is in front, and keeps the Mac from idle sleep in the middle of a test.

/// Held for as long as the engine runs; dropping it lets macOS nap Studio again.
pub struct Activity {
    #[cfg(target_os = "macos")]
    token:
        objc2::rc::Retained<objc2::runtime::ProtocolObject<dyn objc2::runtime::NSObjectProtocol>>,
}

// SAFETY: the token is only passed back to NSProcessInfo, which may be called from any thread.
#[cfg(target_os = "macos")]
unsafe impl Send for Activity {}

impl Activity {
    pub fn begin(reason: &str) -> Self {
        #[cfg(target_os = "macos")]
        {
            use objc2_foundation::{NSActivityOptions, NSProcessInfo, NSString};
            let token = NSProcessInfo::processInfo().beginActivityWithOptions_reason(
                NSActivityOptions::UserInitiated | NSActivityOptions::LatencyCritical,
                &NSString::from_str(reason),
            );
            Self { token }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = reason;
            Self {}
        }
    }
}

impl Drop for Activity {
    fn drop(&mut self) {
        // SAFETY: the token came from beginActivityWithOptions and is ended once.
        #[cfg(target_os = "macos")]
        unsafe {
            objc2_foundation::NSProcessInfo::processInfo().endActivity(&self.token)
        };
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::Activity;

    /// The power assertions macOS lists for this process.
    fn assertions() -> String {
        let out = std::process::Command::new("pmset")
            .args(["-g", "assertions"])
            .output()
            .expect("pmset");
        let pid = format!("pid {}(", std::process::id());
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter(|line| line.contains(&pid))
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn an_activity_is_held_until_dropped() {
        let reason = format!("bt-studio test {}", std::process::id());
        let activity = Activity::begin(&reason);
        assert!(assertions().contains(&reason), "{}", assertions());
        drop(activity);
        assert!(!assertions().contains(&reason), "{}", assertions());
    }
}
