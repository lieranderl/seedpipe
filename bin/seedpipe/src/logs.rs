//! The log of the command line and the daemon: where it goes, from which level
//! on, and the warnings the web console keeps.
//!
//! One level holds on every platform and wherever the log goes: `--log-level`,
//! `SEEDPIPE_LOG_LEVEL` or `log_level` in the config file. The console's Recent
//! warnings and `events.log` keep every warning and error whatever it is, so
//! that a report still has the cause.
//!
//! Each line tells its level to whatever stores it, as that reads it: `<4>`
//! before the line where stderr is the journal (sd-daemon(3)), the priority of a
//! message to the system log (`--syslog`), else the word in the text.

use std::{
    borrow::Cow,
    fs::{File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

use clap::{Args, ValueEnum};
use seedpipe_httpd::recent;
use tracing_subscriber::{
    Layer,
    filter::LevelFilter,
    filter::Targets,
    fmt::{
        self, FmtContext, FormatEvent, FormatFields, MakeWriter,
        format::{Format, Full, Writer},
        time::FormatTime,
    },
    prelude::*,
    registry::LookupSpan,
};

use crate::status;
#[cfg(target_os = "linux")]
use crate::syslog;

#[derive(Args)]
pub(crate) struct LogArgs {
    /// Increase log verbosity. Repeat for more detail.
    ///
    /// Stderr starts at warnings. Use -v for info, -vv for debug, and -vvv
    /// for trace output including dependencies. Log files start one level higher.
    #[arg(short, long, action = clap::ArgAction::Count, global = true, help_heading = "Logging")]
    verbose: u8,
    /// Log only this and worse (default warn, or info in a log file).
    ///
    /// Holds on stderr and in a log file alike. -v takes its place. With error or
    /// off, serve prints only its addresses at startup. The web console keeps the
    /// last warnings and errors whatever the level.
    #[arg(
        long,
        global = true,
        value_name = "LEVEL",
        env = "SEEDPIPE_LOG_LEVEL",
        value_enum,
        ignore_case = true,
        help_heading = "Logging"
    )]
    log_level: Option<LogLevel>,
    /// Append logs to a file. Use "-" for stderr.
    ///
    /// Logs default to stderr. During the interactive stream status display,
    /// logs go to seedpipe.log in $XDG_STATE_HOME/seedpipe or ~/.local/state/seedpipe
    /// (Linux), ~/Library/Logs/seedpipe (macOS) or %LOCALAPPDATA%\seedpipe (Windows).
    #[arg(long, global = true, value_name = "PATH", help_heading = "Logging")]
    pub(crate) log_file: Option<PathBuf>,
    /// Log to the system log at /dev/log, each line with its severity.
    ///
    /// For a service manager that records all of stderr as errors, as OpenWrt's
    /// does; the systemd journal needs no option. While there is no system log,
    /// logs go to stderr. Why a start failed always does, for that manager to
    /// record. --log-file takes its place.
    #[cfg(target_os = "linux")]
    #[arg(
        long,
        global = true,
        env = "SEEDPIPE_SYSLOG",
        value_parser = clap::builder::BoolishValueParser::new(),
        help_heading = "Logging"
    )]
    pub(crate) syslog: bool,
    /// Start the log file over at this size, keeping the previous one as PATH.old.
    ///
    /// Such as 512KiB, for a log in RAM. Each running seedpipe then needs a log
    /// file of its own. Without it, or with 0, the file has no limit.
    #[arg(long, global = true, value_name = "SIZE", env = "SEEDPIPE_LOG_MAX", value_parser = crate::parse_size, help_heading = "Logging")]
    pub(crate) log_max: Option<u64>,
}

impl LogArgs {
    /// How much to log; `in_file` is the config file's `log_level`.
    pub(crate) fn level(&self, in_file: Option<LogLevel>) -> Verbosity {
        match self.log_level.or(in_file) {
            Some(level) if self.verbose == 0 => Verbosity::Named(level),
            _ => Verbosity::Counted(self.verbose),
        }
    }
}

/// What `--log-level` takes. A closed list: `Targets` would read a misspelt
/// level as a crate's name and log nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum LogLevel {
    Off,
    Error,
    #[value(alias = "warning")]
    #[serde(alias = "warning")]
    Warn,
    Info,
    Debug,
    Trace,
}

/// How much to log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Verbosity {
    /// So many `-v` up from the default.
    Counted(u8),
    Named(LogLevel),
}

