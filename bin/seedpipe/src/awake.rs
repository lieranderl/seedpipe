//! Keeps the computer from idle-sleeping while a player streams from `serve`:
//! a power assertion on macOS, an idle-timer reset on Windows. The display may
//! still sleep. Elsewhere there is no such hook and nothing runs; on Linux, start
//! the daemon under `systemd-inhibit` to block sleep for its whole life.

use std::time::Duration;

use seedpipe_engine::{Engine, TorrentHandle};
use tokio::sync::watch;

/// Whether this platform can hold off idle sleep.
pub const SUPPORTED: bool = cfg!(any(target_os = "macos", windows));

/// How often streaming is checked. Both macOS and Windows need at least a
/// minute of idleness before they sleep.
const POLL: Duration = Duration::from_secs(20);

/// Hold off idle sleep whenever a stream is reading (a player or a prebuffer;
/// paused streams do not count), until `stop` turns true. One check per
/// [`POLL`]; returns at once where the platform has no hook.
pub async fn while_streaming(engine: Engine, mut stop: watch::Receiver<bool>) {
    if !SUPPORTED {
        return;
    }
    let mut hold: Option<sys::Hold> = None;
    let mut tick = tokio::time::interval(POLL);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            _ = tick.tick() => {}
            _ = stop.wait_for(|stopped| *stopped) => return,
        }
        let was = hold.is_some();
        step(&mut hold, streaming(&engine), sys::Hold::acquire);
        if was != hold.is_some() {
            tracing::debug!(held = hold.is_some(), "idle-sleep inhibition");
        }
    }
}

/// Whether any stream is reading.
fn streaming(engine: &Engine) -> bool {
    engine
        .list()
        .iter()
        .flat_map(TorrentHandle::stream_statuses)
        .any(|s| !s.paused)
}

/// Something that holds off sleep while it lives.
trait Inhibit {
    /// Called on every check while streaming continues.
    fn refresh(&mut self) {}
}

/// Take the hold when streaming starts, refresh it while it continues, and drop
/// it when streaming stops. A failed acquire is retried at the next check.
fn step<H: Inhibit>(hold: &mut Option<H>, streaming: bool, acquire: impl FnOnce() -> Option<H>) {
    match (streaming, hold.as_mut()) {
        (true, Some(held)) => held.refresh(),
        (true, None) => *hold = acquire(),
        (false, _) => *hold = None,
    }
}

/// An IOKit `PreventUserIdleSystemSleep` assertion, released on drop.
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod sys {
    use std::ffi::{CStr, c_char, c_void};

    type CFStringRef = *const c_void;

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFStringCreateWithCString(
            alloc: *const c_void,
            text: *const c_char,
            encoding: u32,
        ) -> CFStringRef;
        fn CFRelease(cf: *const c_void);
    }

    #[link(name = "IOKit", kind = "framework")]
    unsafe extern "C" {
        fn IOPMAssertionCreateWithName(
            kind: CFStringRef,
            level: u32,
            name: CFStringRef,
            id: *mut u32,
        ) -> i32;
        fn IOPMAssertionRelease(id: u32) -> i32;
    }

    const UTF8: u32 = 0x0800_0100;
    const LEVEL_ON: u32 = 255;

    /// An owned CFString.
    struct CfString(CFStringRef);

    impl CfString {
        fn new(text: &CStr) -> Option<Self> {
            // SAFETY: a NUL-terminated UTF-8 string and the default allocator
            // (null); the result is checked for null and released on drop.
            let s = unsafe { CFStringCreateWithCString(std::ptr::null(), text.as_ptr(), UTF8) };
            (!s.is_null()).then_some(Self(s))
        }
    }

    impl Drop for CfString {
        fn drop(&mut self) {
            // SAFETY: we own this reference (from a Create call) and release it once.
            unsafe { CFRelease(self.0) };
        }
    }

    pub(super) struct Hold(u32);

    impl Hold {
        pub(super) fn acquire() -> Option<Self> {
            Self::named(c"seedpipe is streaming media")
        }

        pub(super) fn named(name: &CStr) -> Option<Self> {
            let kind = CfString::new(c"PreventUserIdleSystemSleep")?;
            let name = CfString::new(name)?;
            let mut id = 0u32;
            // SAFETY: two valid CFStrings (the call retains what it keeps) and a
            // writable id.
            let status = unsafe { IOPMAssertionCreateWithName(kind.0, LEVEL_ON, name.0, &mut id) };
            (status == 0).then_some(Self(id))
        }
    }

    impl super::Inhibit for Hold {}

    impl Drop for Hold {
        fn drop(&mut self) {
            // SAFETY: the id came from a successful create and is released once.
            unsafe { IOPMAssertionRelease(self.0) };
        }
    }
}

