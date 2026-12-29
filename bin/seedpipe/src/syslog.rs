//! The system log of Linux, in the old BSD format (RFC 3164) that every daemon
//! at `/dev/log` reads. OpenWrt needs it: procd records all of a service's
//! stderr as errors, and does not read the `<N>` prefixes that journald does.

use std::{
    io::{self, Write},
    mem::MaybeUninit,
    os::unix::net::UnixDatagram,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

pub(crate) const PATH: &str = "/dev/log";
/// The facility, as procd and systemd give it to a service's lines.
const DAEMON: u8 = 3 << 3;
/// The longest message in RFC 3164, and in OpenWrt's logd.
const LONGEST: usize = 1023;

/// What stands before a message: `<28>Dec 28 23:22:16 seedpipe[123]: `.
/// OpenWrt's logd drops the time, but without one it takes a part of the name
/// for it when the process id has four digits. Others keep it, so it is local.
pub(crate) fn header(severity: u8, now: SystemTime) -> String {
    let pid = std::process::id();
    let time = stamp(&local(now));
    format!("<{}>{time} seedpipe[{pid}]: ", DAEMON | severity)
}

#[allow(unsafe_code)]
fn local(now: SystemTime) -> libc::tm {
    let since = now.duration_since(SystemTime::UNIX_EPOCH);
    let secs = since.map_or(0, |since| since.as_secs());
    let secs = secs.try_into().unwrap_or(0);
    let mut tm = MaybeUninit::<libc::tm>::zeroed();
    // SAFETY: both pointers are valid during the call, and it keeps neither.
    unsafe { libc::localtime_r(&secs, tm.as_mut_ptr()) };
    // SAFETY: zeros are a valid `tm` too, should the call have failed.
    unsafe { tm.assume_init() }
}

/// `Dec 28 23:22:16`, always as long.
fn stamp(tm: &libc::tm) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let month = usize::try_from(tm.tm_mon).ok().and_then(|m| MONTHS.get(m));
    format!(
        "{} {:>2} {:02}:{:02}:{:02}",
        month.unwrap_or(&MONTHS[0]),
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec
    )
}

/// A message as stderr shows it: the level is a word, not in the number.
fn readable(message: &str) -> String {
    let head = message.strip_prefix('<').and_then(|m| m.split_once('>'));
    let (priority, rest) = head.unwrap_or(("", message));
    let level = match priority.parse::<u8>().map(|p| p & 7) {
        Ok(3) => "ERROR",
        Ok(4) => "WARN",
        Ok(6) => "INFO",
        _ => "DEBUG",
    };
    format!("{level} {rest}")
}

/// Sends each line as a datagram. A log daemon that hangs costs one short wait,
/// then lines, which are counted, until it reads again. One that comes later or
/// was restarted is found with the next line. Until then they go to stderr.
pub(crate) struct Syslog {
    path: PathBuf,
    socket: Option<UnixDatagram>,
    lost: u64,
}

impl Syslog {
    pub(crate) fn new(path: &Path) -> Self {
        Self {
            path: path.to_owned(),
            socket: None,
            lost: 0,
        }
    }

    pub(crate) fn connect(&mut self) -> io::Result<()> {
        self.socket = None;
        let socket = UnixDatagram::unbound()?;
        socket.set_write_timeout(Some(Duration::from_millis(100)))?;
        socket.connect(&self.path)?;
        self.socket = Some(socket);
        Ok(())
    }

    fn send(&mut self, line: &[u8]) -> io::Result<()> {
        let socket = self.socket.as_ref().ok_or(io::ErrorKind::NotConnected)?;
        match socket.send(line) {
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                self.lost += 1;
                socket.set_nonblocking(true)
            }
            Err(error) => Err(error),
            Ok(_) if self.lost == 0 => Ok(()),
            Ok(_) => {
                let told = format!(
                    "{}the system log did not keep up; lines lost: {}",
                    header(4, SystemTime::now()),
                    self.lost
                );
                if socket.send(told.as_bytes()).is_ok() {
                    self.lost = 0;
                    socket.set_nonblocking(false)?;
                }
                Ok(())
            }
        }
    }
}

