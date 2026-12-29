//! What a user can report without a terminal or logcat: the host's last
//! warnings, errors and notes (service starts, memory pressure), this run's
//! and the previous run's, and what the host recorded about its own stops.
//!
//! This run's lines are kept in memory and, once the host names a directory
//! ([`keep_in`]), in `events.log` there, so they survive the process being
//! killed: the next run shows them as the previous run and says whether it
//! ended with a clean stop. Lines are few (warnings are rare), so each is
//! written as it comes, unbuffered and without `fsync`: a kill loses nothing
//! the kernel already has.
//!
//! A warning that comes back may sum up the earlier ones, with ` times=N` after its
//! message. It then takes the place of the earlier line and keeps its age, that of
//! the first time. The file has them all until it is rewritten.

use std::{
    collections::VecDeque,
    fs::File,
    io::{self, Seek as _, SeekFrom, Write as _},
    path::Path,
    sync::{Mutex, MutexGuard, PoisonError},
};

/// Lines kept per run, the longest one in bytes, and the file size at which
/// it is rewritten from the lines kept: about 12 KiB in memory at most.
const LINES: usize = 40;
const LINE_MAX: usize = 300;
const FILE_MAX: usize = 32 * 1024;
/// The file's name in the directory the host names.
pub const FILE_NAME: &str = "events.log";
/// Longest host stops text kept, in bytes: ten lines and their descriptions fit.
const STOPS_MAX: usize = 4096;
/// The note a clean stop leaves; a previous run without it at the end was
/// killed or crashed.
const STOPPED: &str = "stopped";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Level {
    Note,
    Warn,
    Error,
}

impl Level {
    fn word(self) -> &'static str {
        match self {
            Self::Note => "NOTE",
            Self::Warn => "WARN",
            Self::Error => "ERROR",
        }
    }

    fn of(word: &str) -> Option<Self> {
        [Self::Note, Self::Warn, Self::Error]
            .into_iter()
            .find(|level| level.word() == word)
    }
}

struct Line {
    at: u64,
    level: Level,
    text: String,
}

impl Line {
    /// As stored: `1797455640 WARN text`.
    fn stored(&self) -> String {
        format!("{} {} {}\n", self.at, self.level.word(), self.text)
    }

    fn parse(stored: &str) -> Option<Self> {
        let (at, rest) = stored.split_once(' ')?;
        let (level, text) = rest.split_once(' ').unwrap_or((rest, ""));
        Some(Self {
            at: at.parse().ok()?,
            level: Level::of(level)?,
            text: text.to_owned(),
        })
    }

    /// Whether this line, `message times=N ... stream=S`, says how often `earlier`
    /// came back: that has the same message and stream.
    fn sums_up(&self, earlier: &Self) -> bool {
        let Some((message, fields)) = self.text.split_once(" times=") else {
            return false;
        };
        let Some((_, stream)) = fields.rsplit_once(" stream=") else {
            return false;
        };
        let fields = earlier.text.strip_prefix(message);
        self.level == earlier.level
            && fields
                .filter(|fields| fields.starts_with(' '))
                .and_then(|fields| fields.rsplit_once(" stream="))
                .is_some_and(|(_, earlier)| earlier == stream)
    }

    /// As shown at `now` (Unix seconds): `-2h5m WARN text`.
    fn shown(&self, now: u64, out: &mut String) {
        use std::fmt::Write as _;
        let age = now.saturating_sub(self.at);
        let _ = match age {
            0..60 => write!(out, "-{age}s"),
            60..3600 => write!(out, "-{}m", age / 60),
            3600..86400 => write!(out, "-{}h{}m", age / 3600, age % 3600 / 60),
            _ => write!(out, "-{}d{}h", age / 86400, age % 86400 / 3600),
        };
        let _ = writeln!(out, " {} {}", self.level.word(), self.text);
    }
}

