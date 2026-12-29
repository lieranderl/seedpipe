//! The log of the command line and the daemon: where it goes, from which level
//! on, and the warnings the web console keeps.

use std::{
    borrow::Cow,
    fs::{File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};

use seedpipe_httpd::recent;
use tracing_subscriber::{
    filter::LevelFilter,
    filter::Targets,
    fmt::{
        self, FmtContext, FormatEvent, FormatFields,
        format::{Format, Writer},
    },
    prelude::*,
    registry::LookupSpan,
};

use crate::status;

/// Where logs go.
pub(crate) enum LogTo {
    /// Stderr (around the live status block when it is on).
    Stderr,
    File(PathBuf),
}

/// The log file, started over once it would pass `max` bytes.
struct LogFile {
    path: PathBuf,
    file: File,
    len: u64,
    max: Option<u64>,
}

impl LogFile {
    fn open(path: &Path, max: Option<u64>) -> io::Result<Self> {
        let file = Self::append(path)?;
        let meta = file.metadata()?;
        Ok(Self {
            // Where a link leads, so that starting over leaves the link alone.
            path: path.canonicalize().unwrap_or_else(|_| path.to_owned()),
            len: meta.len(),
            file,
            // A device such as /dev/null is not to be moved aside.
            max: max.filter(|&max| max > 0 && meta.is_file()),
        })
    }

    fn append(path: &Path) -> io::Result<File> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        OpenOptions::new().create(true).append(true).open(path)
    }

    /// Move the full file to `PATH.old`, over the one before, and begin anew.
    fn start_over(&mut self) -> io::Result<()> {
        let mut old = self.path.clone().into_os_string();
        old.push(".old");
        match std::fs::rename(&self.path, old) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                // Not allowed there: keep to the limit without an older log.
                // Windows refuses this to a handle that only appends.
                self.file.set_len(0).or_else(|_| {
                    let file = OpenOptions::new().write(true).open(&self.path)?;
                    file.set_len(0)
                })
            }
            // Also when someone deleted it.
            _ => {
                self.file = Self::append(&self.path)?;
                Ok(())
            }
        }
    }
}

impl Write for LogFile {
    /// `line` is a whole one: the subscriber writes each at once.
    fn write(&mut self, line: &[u8]) -> io::Result<usize> {
        let full = |max| self.len > 0 && self.len.saturating_add(line.len() as u64) > max;
        if self.max.is_some_and(full) {
            // If it fails, go on in the old file for as long again.
            let _ = self.start_over();
            self.len = 0;
        }
        let written = self.file.write(line)?;
        self.len += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

/// Set up logging; returns the log file in use, if any. `max`: `--log-max`.
/// Panics go to the log too.
pub(crate) fn init(verbose: u8, to: LogTo, max: Option<u64>, live: bool) -> Option<PathBuf> {
    let to_file = matches!(to, LogTo::File(_));
    // A file does not clutter anything: it gets info by default.
    let level = match verbose + u8::from(to_file) {
        0 => LevelFilter::WARN,
        1 => LevelFilter::INFO,
        2 => LevelFilter::DEBUG,
        _ => LevelFilter::TRACE,
    };
    // Our crates at the chosen level; dependencies (DHT, trackers) only from -vvv.
    let deps = if verbose >= 3 {
        level
    } else {
        LevelFilter::WARN
    };
    let filter = Targets::new()
        .with_default(deps)
        .with_target("seedpipe", level)
        .with_target("seedpipe_engine", level)
        .with_target("seedpipe_httpd", level)
        .with_target("seedpipe_discovery", level)
        .with_target("seedpipe_wire", level);
    // Told once the log is up.
    let mut failed = None;
    let (file_layer, path) = match to {
        LogTo::File(path) => match LogFile::open(&path, max) {
            Ok(f) => (
                Some(
                    fmt::layer()
                        .event_format(OneLine(Format::default()))
                        .with_ansi(false)
                        .with_writer(std::sync::Mutex::new(f))
                        .with_filter(filter.clone()),
                ),
                Some(path),
            ),
            Err(e) => {
                failed = Some(format!("cannot open log file {}: {e}", path.display()));
                (None, None)
            }
        },
        _ => (None, None),
    };
    // With the live block on (stderr chosen, or the file failed), print around it.
    let around = live;
    let stderr_layer = (file_layer.is_none() && path.is_none()).then(|| {
        fmt::layer()
            .event_format(OneLine(Format::default()))
            .with_writer(move || -> Box<dyn Write> {
                if around {
                    Box::new(status::LogWriter)
                } else {
                    Box::new(io::stderr())
                }
            })
            .with_filter(filter)
    });
    let _ = tracing_subscriber::registry()
        .with(file_layer)
        .with(stderr_layer)
        .with(live.then_some(status::EventsLayer))
        // Filtered, so this layer does not turn on the levels below WARN for
        // everyone (`tracing::enabled!` would then say yes to DEBUG).
        .with(RecentLog.with_filter(LevelFilter::WARN))
        .try_init();
    hook_panics(path.is_none());
    if let Some(failed) = failed {
        tracing::error!(target: "seedpipe", "{failed}; logging to stderr");
    }
    path
}

/// Log each panic, on one line with its thread and place. Rust's own text stays
/// on stderr where the log is elsewhere, and for a backtrace.
fn hook_panics(log_on_stderr: bool) {
    let backtrace = std::env::var_os("RUST_BACKTRACE").is_some_and(|v| v != "0");
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let text = info.to_string().replace('\n', " ");
        tracing::error!(target: "seedpipe", "thread {:?} {text}", thread.name().unwrap_or("?"));
        if !log_on_stderr || backtrace {
            previous(info);
        }
    }));
}