impl Write for Syslog {
    /// `line` is a whole one: the subscriber writes each at once.
    fn write(&mut self, line: &[u8]) -> io::Result<usize> {
        let text = String::from_utf8_lossy(line.trim_ascii_end());
        let cut = text[..text.floor_char_boundary(LONGEST)].as_bytes();
        if self.send(cut).is_err() && self.connect().and_then(|()| self.send(cut)).is_err() {
            writeln!(io::stderr(), "{}", readable(&text))?;
        }
        Ok(line.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use std::time::Instant;

    use super::*;

    #[test]
    fn the_header_is_one_openwrt_cuts_right() {
        // The hour depends on where this runs.
        let time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_798_500_136);
        let line = header(4, time);
        let mut tm = local(time);
        assert_eq!(
            line,
            format!("<28>{} seedpipe[{}]: ", stamp(&tm), std::process::id())
        );
        // logd drops 16 characters after the priority: the time and its space.
        assert!(line[4 + 16..].starts_with("seedpipe["));
        assert!(
            line.starts_with("<28>Dec 2") && line[..20].ends_with(":16 "),
            "{line}"
        );

        (tm.tm_mon, tm.tm_mday) = (11, 28);
        (tm.tm_hour, tm.tm_min) = (23, 22);
        assert_eq!(stamp(&tm), "Dec 28 23:22:16");
        (tm.tm_mon, tm.tm_mday) = (0, 1);
        (tm.tm_hour, tm.tm_min) = (0, 0);
        assert_eq!(stamp(&tm), "Jan  1 00:00:16");
    }

    #[test]
    fn a_line_on_stderr_has_its_level_in_words() {
        let line = |priority| readable(&format!("<{priority}>Dec 28 23:22:16 seedpipe[1]: a > b"));
        assert_eq!(line(27), "ERROR Dec 28 23:22:16 seedpipe[1]: a > b");
        assert_eq!(line(28), "WARN Dec 28 23:22:16 seedpipe[1]: a > b");
        assert_eq!(line(30), "INFO Dec 28 23:22:16 seedpipe[1]: a > b");
    }

    #[test]
    fn a_late_hung_or_restarted_daemon_costs_no_more_than_lines() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("log");
        let mut log = Syslog::new(&path);
        assert!(log.connect().is_err());
        log.write_all(b"<28>x seedpipe[1]: to stderr\n").unwrap();
        let daemon = UnixDatagram::bind(&path).unwrap();
        let mut buf = [0; 2048];
        let received = |daemon: &UnixDatagram, buf: &mut [u8]| {
            let n = daemon.recv(buf).unwrap();
            String::from_utf8(buf[..n].to_vec()).unwrap()
        };

        // It came after seedpipe.
        log.write_all(b"<28>x seedpipe[1]: late\n").unwrap();
        assert_eq!(received(&daemon, &mut buf), "<28>x seedpipe[1]: late");

        // Nobody reads: once the queue is full, one wait, and then none.
        let start = Instant::now();
        for n in 0..1000 {
            log.write_all(format!("<28>x seedpipe[1]: {n}\n").as_bytes())
                .unwrap();
        }
        assert!(start.elapsed() < Duration::from_secs(2));
        daemon.set_nonblocking(true).unwrap();
        let mut kept = 0;
        while daemon.recv(&mut buf).is_ok() {
            kept += 1;
        }
        assert!((1..1000).contains(&kept), "{kept}");

        // It reads again: the next line, cut between two letters, and the loss.
        let long = format!("<28>x seedpipe[1]: {}\n", "é".repeat(1000));
        log.write_all(long.as_bytes()).unwrap();
        let line = received(&daemon, &mut buf);
        assert_eq!(line.len(), LONGEST);
        assert!(line.ends_with('é'));
        let lost = received(&daemon, &mut buf);
        assert!(
            lost.ends_with(&format!("lines lost: {}", 1000 - kept)),
            "{lost}"
        );
        log.write_all(b"<28>x seedpipe[1]: next\n").unwrap();
        assert_eq!(received(&daemon, &mut buf), "<28>x seedpipe[1]: next");
        assert!(daemon.recv(&mut buf).is_err(), "told twice");

        // Restarted: a new socket at the same path.
        drop(daemon);
        std::fs::remove_file(&path).unwrap();
        let daemon = UnixDatagram::bind(&path).unwrap();
        log.write_all(b"<28>x seedpipe[1]: back\n").unwrap();
        assert_eq!(received(&daemon, &mut buf), "<28>x seedpipe[1]: back");
    }
}