struct Recent {
    lines: VecDeque<Line>,
    previous: VecDeque<Line>,
    file: Option<File>,
    /// The bytes of whole lines in the file, and the lines it does not have yet: a
    /// write failed. They go with the next line.
    written: usize,
    unwritten: String,
    stops: String,
}

static RECENT: Mutex<Recent> = Mutex::new(Recent {
    lines: VecDeque::new(),
    previous: VecDeque::new(),
    file: None,
    written: 0,
    unwritten: String::new(),
    stops: String::new(),
});

fn recent() -> MutexGuard<'static, Recent> {
    RECENT.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Keep `line`: in the place of the one it sums up, else as the newest of [`LINES`].
fn keep(lines: &mut VecDeque<Line>, line: Line) {
    if let Some(earlier) = lines.iter_mut().rfind(|earlier| line.sums_up(earlier)) {
        earlier.text = line.text;
        return;
    }
    if lines.len() >= LINES {
        lines.pop_front();
    }
    lines.push_back(line);
}

/// `text` cut to `max` bytes at a character boundary.
fn cut(text: &str, max: usize) -> &str {
    let mut end = text.len().min(max);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// `text` with a space for each line break and other control character, so that a
/// torrent's name cannot add a line of its own or drive the reader's terminal.
pub fn one_line(text: &str) -> String {
    text.replace(char::is_control, " ")
}

impl Recent {
    fn push(&mut self, level: Level, text: &str) {
        let line = Line {
            at: crate::auth::unix_seconds().unwrap_or_default(),
            level,
            text: one_line(cut(text, LINE_MAX)),
        };
        let stored = line.stored();
        keep(&mut self.lines, line);
        if self.file.is_some() {
            self.unwritten.push_str(&stored);
            // A full disk may have room again by the next line. Never log from here.
            let _ = self.write();
        }
    }

    /// Bring the file up to date. What fails to be written stays for the next time.
    fn write(&mut self) -> io::Result<()> {
        let Some(file) = &mut self.file else {
            return Ok(());
        };
        // Past the size limit, start the file over with the lines kept.
        if self.written + self.unwritten.len() > FILE_MAX {
            self.unwritten = self.lines.iter().map(Line::stored).collect();
            self.written = 0;
        }
        // Behind the last whole line: a write that failed may have left a part.
        let at = self.written as u64;
        if file.stream_position()? != at || file.metadata()?.len() != at {
            file.set_len(at)?;
            file.seek(SeekFrom::Start(at))?;
        }
        file.write_all(self.unwritten.as_bytes())?;
        self.written += self.unwritten.len();
        self.unwritten.clear();
        Ok(())
    }
}

/// Keep this run's lines in `dir/events.log` from now on, those already
/// noted included, and read the file a previous run left there as the
/// previous run. The first call in a process counts; later ones (the TV app
/// restarts its engine in place) change nothing. Returns whether the lines are
/// in the file now; where only the write failed, the next line tries again.
pub fn keep_in(dir: &Path) -> bool {
    let mut recent = recent();
    if recent.file.is_some() {
        return true;
    }
    let path = dir.join(FILE_NAME);
    if let Ok(old) = std::fs::read_to_string(&path) {
        let mut previous = VecDeque::new();
        for line in old.lines().filter_map(Line::parse) {
            keep(&mut previous, line);
        }
        recent.previous = previous;
    }
    let Ok(file) = File::create(&path) else {
        return false;
    };
    recent.file = Some(file);
    recent.unwritten = recent.lines.iter().map(Line::stored).collect();
    recent.write().is_ok()
}

/// Keep a warning (or an error) the host logged. Hosts call it from their
/// log sink: it takes one short lock and never logs.
pub fn note_log(error: bool, text: &str) {
    recent().push(if error { Level::Error } else { Level::Warn }, text);
}

/// Keep something worth knowing in a problem report that is no warning: the
/// host started, Android asked for memory, the service was restarted.
pub fn note_event(text: &str) {
    recent().push(Level::Note, text);
}

/// Note a clean stop, so the next run does not call this one killed.
pub fn note_stopped() {
    note_event(STOPPED);
}

/// Set what the host recorded about its own earlier stops (the TV app: since
/// when it runs and why Android ended it before), in the host's language.
pub fn set_host_stops(text: &str) {
    cut(text, STOPS_MAX).trim().clone_into(&mut recent().stops);
}

/// The host's stops text; empty on hosts that record none.
pub fn host_stops() -> String {
    recent().stops.clone()
}

/// This run's lines at `now` (Unix seconds), newest first, each with its
/// age; empty when there are none.
pub fn this_run(now: u64) -> String {
    let recent = recent();
    let mut out = String::new();
    for line in recent.lines.iter().rev() {
        line.shown(now, &mut out);
    }
    out.truncate(out.trim_end().len());
    out
}

/// The previous run's lines at `now`, newest first, under a first line that
/// says how it ended; empty when no previous run left any.
pub fn previous_run(now: u64) -> String {
    let recent = recent();
    let Some(last) = recent.previous.back() else {
        return String::new();
    };
    let mut out = if last.level == Level::Note && last.text == STOPPED {
        "ended with a clean stop\n".to_owned()
    } else {
        "ended without a clean stop (killed, crashed or power lost)\n".to_owned()
    };
    for line in recent.previous.iter().rev() {
        line.shown(now, &mut out);
    }
    out.truncate(out.trim_end().len());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The lines about a film that is too slow again and again become one with a
    /// count, as old as the first. Another film, a later time and other warnings keep
    /// theirs.
    #[test]
    fn a_line_that_sums_up_takes_the_place_of_the_earlier_one() {
        let first = "engine: too slow download_bps=9 file=0 stream=7";
        let other_film = "engine: too slow download_bps=5 file=0 stream=70";
        let stuck = "engine: stream stuck file=0 stream=7";
        let fifteen = "engine: too slow times=15 lowest_bps=4 file=0 stream=7";
        let forty = "engine: too slow times=40 lowest_bps=3 file=0 stream=7";
        let later = "engine: too slow download_bps=8 file=0 stream=7";
        let twice = "engine: too slow times=2 lowest_bps=6 file=0 stream=7";
        // Its first line is gone, or it is about something else.
        let unknown = "engine: too slow times=3 lowest_bps=6 file=0 stream=8";
        let no_stream = "engine: too slow times=3";
        let warn = |at, text: &str| Line {
            at,
            level: Level::Warn,
            text: text.to_owned(),
        };
        let mut lines = VecDeque::new();
        let texts = [
            first, other_film, stuck, fifteen, forty, later, twice, unknown, no_stream,
        ];
        for (at, text) in (0..).zip(texts) {
            keep(&mut lines, warn(at, text));
        }
        let kept: Vec<_> = lines.iter().map(|l| (l.at, l.text.as_str())).collect();
        let expected = [
            (0, forty),
            (1, other_film),
            (2, stuck),
            (5, twice),
            (7, unknown),
            (8, no_stream),
        ];
        assert_eq!(kept, expected);
        let error = Line {
            level: Level::Error,
            ..warn(9, forty)
        };
        assert!(!lines.iter().any(|line| error.sums_up(line)));
    }

    /// A full disk: the lines that could not be written, or only in part, follow with
    /// the next one that can.
    #[test]
    fn a_failed_write_is_made_up_for() {
        let path = std::env::temp_dir().join(format!("seedpipe-unwritten-{}", std::process::id()));
        let writable = || File::options().write(true).open(&path).unwrap();
        let texts = || {
            let stored = std::fs::read_to_string(&path).unwrap();
            let lines: Option<Vec<_>> = stored.lines().map(Line::parse).collect();
            let lines = lines.unwrap_or_else(|| panic!("{stored}"));
            lines.into_iter().map(|l| l.text).collect::<Vec<_>>()
        };
        let mut recent = Recent {
            lines: VecDeque::new(),
            previous: VecDeque::new(),
            file: Some(File::create(&path).unwrap()),
            written: 0,
            unwritten: String::new(),
            stops: String::new(),
        };
        recent.push(Level::Warn, "one");
        // Only for reading: each write fails.
        recent.file = Some(File::open(&path).unwrap());
        recent.push(Level::Warn, "two");
        recent.push(Level::Warn, "three");
        assert_eq!(texts(), ["one"]);
        let mut part = File::options().append(true).open(&path).unwrap();
        part.write_all(b"17").unwrap();
        recent.file = Some(writable());
        recent.push(Level::Note, STOPPED);
        assert_eq!(texts(), ["one", "two", "three", STOPPED]);

        // For long: no more is held back than the lines kept, or a full file.
        recent.file = Some(File::open(&path).unwrap());
        for n in 0..1000 {
            recent.push(Level::Warn, &format!("{n} {}", "x".repeat(LINE_MAX)));
            assert!(recent.unwritten.len() <= FILE_MAX);
        }
        recent.file = Some(writable());
        recent.push(Level::Note, STOPPED);
        assert_eq!(recent.written as u64, path.metadata().unwrap().len());
        assert!(recent.written <= FILE_MAX);
        assert_eq!(texts().last().unwrap(), STOPPED);
        assert!(texts().len() >= LINES);
        std::fs::remove_file(&path).unwrap();
    }

    /// One test, as the lines are process-wide: they are kept newest first
    /// with their age, cut and capped, written to the file, and read back by
    /// the next run as the previous one, which knows how that run ended.
    #[test]
    fn lines_survive_into_the_next_run() {
        let dir = std::env::temp_dir().join(format!("seedpipe-recent-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("events.log"),
            "100 NOTE started 1.0.0\ngarbage\n130 WARN slow rate=1 stream=3\n\
             150 WARN slow times=5 stream=3\n160 WARN peer port busy\n\
             170 WARN slow times=9 stream=3\n",
        )
        .unwrap();
        note_event("before the directory is known");
        keep_in(&dir);
        for n in 0..LINES + 5 {
            note_log(
                n % 2 == 1,
                &format!("line {n} <b>\r\x1b[31mmore\n{}", "x".repeat(400)),
            );
        }
        let now = crate::auth::unix_seconds().unwrap() + 125;

        let shown = this_run(now);
        let lines: Vec<&str> = shown.lines().collect();
        assert_eq!(lines.len(), LINES, "{shown}");
        assert!(
            lines[0].starts_with("-2m WARN line 44 <b>  [31mmore xxx"),
            "{shown}"
        );
        assert!(lines[1].starts_with("-2m ERROR line 43"), "{shown}");
        assert!(
            lines.iter().all(|line| line.len() < LINE_MAX + 20),
            "{shown}"
        );

        // The previous run did not stop cleanly; its bad line is skipped.
        let previous = previous_run(220);
        assert_eq!(
            previous,
            "ended without a clean stop (killed, crashed or power lost)\n-1m WARN peer port busy\n-1m WARN slow times=9 stream=3\n-2m NOTE started 1.0.0"
        );

        // A second keep_in changes nothing; the file holds this run so far.
        keep_in(&dir);
        note_stopped();
        let stored = std::fs::read_to_string(dir.join("events.log")).unwrap();
        assert!(stored.len() <= FILE_MAX, "{}", stored.len());
        let last = stored.lines().last().and_then(Line::parse).unwrap();
        assert!(last.level == Level::Note && last.text == STOPPED);
        assert!(stored.contains(" ERROR line 43 "), "{stored}");

        set_host_stops("  21:14 · low memory  ");
        assert_eq!(host_stops(), "21:14 · low memory");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