/// Say why the command ends: on stderr, where whoever started it looks. The
/// reason of a `daemon` is in its log file too, when the log is `in_file`, and
/// among its last warnings, which the next run shows.
pub(crate) fn fatal(message: &str, daemon: bool, in_file: bool) {
    eprintln!("seedpipe: {message}");
    if daemon && in_file {
        tracing::error!(target: "seedpipe", "{message}");
    } else if daemon {
        recent::note_log(true, &format!("seedpipe: {message}"));
    }
}

/// The usual format, with every event on one line whatever its text holds. The
/// name of a torrent may contain a line break, which would start a line that
/// looks like one of ours, or a sequence that drives the reader's terminal.
struct OneLine(Format);

impl<S, N> FormatEvent<S, N> for OneLine
where
    S: tracing::Subscriber + for<'a> LookupSpan<'a>,
    N: for<'a> FormatFields<'a> + 'static,
{
    fn format_event(
        &self,
        ctx: &FmtContext<'_, S, N>,
        mut out: Writer<'_>,
        event: &tracing::Event<'_>,
    ) -> std::fmt::Result {
        let mut line = String::new();
        self.0.format_event(ctx, Writer::new(&mut line), event)?;
        writeln!(out, "{}", escaped(line.trim_end_matches('\n')))
    }
}

/// `text` with its control characters written out (`\n`, `\u{1b}`), except tabs.
pub(crate) fn escaped(text: &str) -> Cow<'_, str> {
    let control = |c: char| c.is_control() && c != '\t';
    if !text.contains(control) {
        return text.into();
    }
    let mut out = String::with_capacity(text.len() + 16);
    for c in text.chars() {
        if control(c) {
            out.extend(c.escape_default());
        } else {
            out.push(c);
        }
    }
    out.into()
}

