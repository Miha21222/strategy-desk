//! A headless run keeps Windows awake while it works (0.5.4). A PC woken by a
//! task's timer with nobody at the keyboard goes back to sleep after the
//! «unattended» timeout, two minutes by default, whatever still runs: on
//! 11.12.2026 a plan run started at 15:38 was frozen until 16:46 and the US
//! window lost its review and its alerts. Nothing is changed in the power
//! plan: the request lives as long as the guard.

/// Holds «the system is required» for the calling thread. Keep it on the
/// thread that runs the whole job; dropping it gives the request back.
pub struct KeepAwake(());

impl KeepAwake {
    pub fn hold() -> Self {
        set(true);
        KeepAwake(())
    }
}

impl Drop for KeepAwake {
    fn drop(&mut self) {
        set(false);
    }
}

#[cfg(windows)]
fn set(on: bool) {
    use windows_sys::Win32::System::Power::{
        SetThreadExecutionState, ES_CONTINUOUS, ES_SYSTEM_REQUIRED,
    };
    let state = if on {
        ES_CONTINUOUS | ES_SYSTEM_REQUIRED
    } else {
        ES_CONTINUOUS
    };
    // SAFETY: one call with flags, no pointers.
    unsafe {
        SetThreadExecutionState(state);
    }
}

#[cfg(not(windows))]
fn set(_on: bool) {}

#[cfg(test)]
mod tests {
    #[test]
    fn the_guard_can_be_taken_and_dropped() {
        let g = super::KeepAwake::hold();
        drop(g);
    }
}