impl Verbosity {
    /// The level of our crates, and that of the dependencies (DHT, trackers),
    /// which get below warnings only at trace. By count a file starts one level
    /// higher: that does not clutter anything.
    fn levels(self, to_file: bool) -> (LevelFilter, LevelFilter) {
        let (ours, everything) = match self {
            Self::Counted(count) => (
                match count.saturating_add(u8::from(to_file)) {
                    0 => LevelFilter::WARN,
                    1 => LevelFilter::INFO,
                    2 => LevelFilter::DEBUG,
                    _ => LevelFilter::TRACE,
                },
                count >= 3,
            ),
            Self::Named(level) => (
                match level {
                    LogLevel::Off => LevelFilter::OFF,
                    LogLevel::Error => LevelFilter::ERROR,
                    LogLevel::Warn => LevelFilter::WARN,
                    LogLevel::Info => LevelFilter::INFO,
                    LogLevel::Debug => LevelFilter::DEBUG,
                    LogLevel::Trace => LevelFilter::TRACE,
                },
                level == LogLevel::Trace,
            ),
        };
        let deps = if everything {
            ours
        } else {
            ours.min(LevelFilter::WARN)
        };
        (ours, deps)
    }
}

/// What gets into the log: our crates' events at `ours`, others' at `deps`.
fn targets(ours: LevelFilter, deps: LevelFilter) -> Targets {
    Targets::new()
        .with_default(deps)
        // Below warnings its spans and events have trackers' whole addresses, and
        // a private tracker's holds the user's passkey. The spans would put it
        // before the lines of the HTTP client too.
        .with_target(TRACKERS, deps.min(LevelFilter::WARN))
        // Every seedpipe_* crate too: a target is a prefix.
        .with_target("seedpipe", ours)
}

/// The dependency that asks trackers for peers.
const TRACKERS: &str = "librqbit_tracker_comms";

/// Set while only errors, or nothing, are to be logged.
static QUIET: AtomicBool = AtomicBool::new(false);

/// Whether `serve` prints its routine lines on stdout: a service manager puts
/// them into the same log.
pub(crate) fn routine() -> bool {
    !QUIET.load(Ordering::Relaxed)
}

/// Where logs go.
pub(crate) enum LogTo {
    /// Stderr (around the live status block when it is on).
    Stderr,
    File(PathBuf),
    #[cfg(target_os = "linux")]
    Syslog,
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
pub(crate) fn init(
    verbosity: Verbosity,
    to: LogTo,
    max: Option<u64>,
    live: bool,
) -> Option<PathBuf> {
    let (ours, deps) = verbosity.levels(matches!(to, LogTo::File(_)));
    QUIET.store(ours < LevelFilter::WARN, Ordering::Relaxed);
    let filter = targets(ours, deps);
    // Told once the log is up.
    let mut failed = None;
    let mut path = None;
    let layer = match to {
        LogTo::Stderr => None,
        LogTo::File(at) => match LogFile::open(&at, max) {
            Ok(file) => {
                path = Some(at);
                let file = std::sync::Mutex::new(file);
                Some(lines(Format::default(), Head::None, file, filter.clone()))
            }
            Err(e) => {
                failed = Some(format!("cannot open log file {}: {e}", at.display()));
                None
            }
        },
        #[cfg(target_os = "linux")]
        LogTo::Syslog => {
            let mut to = syslog::Syslog::new(Path::new(syslog::PATH));
            if let Err(e) = to.connect() {
                failed = Some(format!("cannot log to {}: {e}", syslog::PATH));
            }
            // The time and the level are in what stands before the line.
            let format = Format::default().without_time().with_level(false);
            let to = std::sync::Mutex::new(to);
            Some(lines(format, Head::Syslog, to, filter.clone()))
        }
    };
    let layer = layer.unwrap_or_else(|| {
        if live {
            // Print around the live block.
            let to = || status::LogWriter;
            lines(Format::default(), Head::None, to, filter)
        } else if stderr_is_journal() {
            // The journal has the time. The level stays, as `journalctl` does
            // not show it.
            let format = Format::default().without_time();
            lines(format, Head::Journal, io::stderr, filter)
        } else {
            lines(Format::default(), Head::None, io::stderr, filter)
        }
    });
    let _ = tracing_subscriber::registry()
        .with(layer)
        .with(live.then_some(status::EventsLayer))
        // Filtered, so this layer does not turn on the levels below WARN for
        // everyone (`tracing::enabled!` would then say yes to DEBUG).
        .with(RecentLog.with_filter(LevelFilter::WARN))
        .try_init();
    hook_panics(path.is_none() && ours >= LevelFilter::ERROR);
    if let Some(failed) = failed {
        tracing::error!(target: "seedpipe", "{failed}; logging to stderr");
    }
    path
}

/// A layer that writes the log's lines `to` somewhere.
fn lines<S, T, W>(
    format: Format<Full, T>,
    head: Head,
    to: W,
    filter: Targets,
) -> Box<dyn Layer<S> + Send + Sync>
where
    S: tracing::Subscriber + for<'a> LookupSpan<'a> + Send + Sync,
    T: FormatTime + Send + Sync + 'static,
    W: for<'a> MakeWriter<'a> + Send + Sync + 'static,
{
    fmt::layer()
        .event_format(OneLine { format, head })
        .with_ansi(false)
        .with_writer(to)
        .with_filter(filter)
        .boxed()
}

/// Whether stderr is the journal: `$JOURNAL_STREAM` has its device and inode.
/// That it is set does not say so, as it stays for a program whose stderr was
/// sent elsewhere (systemd.exec(5)).
#[cfg(target_os = "linux")]
fn stderr_is_journal() -> bool {
    use std::os::{fd::AsFd, linux::fs::MetadataExt};
    let stderr = || File::from(io::stderr().as_fd().try_clone_to_owned()?).metadata();
    std::env::var("JOURNAL_STREAM").is_ok_and(|journal| {
        stderr().is_ok_and(|at| journal == format!("{}:{}", at.st_dev(), at.st_ino()))
    })
}

#[cfg(not(target_os = "linux"))]
fn stderr_is_journal() -> bool {
    false
}

/// Log each panic, on one line with its thread and place. Rust's own text stays
/// on stderr where the log's line is not, and for a backtrace.
fn hook_panics(logged_there: bool) {
    let backtrace = std::env::var_os("RUST_BACKTRACE").is_some_and(|v| v != "0");
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let text = info.to_string().replace('\n', " ");
        tracing::error!(target: "seedpipe", "thread {:?} {text}", thread.name().unwrap_or("?"));
        if !logged_there || backtrace {
            previous(info);
        }
    }));
}