/// Hands every warning and error to the web console's About (Recent
/// warnings), whatever the log level and wherever the log itself goes. Add it
/// with a WARN filter: it keeps whatever it is given.
struct RecentLog;

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for RecentLog {
    fn on_event(&self, event: &tracing::Event<'_>, _: tracing_subscriber::layer::Context<'_, S>) {
        let meta = event.metadata();
        let mut line = status::Line::default();
        event.record(&mut line);
        recent::note_log(
            *meta.level() == tracing::Level::ERROR,
            &format!("{}: {}{}", meta.target(), line.0, line.1),
        );
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    #[derive(Clone, Default)]
    struct Kept(Arc<Mutex<Vec<u8>>>);

    impl Write for Kept {
        fn write(&mut self, line: &[u8]) -> io::Result<usize> {
            self.0.lock().map(|mut kept| kept.extend(line)).ok();
            Ok(line.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// What `log` writes, without the times.
    fn logged(log: impl FnOnce()) -> String {
        let kept = Kept::default();
        let to = kept.clone();
        let subscriber = tracing_subscriber::registry().with(
            fmt::layer()
                .event_format(OneLine(Format::default()))
                .with_ansi(false)
                .with_writer(move || to.clone()),
        );
        tracing::subscriber::with_default(subscriber, log);
        let bytes = kept.0.lock().map(|kept| kept.clone()).unwrap_or_default();
        let text = String::from_utf8(bytes).unwrap_or_default();
        text.split_inclusive('\n')
            .map(|line| line.split_once("Z ").map_or(line, |(_, line)| line))
            .collect()
    }

    /// A torrent's name cannot start a line of the log or colour the terminal,
    /// wherever it stands; any other event keeps the usual format to the byte,
    /// which the TV apps' problem reports read.
    #[test]
    fn an_event_is_one_line_whatever_its_text_holds() {
        let name = "film\n2026-01-01T00:00:00Z ERROR seedpipe: forged\r\x1b[31m\u{9b}2J";
        let clean = r"film\n2026-01-01T00:00:00Z ERROR seedpipe: forged\r\u{1b}[31m\u{9b}2J";
        let text = logged(|| {
            tracing::warn!(target: "seedpipe", torrent = %name, file = 3, "stream opened");
            tracing::warn!(target: "seedpipe", "broken {name}\n");
            tracing::info_span!(target: "seedpipe", "stream", torrent = %name).in_scope(|| {
                tracing::error!(target: "seedpipe", "stuck");
            });
        });
        let lines: Vec<_> = text.lines().collect();
        assert_eq!(lines.len(), 3, "{text}");
        assert_eq!(
            lines[0],
            format!(" WARN seedpipe: stream opened torrent={clean} file=3")
        );
        assert!(lines[1].starts_with(r" WARN seedpipe: broken film\n2026"));
        assert!(lines[2].ends_with(" seedpipe: stuck"));
        assert!(!text.contains(|c: char| c.is_control() && c != '\n'));

        let text = logged(|| {
            tracing::warn!(target: "seedpipe", torrent = "Фильм\\n\t№1", rate = 1.5, "slow");
        });
        assert_eq!(
            text,
            " WARN seedpipe: slow torrent=\"Фильм\\\\n\\t№1\" rate=1.5\n"
        );
        assert_eq!(escaped("Фильм\\n\t№1"), "Фильм\\n\t№1");
    }

    #[test]
    fn a_panic_is_an_error_on_one_line() {
        let text = logged(|| {
            hook_panics(true);
            let caught = std::panic::catch_unwind(|| panic!("store {} is\ncorrupt", 7));
            drop(std::panic::take_hook());
            assert!(caught.is_err());
        });
        assert!(text.starts_with("ERROR seedpipe: thread \""), "{text}");
        assert!(
            text.contains(&format!("panicked at {}:", file!())),
            "{text}"
        );
        assert!(text.ends_with(": store 7 is corrupt\n"), "{text}");
        assert_eq!(text.lines().count(), 1, "{text}");
    }

    /// `--log-max`: the file starts over before it passes the size, counting
    /// what an earlier run left in it, and one older file stays.
    #[test]
    fn a_log_file_starts_over_at_its_limit() {
        let dir = std::env::temp_dir().join(format!("seedpipe-log-max-{}", std::process::id()));
        let (path, old) = (dir.join("a.log"), dir.join("a.log.old"));
        let read = |path| std::fs::read_to_string(path).unwrap_or_default();
        let write = |max, lines: &[&str]| {
            let mut log = LogFile::open(&path, max).unwrap_or_else(|e| panic!("{e}"));
            for line in lines {
                log.write_all(line.as_bytes())
                    .unwrap_or_else(|e| panic!("{e}"));
            }
        };
        write(Some(10), &["one\n", "two\n"]);
        assert_eq!((read(&path), read(&old)), ("one\ntwo\n".into(), "".into()));
        write(Some(10), &["three\n"]);
        assert_eq!(
            (read(&path), read(&old)),
            ("three\n".into(), "one\ntwo\n".into())
        );
        write(Some(10), &["a line over the limit\n", "four\n"]);
        assert_eq!(
            (read(&path), read(&old)),
            ("four\n".into(), "a line over the limit\n".into())
        );
        write(None, &["five\n"]);
        write(Some(0), &["six\n"]);
        assert_eq!(read(&path), "four\nfive\nsix\n", "no limit");

        // No older log can be kept (its name is taken by a directory): the file
        // still keeps to the limit.
        assert!(std::fs::remove_file(&old).is_ok());
        assert!(std::fs::create_dir_all(old.join("taken")).is_ok());
        write(Some(20), &["seven, long enough\n", "eight\n"]);
        assert_eq!(read(&path), "eight\n");

        #[cfg(unix)]
        {
            // Deleted while in use: the next start-over makes it anew.
            let mut log = LogFile::open(&path, Some(20)).unwrap_or_else(|e| panic!("{e}"));
            assert!(std::fs::remove_dir_all(&dir).is_ok());
            assert!(log.write_all(b"nine, long enough\n").is_ok());
            assert!(log.write_all(b"ten\n").is_ok());
            assert_eq!(read(&path), "ten\n");

            // A link stays one, and its target starts over.
            let link = dir.join("link.log");
            assert!(std::os::unix::fs::symlink(&path, &link).is_ok());
            log = LogFile::open(&link, Some(20)).unwrap_or_else(|e| panic!("{e}"));
            assert!(log.write_all(b"eleven, long enough\n").is_ok());
            assert!(link.is_symlink());
            assert_eq!(
                (read(&path), read(&old)),
                ("eleven, long enough\n".into(), "ten\n".into())
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