/// `SetThreadExecutionState(ES_SYSTEM_REQUIRED)` resets the idle timer once;
/// it is repeated at every check while streaming. Without `ES_CONTINUOUS` it
/// leaves no state on the (pool) thread that makes the call.
#[cfg(windows)]
#[allow(unsafe_code)]
mod sys {
    use windows_sys::Win32::System::Power::{ES_SYSTEM_REQUIRED, SetThreadExecutionState};

    pub(super) struct Hold;

    impl Hold {
        pub(super) fn acquire() -> Option<Self> {
            poke();
            Some(Self)
        }
    }

    impl super::Inhibit for Hold {
        fn refresh(&mut self) {
            poke();
        }
    }

    fn poke() {
        // SAFETY: no pointers; only resets the system idle timer.
        unsafe { SetThreadExecutionState(ES_SYSTEM_REQUIRED) };
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod sys {
    pub(super) enum Hold {}

    impl Hold {
        pub(super) fn acquire() -> Option<Self> {
            None
        }
    }

    impl super::Inhibit for Hold {}
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)]

    use super::*;
    use std::{cell::Cell, rc::Rc};

    #[derive(Default)]
    struct Counts {
        acquired: Cell<u32>,
        refreshed: Cell<u32>,
        released: Cell<u32>,
    }

    struct Fake(Rc<Counts>);

    impl Inhibit for Fake {
        fn refresh(&mut self) {
            self.0.refreshed.set(self.0.refreshed.get() + 1);
        }
    }

    impl Drop for Fake {
        fn drop(&mut self) {
            self.0.released.set(self.0.released.get() + 1);
        }
    }

    #[test]
    fn hold_follows_streaming() {
        let counts = Rc::new(Counts::default());
        let acquire = || {
            counts.acquired.set(counts.acquired.get() + 1);
            Some(Fake(counts.clone()))
        };
        let mut hold = None;
        step(&mut hold, false, acquire);
        assert_eq!(counts.acquired.get(), 0, "nothing while idle");
        step(&mut hold, true, acquire);
        step(&mut hold, true, acquire);
        step(&mut hold, true, acquire);
        assert_eq!(
            (
                counts.acquired.get(),
                counts.refreshed.get(),
                counts.released.get()
            ),
            (1, 2, 0),
            "one hold, refreshed while streaming continues"
        );
        step(&mut hold, false, acquire);
        assert!(hold.is_none());
        assert_eq!(counts.released.get(), 1, "released when streaming stops");
        step(&mut hold, true, || None);
        assert!(hold.is_none(), "a failed acquire holds nothing");
        step(&mut hold, true, acquire);
        assert_eq!(counts.acquired.get(), 2, "and is retried at the next check");
    }

    #[tokio::test]
    async fn stops_when_told() {
        let engine = Engine::start(seedpipe_engine::EngineConfig {
            dht: false,
            upnp: false,
            ..seedpipe_engine::EngineConfig::default()
        })
        .await;
        let (stop, rx) = watch::channel(false);
        let task = tokio::spawn(while_streaming(engine.clone(), rx));
        assert!(!streaming(&engine));
        stop.send_replace(true);
        tokio::time::timeout(Duration::from_secs(5), task)
            .await
            .expect("the task stops")
            .expect("the task does not panic");
        engine.shutdown().await;
    }

    /// A real assertion shows up in `pmset -g assertions` and goes away on drop.
    #[cfg(target_os = "macos")]
    #[test]
    fn macos_assertion_is_visible_while_held() {
        let name = format!("seedpipe test {}", std::process::id());
        let pmset = || {
            std::process::Command::new("pmset")
                .args(["-g", "assertions"])
                .output()
                .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
                .unwrap_or_default()
        };
        let cname = std::ffi::CString::new(name.clone()).expect("no NUL");
        let hold = sys::Hold::named(&cname);
        assert!(hold.is_some(), "IOPMAssertionCreateWithName failed");
        assert!(pmset().contains(&name), "assertion not listed");
        drop(hold);
        assert!(!pmset().contains(&name), "assertion not released");
    }
}