/// Print `text` where stderr is the journal: each line is an error.
fn eprint_errors(text: &str) {
    for line in text.lines().filter(|line| !line.is_empty()) {
        eprintln!("<3>{line}");
    }
}

/// End over a command line, or a variable, that is not valid.
pub(crate) fn refuse(error: &clap::Error) -> ! {
    if error.use_stderr() && stderr_is_journal() {
        eprint_errors(&error.to_string());
        std::process::exit(error.exit_code());
    }
    error.exit()
}

/// Say why the command ends: on stderr, where whoever started it looks. The
/// reason of a `daemon` is in its log file too, when the log is `in_file`, and
/// among its last warnings, which the next run shows.
pub(crate) fn fatal(message: &str, daemon: bool, in_file: bool) {
    let line = format!("seedpipe: {message}");
    if stderr_is_journal() {
        eprint_errors(&line);
    } else {
        eprintln!("{line}");
    }
    if daemon && in_file {
        tracing::error!(target: "seedpipe", "{message}");
    } else if daemon {
        recent::note_log(true, &format!("seedpipe: {message}"));
    }
}

/// What stands before a line for the one who stores it.
#[derive(Clone, Copy)]
enum Head {
    None,
    /// `<4>`: sd-daemon(3).
    Journal,
    #[cfg(target_os = "linux")]
    Syslog,
}

/// The usual format behind a [`Head`], with every event on one line whatever its
/// text holds. The name of a torrent may contain a line break, which would start
/// a line that looks like one of ours, or a sequence that drives the reader's
/// terminal.
struct OneLine<T> {
    format: Format<Full, T>,
    head: Head,
}

impl<S, N, T> FormatEvent<S, N> for OneLine<T>
where
    S: tracing::Subscriber + for<'a> LookupSpan<'a>,
    N: for<'a> FormatFields<'a> + 'static,
    T: FormatTime,
{
    fn format_event(
        &self,
        ctx: &FmtContext<'_, S, N>,
        mut out: Writer<'_>,
        event: &tracing::Event<'_>,
    ) -> std::fmt::Result {
        let mut line = String::new();
        self.format
            .format_event(ctx, Writer::new(&mut line), event)?;
        // syslog(3)'s numbers.
        let severity = match *event.metadata().level() {
            tracing::Level::ERROR => 3,
            tracing::Level::WARN => 4,
            tracing::Level::INFO => 6,
            _ => 7,
        };
        let line = line.trim_end_matches('\n');
        // Without the time the level begins the line, padded to five letters.
        let line = match self.head {
            Head::None => line,
            Head::Journal => {
                write!(out, "<{severity}>")?;
                line.trim_start()
            }
            #[cfg(target_os = "linux")]
            Head::Syslog => {
                let now = std::time::SystemTime::now();
                out.write_str(&syslog::header(severity, now))?;
                line.trim_start()
            }
        };
        writeln!(out, "{}", escaped(line))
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

impl<S: tracing::Subscriber> Layer<S> for RecentLog {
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
        let text = logged_as(Format::default(), Head::None, log);
        text.split_inclusive('\n')
            .map(|line| line.split_once("Z ").map_or(line, |(_, line)| line))
            .collect()
    }

    fn logged_as<T: FormatTime + Send + Sync + 'static>(
        format: Format<Full, T>,
        head: Head,
        log: impl FnOnce(),
    ) -> String {
        let kept = Kept::default();
        let to = kept.clone();
        let subscriber = tracing_subscriber::registry().with(
            fmt::layer()
                .event_format(OneLine { format, head })
                .with_ansi(false)
                .with_writer(move || to.clone()),
        );
        tracing::subscriber::with_default(subscriber, log);
        let bytes = kept.0.lock().map(|kept| kept.clone()).unwrap_or_default();
        String::from_utf8(bytes).unwrap_or_default()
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

    /// Whoever stores the log gets each line's level in its own way.
    #[test]
    fn the_journal_and_the_system_log_get_the_severity() {
        let log = || {
            tracing::error!(target: "seedpipe", "a\nb");
            tracing::warn!(target: "seedpipe", file = 3, "c");
        };
        let journal = Format::default().without_time();
        assert_eq!(
            logged_as(journal, Head::Journal, log),
            "<3>ERROR seedpipe: a\\nb\n<4>WARN seedpipe: c file=3\n"
        );
        #[cfg(target_os = "linux")]
        {
            let format = Format::default().without_time().with_level(false);
            let text = logged_as(format, Head::Syslog, log);
            let id = std::process::id();
            let expected = [(27, r"a\nb"), (28, "c file=3")];
            for (line, (priority, message)) in text.lines().zip(expected) {
                assert!(line.starts_with(&format!("<{priority}>")), "{line}");
                let end = format!(" seedpipe[{id}]: seedpipe: {message}");
                assert!(line.ends_with(&end), "{line}");
            }
            assert_eq!(text.lines().count(), 2, "{text}");
        }
    }

    #[test]
    fn a_named_level_is_the_level_and_v_counts_from_the_default() {
        use LevelFilter as F;
        use Verbosity::{Counted, Named};
        assert_eq!(Counted(0).levels(false), (F::WARN, F::WARN));
        assert_eq!(Counted(0).levels(true), (F::INFO, F::WARN));
        assert_eq!(Counted(1).levels(false), (F::INFO, F::WARN));
        assert_eq!(Counted(2).levels(true), (F::TRACE, F::WARN));
        assert_eq!(Counted(3).levels(false), (F::TRACE, F::TRACE));
        assert_eq!(Counted(255).levels(true), (F::TRACE, F::TRACE));
        for to_file in [false, true] {
            for (level, ours, deps) in [
                (LogLevel::Off, F::OFF, F::OFF),
                (LogLevel::Error, F::ERROR, F::ERROR),
                (LogLevel::Warn, F::WARN, F::WARN),
                (LogLevel::Debug, F::DEBUG, F::WARN),
                (LogLevel::Trace, F::TRACE, F::TRACE),
            ] {
                assert_eq!(Named(level).levels(to_file), (ours, deps));
            }
        }

        // The option goes before the config file, and -v before both.
        let args = |verbose, log_level| LogArgs {
            verbose,
            log_level,
            log_file: None,
            #[cfg(target_os = "linux")]
            syslog: false,
            log_max: None,
        };
        let (error, info) = (Some(LogLevel::Error), Some(LogLevel::Info));
        assert_eq!(args(0, None).level(None), Counted(0));
        assert_eq!(args(0, None).level(error), Named(LogLevel::Error));
        assert_eq!(args(0, info).level(error), Named(LogLevel::Info));
        assert_eq!(args(1, info).level(error), Counted(1));
    }

    /// Its spans and events have a private tracker's passkey.
    #[test]
    fn the_tracker_library_stays_at_warnings_at_trace() {
        let (ours, deps) = Verbosity::Counted(3).levels(false);
        let filter = targets(ours, deps);
        let enabled = |target, level| filter.would_enable(target, &level);
        let trackers = "librqbit_tracker_comms::tracker_comms";
        assert!(enabled(trackers, tracing::Level::WARN));
        assert!(!enabled(trackers, tracing::Level::INFO));
        assert!(enabled("librqbit_dht", tracing::Level::TRACE));
        assert!(enabled("seedpipe_discovery", tracing::Level::TRACE));
        assert!(
            !targets(LevelFilter::OFF, LevelFilter::OFF)
                .would_enable(trackers, &tracing::Level::ERROR)
        );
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
