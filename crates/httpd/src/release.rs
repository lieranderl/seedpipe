//! What a torrent's name says, and the title shown for it: `Sintel (2010)` for
//! `Sintel.2010.1080p.BluRay.x264-GRP.mkv`, `Some Show S01E02` for an episode.
//! The console, the API (so the TV app and Lampa), DLNA and the poster search
//! all read names here, so they agree.

use std::borrow::Cow;

use seedpipe_engine::{TorrentCategory, TorrentDetails};

/// The title to show: the one saved, else what the name says for a film or a
/// series, else the name as it is. Without a category, only a name that is
/// clearly a video's is changed; music and the rest keep theirs.
pub(crate) fn display_title<'a>(details: &'a TorrentDetails, name: &'a str) -> Cow<'a, str> {
    match &details.title {
        Some(title) => Cow::Borrowed(title),
        None => named_title(name, details.category),
    }
}

/// The title to save for the one an app sent with a torrent it adds. NUM sends
/// a tracker's name for the torrent, `[NUM] Film / Original / 2026 / BDRip`:
/// that is read as a torrent's own name is, `Film (2026)`.
pub(crate) fn sent_title(title: &str, category: TorrentCategory) -> Cow<'_, str> {
    match title.strip_prefix("[NUM] ") {
        Some(name) => named_title(name.trim_start(), category),
        None => Cow::Borrowed(title),
    }
}

/// What `name` says the title of a film or a series is, else the name.
fn named_title(name: &str, category: TorrentCategory) -> Cow<'_, str> {
    let film = match category {
        TorrentCategory::Movie => Some(true),
        TorrentCategory::Series => Some(false),
        TorrentCategory::None => None,
        TorrentCategory::Music | TorrentCategory::Other => return Cow::Borrowed(name),
    };
    let release = Release::parse(name, film, this_year());
    if film.is_none() && !release.video {
        return Cow::Borrowed(name);
    }
    release.title(film).map_or(Cow::Borrowed(name), Cow::Owned)
}

/// What a release name such as `Sintel.2010.1080p.BluRay.x264-GRP.mkv` or
/// `Синтел / Sintel (Colin Levy) [2010, BDRip]` says.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Release {
    /// The title, and the other languages' after a ` / `.
    pub titles: Vec<String>,
    /// The first title, with the brackets that belong to it: `The Office (US)`.
    shown: Option<String>,
    pub year: Option<u16>,
    pub series: bool,
    /// The season and episodes as `S02`, `S01E02` or `E05`, or a daily show's
    /// date; empty without any.
    pub mark: String,
    /// The same as the name spells it when that is English words, which a
    /// film's title may have too: `Season 2`.
    spelled: String,
    /// Which of the year's or the day's events it is: ` Semi Final 1`.
    event: String,
    /// The year stands before the season: it tells two series apart.
    dated: bool,
    /// Only a video is named like this.
    video: bool,
}

/// Words that end a title and only name video. Not ones that also occur in titles
/// (web, dvd, cam).
const VIDEO_TAGS: [&str; 32] = [
    "bluray",
    "blu-ray",
    "bdrip",
    "brrip",
    "bdremux",
    "remux",
    "web-dl",
    "webdl",
    "webrip",
    "web-dlrip",
    "webdlrip",
    "hdtv",
    "hdtvrip",
    "hdrip",
    "dvdrip",
    "dvdscr",
    "dvd5",
    "dvd9",
    "camrip",
    "satrip",
    "tvrip",
    "x264",
    "x265",
    "h264",
    "h265",
    "h.264",
    "h.265",
    "hevc",
    "avc",
    "av1",
    "xvid",
    "divx",
];

/// Words that end a title but also name music, games or pictures.
const TAGS: [&str; 9] = [
    "4k", "uhd", "hdr", "hdr10", "aac", "ac3", "eac3", "dts", "10bit",
];

/// Words that end a title only when no year or season does: `The Proper Care… (2006)`.
const EDITIONS: [&str; 3] = ["proper", "repack", "remastered"];

/// Words that only name something else: a season's soundtrack is not a season.
const NOT_VIDEO: [&str; 24] = [
    "flac",
    "mp3",
    "m4a",
    "m4b",
    "ape",
    "wav",
    "wavpack",
    "alac",
    "lossless",
    "ost",
    "soundtrack",
    "audiobook",
    "аудиокнига",
    "аудиоспектакль",
    "радиоспектакль",
    "pdf",
    "epub",
    "fb2",
    "mobi",
    "djvu",
    "rtf",
    "cbr",
    "cbz",
    "pc",
];

/// Files that are no videos, whatever their names say: `… (Webrip).cbr`.
const OTHER_FILES: [&str; 10] = [
    "mp3", "flac", "m4a", "m4b", "pdf", "epub", "fb2", "djvu", "cbr", "cbz",
];

/// What follows Blu-ray in the names of programs and albums.
const NOT_DISCS: [&str; 6] = [
    "audio",
    "player",
    "ripper",
    "converter",
    "burner",
    "creator",
];

/// The parts something comes in: `Vol. 1`, `Часть 2`.
const PARTS: [&str; 8] = ["part", "pt", "vol", "volume", "disc", "disk", "cd", "часть"];

/// Words with a number of their own: `Round06`, `CD2`.
const EVENTS: [&str; 10] = [
    "round", "week", "day", "part", "stage", "game", "match", "race", "cd", "disc",
];

/// Words between the year and the tags that tell a year's events apart.
const SESSIONS: [&str; 18] = [
    "vs",
    "против",
    "race",
    "qualifying",
    "sprint",
    "practice",
    "prix",
    "gp",
    "prelims",
    "card",
    "ceremony",
    "semi",
    "semifinal",
    "гонка",
    "квалификация",
    "спринт",
    "гран-при",
    "полуфинал",
];

const EXTENSIONS: [&str; 13] = [
    "torrent", "mkv", "mk3d", "mp4", "avi", "m4v", "mov", "webm", "wmv", "ts", "m2ts", "tp", "trp",
];

impl Release {
    /// `film` is what the category says, if anything: a film has no season,
    /// so `Open Season 2` stays whole.
    pub fn parse(name: &str, film: Option<bool>, this_year: u16) -> Self {
        let mut name = name.trim();
        let mut video = false;
        while let Some((rest, extension)) = name.rsplit_once('.')
            && EXTENSIONS.contains(&extension.to_ascii_lowercase().as_str())
        {
            video |= !extension.eq_ignore_ascii_case("torrent");
            name = rest;
        }
        let other = name
            .rsplit_once('.')
            .is_some_and(|(_, last)| OTHER_FILES.contains(&last.to_ascii_lowercase().as_str()));
        let name = split(ungrouped(name.trim()));
        let words: Vec<&str> = name.split_whitespace().collect();
        let bare: Vec<String> = words
            .iter()
            .map(|word| {
                word.trim_matches(|c: char| !c.is_alphanumeric())
                    .to_lowercase()
            })
            .collect();
        let years: Vec<Option<u16>> = bare
            .iter()
            .map(|word| {
                let word = word.split(['-', '–']).next().unwrap_or_default();
                let year = (word.len() == 4 && digits(word)).then(|| word.parse().ok());
                year.flatten()
                    .filter(|year| (1900..=this_year + 1).contains(year))
            })
            .collect();
        let year_at = |i: usize| years.get(i).copied().flatten();
        let first = |i: usize| bare[i].split('-').next().unwrap_or_default();
        let video_tags: Vec<bool> = (0..words.len())
            .map(|i| {
                let next = bare.get(i + 1).map_or("", String::as_str);
                let program = matches!(bare[i].as_str(), "blu-ray" | "bluray")
                    && NOT_DISCS.contains(&next)
                    && years[..i].iter().all(Option::is_none);
                let tag = |word: &str| VIDEO_TAGS.contains(&word) || resolution(word);
                !program
                    && (tag(&bare[i])
                        || tag(first(i))
                        // `(XviD/MP3)`.
                        || (bare[i].contains(['/', '|']) && bare[i].split(['/', '|']).any(tag)))
            })
            .collect();
        let video_tag = |i: usize| video_tags[i];
        let tags: Vec<bool> = (0..words.len())
            .map(|i| video_tags[i] || TAGS.contains(&first(i)))
            .collect();
        let tag = |i: usize| tags[i];
        let mark = if film == Some(true) {
            Mark::default()
        } else {
            Mark::find(&words, &bare, tag, |i| year_at(i).is_some())
        };
        // The first word always belongs to the title.
        let marked = (!mark.at.is_empty()).then_some(mark.at.start);
        let end = (1..words.len())
            .find(|&i| Some(i) == marked || tag(i))
            .unwrap_or(words.len());
        let named = |word: &String| {
            word.split(|c: char| !c.is_alphanumeric())
                .any(|part| NOT_VIDEO.contains(&part))
        };
        video |=
            !other && ((end..words.len()).any(video_tag) || (mark.sure && !bare.iter().any(named)));
        // The last one before the tags: `2012 2009 1080p`, `Blade Runner 2049 2017`.
        // A day's title goes on to the day: `Кубок 2023-24. Зенит - Ростов [19.05.2024]`.
        let before = (1..end)
            .rev()
            .find_map(|i| Some((i, year_at(i)?)))
            .filter(|&(i, _)| {
                let opens = |i: usize| words[i].starts_with(['(', '[']);
                !mark.dated()
                    || opens(i)
                    || i + 1 == end
                    || opens(i + 1)
                    || !(i + 1..end).any(|i| bare[i].contains(char::is_alphabetic))
            });
        let year = before
            .map(|(_, year)| year)
            .or_else(|| (end.max(1)..words.len()).find_map(year_at));
        // What comes after the year or the date, up to the tags.
        let event = match before {
            Some((i, _)) if mark.at.is_empty() => event(&words[i..end], &bare[i..end]),
            _ if mark.dated() => {
                let from = mark.at.end - 1;
                let to = (from + 1..words.len()).find(|&i| tag(i));
                let to = to.unwrap_or(words.len());
                event(&words[from..to], &bare[from..to])
            }
            _ => String::new(),
        };
        let mut end = before.map_or(end, |(i, _)| i);
        if before.is_none() && marked.is_none() {
            let edition = (1..end).find(|&i| EDITIONS.contains(&bare[i].as_str()));
            end = edition.unwrap_or(end);
        }
        let bracket = (1..end).find(|&i| words[i].starts_with(['(', '[']));
        let clean = |words: &[&str]| {
            words
                .join(" ")
                .split(" / ")
                .map(|title| {
                    title.trim_matches(|c: char| c.is_whitespace() || "-–—/|,:".contains(c))
                })
                .filter(|title| !title.is_empty())
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        let titles = clean(&words[..bracket.unwrap_or(end)]);
        // `The Office (US) S01`, but not `Синтел (Колин Леви) [2010]`.
        let whole = words[..end].join(" ");
        let own = bracket.is_some()
            && whole.is_ascii()
            && !whole.contains(['[', '/'])
            && whole.matches('(').count() == whole.matches(')').count()
            && !words
                .get(end)
                .is_some_and(|word| word.starts_with(['(', '[']));
        let mut shown = if own {
            clean(&words[..end])
        } else {
            titles.clone()
        };
        // `Че (Часть 1) / Che (Part One) [2008]`.
        if let (false, Some(bracket), Some(title)) = (own, bracket, shown.first_mut())
            && let Some((text, _)) = (bracket..end)
                .take_while(|&i| words[i] != "/")
                .filter(|&i| words[i].starts_with(['(', '[']))
                .find_map(|i| part(&words, &bare, i))
        {
            title.push_str(&text);
        }
        let spelled = if mark.in_words() {
            let spelled = words[mark.at.clone()]
                .join(" ")
                .replace(['(', ')', '[', ']'], "");
            let spelled = spelled.trim_matches(|c: char| !c.is_alphanumeric());
            // `Сезон охоты 2 / Open Season 2 (2008)`.
            let same = words[..mark.at.start].contains(&"/")
                && titles
                    .first()
                    .is_some_and(|title| title.rsplit(' ').next() == spelled.rsplit(' ').next());
            if same {
                String::new()
            } else {
                spelled.to_owned()
            }
        } else {
            String::new()
        };
        Self {
            titles,
            shown: shown.into_iter().next(),
            year,
            series: marked.is_some(),
            mark: if mark.in_words() && spelled.is_empty() {
                String::new()
            } else {
                mark.text()
            },
            spelled,
            event,
            dated: before.is_some(),
            video,
        }
    }

    /// The title for people: with the year for a film, the season and episode
    /// for a series.
    fn title(&self, film: Option<bool>) -> Option<String> {
        let title = self.shown.as_ref()?;
        let year = self.year.map(|year| format!(" ({year})"));
        // `Some Show (2024) 2024-05-13`.
        let year = year.filter(|year| !self.mark.starts_with(&year[2..6]));
        let year = year.unwrap_or_default();
        let shown = match (self.mark.as_str(), self.spelled.as_str()) {
            ("", _) if film == Some(false) && !self.dated => title.clone(),
            ("", _) => format!("{title}{year}"),
            // `Open Season 2 (2008)` may be a film, `Some Show (2005) S01` is not.
            (_, "") if self.dated => format!("{title}{year} {}", self.mark),
            (mark, "") => format!("{title} {mark}"),
            (_, spelled) if self.dated => format!("{title}{year} {spelled}"),
            (_, spelled) if film == Some(false) => format!("{title} {spelled}"),
            (_, spelled) => format!("{title} {spelled}{year}"),
        };
        Some(shown + &self.event)
    }
}

/// Which of a year's or a day's events it is, from the words after the date:
/// ` Semi Final 1`, ` Round06 Miami Race`, ` Thunder vs Mavericks`, ` Part 2`.
/// The first word is the date's.
fn event(words: &[&str], bare: &[String]) -> String {
    // `[2010, США, BDRip]`.
    if words[0].starts_with(['(', '[']) && !words[0].contains([')', ']']) {
        return String::new();
    }
    let end = (1..words.len()).find(|&i| words[i].starts_with(['(', '[']));
    let end = end.unwrap_or(words.len());
    let counts = |i: usize| {
        let word = bare[i].as_str();
        let name = word.trim_end_matches(|c: char| c.is_ascii_digit());
        let count = word.len() - name.len();
        // Not `ДБ, 5 x АП`, `РУ, 2 серии`, which count.
        let alone = || {
            let next = bare.get(i + 1).map_or("", String::as_str);
            !bare[i - 1].is_empty()
                && bare[i - 1].chars().all(char::is_alphabetic)
                && !matches!(next, "x" | "х")
                && kind(next).is_none()
        };
        (1..=2).contains(&count) && (EVENTS.contains(&name) || (name.is_empty() && alone()))
    };
    // `Arsenal v Spurs`, `Celtics @ Cavaliers`.
    let between = |i: usize| i > 1 && i + 1 < end && matches!(words[i], "v" | "at" | "@");
    if !(1..end).any(|i| SESSIONS.contains(&bare[i].as_str()) || between(i) || counts(i)) {
        // `(1962) (Disc 1)`.
        let part = (end < words.len())
            .then(|| part(words, bare, end))
            .flatten();
        return part.map_or_else(String::new, |(text, _)| text);
    }
    let text = words[1..end].join(" ");
    let text = text.trim_matches(|c: char| c.is_whitespace() || "-–—/|,:.".contains(c));
    format!(" {text}")
}

/// ` Part 2` for `Part 2`, `(Part 2)`, `Part2` or `Vol.2`, ` часть 1` for
/// `1 часть`, and the word after it.
fn part(words: &[&str], bare: &[String], i: usize) -> Option<(String, usize)> {
    let word = bare[i].as_str();
    let next = || bare.get(i + 1).map(String::as_str);
    if let Some((number, _)) = span(word, 2)
        && next() == Some("часть")
    {
        return Some((format!(" часть {number}"), i + 2));
    }
    let name = word.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    if !PARTS.contains(&name) {
        return None;
    }
    let (number, end) = match word[name.len()..].trim_start_matches('.') {
        "" => (next()?, i + 2),
        number => (number, i + 1),
    };
    let (number, _) = span(number, 2)?;
    let spelled = words[i].trim_start_matches(|c: char| !c.is_alphanumeric());
    let spelled: String = spelled.chars().take(name.chars().count()).collect();
    Some((format!(" {spelled} {number}"), end))
}

/// The name without a leading `[Group]`; `Show [05]` for `[Group][Show][05]`.
fn ungrouped(name: &str) -> Cow<'_, str> {
    // `www.site.org - Some.Show.S01E02`.
    let mut name = match name.split_once(" - ") {
        Some((site, rest)) if site.starts_with("www.") && !site.trim().contains(' ') => rest.trim(),
        _ => name,
    };
    while let Some((group, rest)) = name.strip_prefix('[').and_then(|name| name.split_once(']'))
        && !rest.trim().is_empty()
        // A film.
        && !group.eq_ignore_ascii_case("rec")
    {
        name = rest.trim_start_matches(|c: char| c.is_whitespace() || ".-_".contains(c));
        if name.starts_with('[')
            && outside(name).trim().is_empty()
            && let Some((title, tags)) = name[1..].split_once(']')
        {
            // `[Show][1080p]` has no group.
            let named = !tags.trim().is_empty() && title.chars().any(char::is_alphabetic);
            return Cow::Owned(if named && !resolution(title) {
                format!("{title} {tags}")
            } else {
                format!("{group} {name}")
            });
        }
    }
    Cow::Borrowed(name)
}

/// The name without what is in square brackets.
fn outside(name: &str) -> String {
    let mut depth = 0_usize;
    name.chars()
        .filter(|c| {
            depth += usize::from(*c == '[');
            let out = depth == 0;
            depth = depth.saturating_sub(usize::from(*c == ']'));
            out
        })
        .collect()
}

/// The name with spaces between its words.
fn split(name: Cow<'_, str>) -> String {
    // Dots separate words only in a name without spaces (not `Dr. No`), or in a
    // word that is such a name: `Some.Show.S01E01.1080p Some Studio`.
    let spaced = outside(&name).trim().contains(' ');
    let mut words = String::with_capacity(name.len() + 8);
    for word in name.split(' ') {
        let bytes = word.as_bytes();
        let digit = |i: usize| bytes.get(i).is_some_and(u8::is_ascii_digit);
        let edge = |i: usize| bytes.get(i).is_none_or(|b| *b == b'.');
        // `M3GAN.2.0.2025`.
        let version =
            |i: usize| i > 1 && digit(i - 1) && edge(i - 2) && digit(i + 1) && edge(i + 2);
        let dotted = !spaced || dotted(word);
        for (i, c) in word.char_indices() {
            match c {
                '_' => words.push(' '),
                '.' if dotted && !version(i) => words.push(' '),
                '[' => words.push_str(" ["),
                ']' => words.push_str("] "),
                _ => words.push(c),
            }
        }
        words.push(' ');
    }
    words
}

/// Whether a word is a release's name: `Some.Show.S01E01.1080p`. Not `13.05.2020`.
fn dotted(word: &str) -> bool {
    word.matches('.').count() >= 2
        && word.contains(char::is_alphabetic)
        && !word.split('.').next().is_some_and(digits)
        && word.split('.').any(|part| {
            let part = part.to_lowercase();
            VIDEO_TAGS.contains(&part.as_str())
                || resolution(&part)
                || (part.len() == 4 && digits(&part) && part.starts_with(['1', '2']))
                || compact(&part).is_some_and(|(season, _)| season.is_some())
        })
}

/// The first and the last of some seasons or episodes.
type Span = (u16, u16);

/// Which part of a series the torrent holds.
#[derive(Debug, Default)]
struct Mark {
    season: Option<Span>,
    episode: Option<Span>,
    /// `Part 2` of a season, or a daily show's date.
    more: String,
    /// The words that say so.
    at: std::ops::Range<usize>,
    /// The season is in English words, as in a film's title: `Season 2`.
    words: bool,
    /// Only a video is marked so (not `Volvo S60`, `Season 5`).
    sure: bool,
}

impl Mark {
    fn find(
        words: &[&str],
        bare: &[String],
        tag: impl Fn(usize) -> bool,
        year: impl Fn(usize) -> bool,
    ) -> Self {
        let mut mark = Self::default();
        let word = |i: usize| bare.get(i).map_or("", String::as_str);
        // Nothing else of the title comes from word `i` on.
        let over = |i: usize| i >= words.len() || words[i].starts_with(['(', '[']) || tag(i);
        // Between two seasons or episodes.
        let joins = |i: usize| {
            words
                .get(i)
                .is_some_and(|word| matches!(*word, "-" | "–" | "&" | "~" | "+"))
                || matches!(word(i), "and" | "to" | "по" | "и")
        };
        // A date after the tags is the upload's.
        let mut tagged = false;
        let mut i = 1;
        while i < words.len() {
            tagged |= tag(i);
            let (mut from, mut to) = (i, i + 1);
            let next_to = !mark.at.is_empty() && (mark.at.end..i).all(joins);
            // `S1 E2`.
            let short = || {
                let episode = word(i).strip_prefix('e').filter(|_| next_to)?;
                let (episode, rest) = run(episode, &["e"], 4)?;
                rest.is_empty().then_some((None, Some(episode)))
            };
            // `[ТВ-2]` is a second season, but `[2020, ТВ-3]` a channel, as `[ТВ-3]` may be.
            let anime = || {
                let season = word(i)
                    .strip_prefix("тв-")
                    .or(word(i).strip_prefix("tv-"))?;
                let opens = words[i].starts_with(['(', '[']) && !tagged && !(1..i).any(&year);
                let season = span(season, 1).filter(|(season, _)| {
                    (opens && (*season != 3 || words.contains(&"/")))
                        || (next_to && mark.season.is_some())
                })?;
                Some((Some(season), None))
            };
            if let Some((season, episode)) = compact(word(i)).or_else(short).or_else(anime) {
                match (season, episode) {
                    (Some(season), Some(_)) if mark.episode.is_none() => {
                        (mark.season, mark.episode) = (Some(season), episode);
                        mark.words = false;
                        mark.sure |= !word(i).contains('x') || word(i).contains('-');
                    }
                    (None, Some(_)) if mark.episode.is_none() => {
                        mark.episode = episode;
                        mark.sure |= next_to && mark.season.is_some();
                    }
                    // `S01E01 - S01E10`, `S01E01 - E10`, but `S02E05 (E30)`.
                    (_, Some((_, last)))
                        if next_to
                            && (season == mark.season || (season.is_none() && mark.at.end < i)) =>
                    {
                        mark.episode = mark.episode.map(|(first, old)| (first, old.max(last)));
                    }
                    (Some(season), None) if mark.season.is_none() => {
                        mark.season = Some(season);
                        mark.sure |= word(i).starts_with("s0");
                    }
                    // `S01 S02 S03`, `S01 - S05`.
                    (Some((_, last)), None) if next_to && mark.episode.is_none() => {
                        mark.season = mark.season.map(|(first, old)| (first, old.max(last)));
                    }
                    _ => {
                        i += 1;
                        continue;
                    }
                }
            } else if let Some((episodes, russian)) = kind(word(i)) {
                let most = if episodes { 4 } else { 2 };
                let known = if episodes { mark.episode } else { mark.season };
                let used = mark.at.contains(&(i - 1));
                let opens = |i: usize| {
                    words
                        .get(i)
                        .is_some_and(|word| word.starts_with(['(', '[']))
                };
                // Not `Дом 2 (выпуск 50)`, `Дом 2: Выпуск 50`, `(2020) Выпуск 5`.
                let apart = opens(i) || year(i - 1) || words[i - 1].ends_with(['.', ':', ',']);
                let mut back = i - 1;
                let before = span(word(i - 1), most).filter(|_| !used && !apart);
                let before = before.map(|(mut from, to)| {
                    // `1 - 5 серии`, `1, 2, 3 сезоны`.
                    while several(word(i)) && back > 1 {
                        let next = back - 1 - usize::from(back > 2 && joins(back - 1));
                        let joined = next + 1 < back || words[next].ends_with(',');
                        let Some((start, _)) = span(word(next), most)
                            .filter(|(start, _)| joined && next > 0 && *start < from)
                            .filter(|_| !mark.at.contains(&next))
                        else {
                            break;
                        };
                        (from, back) = (start, next);
                    }
                    (from, to)
                });
                // The number at `i` belongs to the word after it: `5 серия`, but not `5 серия 3`.
                let taken = |i: usize| {
                    // `2 сезон 5, 6 серии`, but `Сезон 1, 5 серия`.
                    let list = before.is_some() && words[i].ends_with(',');
                    let i = match () {
                        () if joins(i + 1) && span(word(i + 2), 4).is_some() => i + 3,
                        () if list && span(word(i + 1), 4).is_some() => i + 2,
                        () => i + 1,
                    };
                    (kind(word(i)).is_some() || word(i) == "часть")
                        && (span(word(i + 1), 4).is_none() || year(i + 1) || opens(i + 1))
                };
                // Not `Мёртвый сезон (2 серии)`, `5 серия 2013`.
                let after = span(word(i + 1), most).filter(|_| {
                    let closed = words[i + 1].ends_with([')', ']']);
                    let number = year(i + 1) || matches!(word(i + 1), "720" | "1080" | "2160");
                    !(opens(i + 1) && (before.is_some() || !closed))
                        && !(episodes && number && (before.is_some() || opens(i + 1)))
                        && !(russian && taken(i + 1))
                });
                // `2 сезон, 5`, `2 сезон 5 из 20`, `5 серия 16 января`, but `Зона 51 Сезон 2`,
                // `Дом 2 Выпуск 50`.
                let last = (over(i + 2) || year(i + 2)) && !words[i].ends_with(':');
                let ended = words[i].ends_with([')', ']', ','])
                    || if episodes {
                        !last || before.is_some_and(|(from, to)| from < to)
                    } else {
                        matches!(word(i + 2), "из" | "of")
                    };
                let first = before.is_some() && (after.is_none() || (russian && ended));
                // `5 серия 2 сезона Некий сериал`: the title is not in front.
                if first && i == 1 {
                    return Self::default();
                }
                // How many: `120 серий`, `2 серии из 2`, `3 сезона`, but `5 серия 2 сезона`.
                let count = match word(i) {
                    "серий" | "эпизодов" | "выпусков" => true,
                    "сезона" => first && mark.episode.is_none(),
                    _ => first && several(word(i)),
                };
                let film = !russian || (word(i).starts_with("эпизод") && !first);
                // `Star Wars Episode 4 A New Hope` is a film.
                let next = match first {
                    true => i + 1,
                    false if several(word(i)) && joins(i + 2) => i + 4,
                    false => i + 2,
                };
                let not = |(from, to): Span| {
                    known.is_some()
                        || (count && from == to)
                        || (episodes
                            && film
                            && mark.season.is_none()
                            && (word(i) == "эпизоды" || !over(next)))
                };
                let Some(found) = (if first { before } else { after }).filter(|found| !not(*found))
                else {
                    i += 1;
                    continue;
                };
                let (mut found, from) = (found, if first { back } else { i });
                to = if first { i + 1 } else { i + 2 };
                // `Season 1 & 2`, `Seasons 1 - 5`, but `Season 2 - 05`.
                if joins(to)
                    && (words[to] != "-" || several(word(i)))
                    && let Some((_, last)) =
                        span(word(to + 1), most).filter(|(_, last)| *last > found.1)
                    && kind(word(to + 2)).is_none()
                {
                    found.1 = last;
                    to += 2;
                }
                // `Seasons 1, 2, 3`, but `Сезон 1, 5 серия`.
                while !first
                    && words[to - 1].ends_with(',')
                    && kind(word(to + 1)).is_none()
                    && let Some((_, last)) =
                        span(word(to), most).filter(|(_, last)| *last > found.1)
                {
                    found.1 = last;
                    to += 1;
                }
                if episodes {
                    mark.episode = Some(found);
                } else {
                    mark.season = Some(found);
                    mark.words = !russian;
                }
                mark.sure |= russian && !word(i).starts_with("выпуск");
                mark.take(from, to);
                i = to;
                continue;
            } else if mark.episode.is_none()
                && !year(i)
                && let Some((episode, end)) = unnamed(words, bare, i, over, mark.follows(words, i))
            {
                mark.episode = Some(episode);
                to = end;
            } else if mark.at.is_empty()
                && !tagged
                && let Some((date, end)) = date(bare, i)
            {
                mark.more = date;
                to = end;
                // `Эфир от 13.05.2020`.
                if from > 1 && word(from - 1) == "от" {
                    from -= 1;
                    from -= usize::from(from > 1 && matches!(word(from - 1), "эфир" | "выпуск"));
                }
            } else if next_to
                && mark.episode.is_none()
                && mark.more.is_empty()
                && let Some((part, end)) = part(words, bare, i)
            {
                mark.more = part;
                to = end;
            } else {
                i += 1;
                continue;
            }
            mark.take(from, to);
            i = to;
        }
        mark
    }

    fn take(&mut self, from: usize, to: usize) {
        self.at = if self.at.is_empty() {
            from..to
        } else {
            self.at.start..to
        };
    }

    /// Nothing but a dash stands between the season and word `i`.
    fn follows(&self, words: &[&str], i: usize) -> bool {
        self.season.is_some() && self.at.end + usize::from(words[i - 1] == "-") == i
    }

    /// Only a date.
    fn dated(&self) -> bool {
        !self.more.is_empty() && self.season.is_none() && self.episode.is_none()
    }

    /// Only `Season 2`, as the name spells it.
    fn in_words(&self) -> bool {
        self.words && self.episode.is_none()
    }

    /// `S02`, `S01-S03`, `S01E02`, `S01E01-E08`, `E05`, `S04 Part 1`, `2024-05-13`.
    fn text(&self) -> String {
        // `2024 05 13 S32E20`.
        let more = if self.dated() || self.more.starts_with(' ') {
            self.more.as_str()
        } else {
            ""
        };
        let part = |letter: char, span: Option<Span>| match span {
            Some((first, last)) if last > first => format!("{letter}{first:02}-{letter}{last:02}"),
            Some((first, _)) => format!("{letter}{first:02}"),
            None => String::new(),
        };
        part('S', self.season) + &part('E', self.episode) + more
    }
}

/// Whether the word counts episodes (else seasons), and whether it is Russian.
fn kind(word: &str) -> Option<(bool, bool)> {
    Some(match word {
        "season" | "seasons" => (false, false),
        "episode" | "episodes" | "ep" => (true, false),
        "сезон" | "сезоны" | "сезона" => (false, true),
        "серия" | "серии" | "серий" | "эпизод" | "эпизоды" | "эпизода" | "эпизодов" | "выпуск"
        | "выпуски" | "выпуска" | "выпусков" => (true, true),
        _ => return None,
    })
}

/// Whether the word is for more than one: `3 серии` is how many, `1-3 серии` which.
fn several(word: &str) -> bool {
    matches!(
        word,
        "seasons"
            | "episodes"
            | "сезоны"
            | "серии"
            | "эпизоды"
            | "эпизода"
            | "выпуски"
            | "выпуска"
    )
}

/// An episode without a word or letter: `Title - 01`, `Title - 01 ~ 12`,
/// `Title [05]`, `Title (01-28)`, `Title [01-08 из 10]`. Not `Bond - 007 - Goldfinger`.
fn unnamed(
    words: &[&str],
    bare: &[String],
    i: usize,
    over: impl Fn(usize) -> bool,
    after_season: bool,
) -> Option<(Span, usize)> {
    let number = bare[i]
        .split_once('v')
        .map_or(bare[i].as_str(), |(number, _)| number);
    let count = number.bytes().take_while(u8::is_ascii_digit).count();
    let of = matches!(bare.get(i + 1).map(String::as_str), Some("из" | "of"));
    let dash = words[i - 1] == "-";
    let found = span(number, if dash { 3 } else { 4 }).filter(|(first, _)| {
        (count >= 2 || of) && (dash || !matches!(first, 720 | 1080 | 1440 | 2160))
    })?;
    let word = words[i];
    if dash {
        let ended =
            words.get(i + 1) == Some(&"-") || bare.get(i + 1).is_some_and(|word| word == "end");
        let last = (bare.get(i + 1).is_some_and(String::is_empty) && over(i + 3))
            .then(|| span(bare.get(i + 2)?, 3))
            .flatten();
        return match last {
            Some((_, last)) if last > found.0 => Some(((found.0, last), i + 3)),
            // `S2 - 05 - The Title`, `S2 - 12 END`.
            _ => (over(i + 1) || (after_season && ended)).then_some((found, i + 1)),
        };
    }
    let range = found.0 < found.1;
    // `[25 из 25]` is all of them.
    if of && !range && bare.get(i + 2).and_then(|all| span(all, 4)) == Some(found) {
        return None;
    }
    let (square, round) = (word.starts_with('['), word.starts_with('('));
    ((square && word.ends_with(']'))
        || (round && range)
        || ((square || round || after_season) && of))
        .then_some((found, i + 1))
}

/// `2024-05-13` for `2024 05 13`, `2024.05.13` or `13.05.2024`, and the word after it.
fn date(bare: &[String], i: usize) -> Option<(String, usize)> {
    let mut parts: Vec<&str> = bare[i].split(['-', '.']).collect();
    let mut end = i + 1;
    if parts.len() == 1 {
        parts.extend([bare.get(i + 1)?.as_str(), bare.get(i + 2)?.as_str()]);
        end = i + 3;
    } else if parts.last().is_some_and(|year| year.len() == 4) {
        parts.reverse();
    }
    let [year, month, day] = parts[..] else {
        return None;
    };
    let within = |text: &str, most: u8| {
        text.len() == 2 && digits(text) && (1..=most).contains(&text.parse().unwrap_or(0))
    };
    (year.len() == 4
        && digits(year)
        && year.starts_with(['1', '2'])
        && within(month, 12)
        && within(day, 31))
    .then(|| (format!("{year}-{month}-{day}"), end))
}

/// The number `text` starts with, of at most `most` digits, and the rest.
fn number(text: &str, most: usize) -> Option<(u16, &str)> {
    let count = text.bytes().take_while(u8::is_ascii_digit).count();
    (1..=most)
        .contains(&count)
        .then(|| Some((text[..count].parse().ok()?, &text[count..])))?
}

/// `2`, `1-8`, `1-й`, `2nd`.
fn span(word: &str, most: usize) -> Option<Span> {
    let (first, rest) = number(word, most)?;
    match rest {
        "" | "-й" | "-я" | "й" | "я" | "st" | "nd" | "rd" | "th" => Some((first, first)),
        _ => {
            let (last, rest) = number(rest.strip_prefix(['-', '–'])?, most)?;
            (rest.is_empty() && last >= first).then_some((first, last))
        }
    }
}

/// `01`, `01-05`, `01+05`, `01-e05`, `01e02` with `e` in `letters`, and the rest.
fn run<'a>(text: &'a str, letters: &[&str], most: usize) -> Option<(Span, &'a str)> {
    let (first, mut rest) = number(text, most)?;
    let mut last = first;
    loop {
        let after = rest.strip_prefix(['-', '–', '+']).unwrap_or(rest);
        let after = letters
            .iter()
            .find_map(|letter| after.strip_prefix(letter))
            .unwrap_or(after);
        match number(after, most).filter(|_| after.len() < rest.len()) {
            // Not `S01E05-1080p`.
            Some((next, end)) if next >= last && !end.starts_with(['p', 'i']) => {
                (last, rest) = (next, end);
            }
            _ => return Some(((first, last), rest)),
        }
    }
}

/// The season and the episodes in one word: `s01`, `s01-s03`, `s01e02`,
/// `s01e01-e08`, `1x02`, `06x01-05`, `e05`, `ep05`.
fn compact(word: &str) -> Option<(Option<Span>, Option<Span>)> {
    let ends = |rest: &str| {
        rest.chars()
            .next()
            .is_none_or(|c| c == 'v' || !c.is_alphanumeric())
    };
    if let Some(rest) = word.strip_prefix('s') {
        let (season, rest) = run(rest, &["s"], 2)?;
        let episodes = rest.trim_start_matches(['-', '.']);
        let episodes = episodes.strip_prefix("ep").or(episodes.strip_prefix('e'));
        return match episodes.and_then(|text| {
            // `S01E01-S01E10`.
            run(text, &[&word[..word.len() - text.len()], "ep", "e"], 4)
        }) {
            Some((episode, rest)) if ends(rest) => Some((Some(season), Some(episode))),
            _ => ends(rest).then_some((Some(season), None)),
        };
    }
    if let Some((season, episodes)) = word.split_once('x') {
        let (first, rest) = number(season, 2)?;
        let two = episodes.bytes().take_while(u8::is_ascii_digit).count() >= 2;
        let (episode, end) = run(episodes, &[&word[..=season.len()]], 3).filter(|_| two)?;
        return (rest.is_empty() && ends(end)).then_some((Some((first, first)), Some(episode)));
    }
    let rest = word.strip_prefix("ep").or_else(|| {
        let rest = word.strip_prefix('e')?;
        rest.as_bytes().get(1)?.is_ascii_digit().then_some(rest)
    })?;
    let (episode, rest) = run(rest, &["ep", "e"], 4)?;
    ends(rest).then_some((None, Some(episode)))
}

fn digits(word: &str) -> bool {
    !word.is_empty() && word.bytes().all(|b| b.is_ascii_digit())
}

/// `1080p`, `576i`. Not `BMW 530i`, `Cessna 172P`.
fn resolution(word: &str) -> bool {
    word.strip_suffix('p').is_some_and(|lines| {
        (3..=4).contains(&lines.len())
            && digits(lines)
            && lines.parse().is_ok_and(|n: u16| n >= 240)
    }) || matches!(word, "480i" | "576i" | "1080i")
}

/// A shown or typed title without what [`display_title`] puts at its end:
/// `Sintel (2010)`, `Some Show (2005) S01`. The year and the season come apart.
#[cfg(feature = "web-ui")]
pub(crate) fn plain(title: &str) -> (&str, Option<u16>, &str) {
    let title = title.trim();
    match title.rsplit_once(' ') {
        Some((rest, mark))
            if compact(&mark.to_lowercase()).is_some() || date(&[mark.to_owned()], 0).is_some() =>
        {
            let (title, year) = without_year(rest);
            (title, year, mark)
        }
        _ => {
            let (title, year) = without_year(title);
            (title, year, "")
        }
    }
}

#[cfg(feature = "web-ui")]
fn without_year(title: &str) -> (&str, Option<u16>) {
    let title = title.trim();
    let year = title
        .strip_suffix([')', ']'])
        .and_then(|rest| rest.rsplit_once(['(', '[']))
        .and_then(|(rest, year)| {
            let digits = year.len() == 4 && year.bytes().all(|b| b.is_ascii_digit());
            Some((rest.trim_end(), digits.then(|| year.parse().ok())??))
        });
    match year {
        Some((rest, year)) if !rest.is_empty() => (rest, Some(year)),
        _ => (title, None),
    }
}

/// This year, near enough: a year in a name may be the next one's.
pub(crate) fn this_year() -> u16 {
    let days = crate::auth::unix_seconds().unwrap_or_default() / 86_400;
    u16::try_from(1970 + days * 400 / 146_097).unwrap_or(u16::MAX - 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The first two are what NUM 1.0.156 sends.
    #[test]
    fn a_title_from_num_is_read_as_a_name() {
        use TorrentCategory::{Movie, None, Other, Series};
        for (title, category, saved) in [
            (
                "[NUM] Колотун и волшебное королевство (2026) WEBRip 1080p",
                Movie,
                "Колотун и волшебное королевство (2026)",
            ),
            (
                "[NUM] Лиля (1 сезон: 1-3 серии из 9) / 2026 / РУ / WEB-DLRip (AVC)",
                Series,
                "Лиля S01E01-E03",
            ),
            (
                "[NUM] Синтел / Sintel / 2010 / ДБ / BDRip (1080p)",
                Movie,
                "Синтел (2010)",
            ),
            ("[NUM] Sintel.2010.1080p.mkv", None, "Sintel (2010)"),
            ("[NUM] Sintel", Movie, "Sintel"),
            ("[NUM] 2010 1080p", Other, "2010 1080p"),
            // Any other title is the sender's to choose.
            ("Sintel (2010) 1080p", Movie, "Sintel (2010) 1080p"),
            (
                "[Group] Sintel (2010) 1080p",
                Movie,
                "[Group] Sintel (2010) 1080p",
            ),
            ("[NUM]", Movie, "[NUM]"),
        ] {
            assert_eq!(sent_title(title, category), saved);
        }
    }

    fn release(name: &str) -> (Vec<String>, Option<u16>, bool) {
        let release = Release::parse(name, None, 2026);
        (release.titles, release.year, release.series)
    }

    #[test]
    fn release_names_give_title_year_and_kind() {
        for (name, titles, year, series) in [
            (
                "Sintel.2010.1080p.BluRay.x264-GRP.mkv",
                &["Sintel"][..],
                Some(2010),
                false,
            ),
            ("Sintel (2010) [1080p]", &["Sintel"], Some(2010), false),
            ("Sintel", &["Sintel"], None, false),
            ("Sintel.mk3d", &["Sintel"], None, false),
            (
                "Big_Buck_Bunny_1080p.mp4.torrent",
                &["Big Buck Bunny"],
                None,
                false,
            ),
            // Numbers in titles.
            (
                "Blade.Runner.2049.2017.2160p.UHD.mkv",
                &["Blade Runner 2049"],
                Some(2017),
                false,
            ),
            (
                "Blade Runner 2049 1080p",
                &["Blade Runner 2049"],
                None,
                false,
            ),
            ("2012.2009.BDRip.avi", &["2012"], Some(2009), false),
            ("1917 (2019)", &["1917"], Some(2019), false),
            // Words that are tags elsewhere.
            (
                "Charlottes.Web.2006.DVDRip",
                &["Charlottes Web"],
                Some(2006),
                false,
            ),
            (
                "Open.Season.2006.1080p",
                &["Open Season"],
                Some(2006),
                false,
            ),
            ("Dr. No 1962 720p", &["Dr. No"], Some(1962), false),
            // Series.
            (
                "Some.Show.S01E02.1080p.WEB-DL.mkv",
                &["Some Show"],
                None,
                true,
            ),
            (
                "Some Show S01-S03 (2008-2011)",
                &["Some Show"],
                Some(2008),
                true,
            ),
            ("Some Show 1x02", &["Some Show"], None, true),
            ("Some Show Season 2 1080p", &["Some Show"], None, true),
            (
                "[Group] Some Anime - 01 [1080p].mkv",
                &["Some Anime"],
                None,
                true,
            ),
            // Russian trackers.
            (
                "Синтел / Sintel (Колин Леви / Colin Levy) [2010, Нидерланды, BDRip]",
                &["Синтел", "Sintel"],
                Some(2010),
                false,
            ),
            (
                "Некий сериал / Some Show / Сезон: 5 / Серии: 1-8 из 16 [2012, США, HDRip]",
                &["Некий сериал", "Some Show"],
                Some(2012),
                true,
            ),
            ("Некий сериал 2 сезон", &["Некий сериал"], None, true),
            ("", &[], None, false),
        ] {
            let expected = (titles.iter().map(|&t| t.to_owned()).collect(), year, series);
            assert_eq!(release(name), expected, "{name}");
        }
    }

    #[test]
    fn the_year_is_near_enough() {
        assert!((2026..2100).contains(&this_year()), "{}", this_year());
    }

    #[cfg(feature = "web-ui")]
    #[test]
    fn typed_titles_lose_their_year_and_season() {
        for (title, plain_title, year, mark) in [
            ("Sintel (2010)", "Sintel", Some(2010), ""),
            ("Some Show S01E02", "Some Show", None, "S01E02"),
            ("Some Show (2005) S01", "Some Show", Some(2005), "S01"),
            ("Some Show 2024-05-13", "Some Show", None, "2024-05-13"),
            ("Open Season 2", "Open Season 2", None, ""),
            ("(2010)", "(2010)", None, ""),
            ("Film (Cut)", "Film (Cut)", None, ""),
            ("S01", "S01", None, ""),
        ] {
            assert_eq!(plain(title), (plain_title, year, mark), "{title}");
        }
    }

    #[test]
    fn titles_are_shown_clean() {
        use TorrentCategory::{Movie, Music, None as Unset, Other, Series};
        for (category, name, title) in [
            (
                Unset,
                "Sintel.2010.1080p.BluRay.x264-GRP.mkv",
                "Sintel (2010)",
            ),
            (Unset, "Sintel (2010) [1080p]", "Sintel (2010)"),
            (Unset, "Big_Buck_Bunny_1080p.mp4", "Big Buck Bunny"),
            (
                Unset,
                "Blade.Runner.2049.2017.2160p.UHD.mkv",
                "Blade Runner 2049 (2017)",
            ),
            (Movie, "Sintel_2010", "Sintel (2010)"),
            (
                Unset,
                "Синтел / Sintel (Колин Леви / Colin Levy) [2010, Нидерланды, BDRip]",
                "Синтел (2010)",
            ),
            (
                Unset,
                "Синтел / Sintel / 2010 / ДБ / BDRip (1080p)",
                "Синтел (2010)",
            ),
            // Series keep what tells their torrents apart.
            (
                Unset,
                "Some.Show.S01E02.1080p.WEB-DL.mkv",
                "Some Show S01E02",
            ),
            (Unset, "Some.Show.s02.2019.1080p.WEB-DL", "Some Show S02"),
            (Unset, "Some Show S01-S03 (2008-2011)", "Some Show S01-S03"),
            (Unset, "Some.Show.2005.S01.720p", "Some Show (2005) S01"),
            (Series, "Some Show 1x02", "Some Show S01E02"),
            (Unset, "Some Show Season 2 1080p", "Some Show Season 2"),
            (
                Unset,
                "Some.Show.Season.2.Episode.5.720p",
                "Some Show S02E05",
            ),
            (
                Unset,
                "[Group] Some Anime - 01 [1080p].mkv",
                "Some Anime E01",
            ),
            (
                Unset,
                "[Group] Some Anime S2 - 05 [1080p].mkv",
                "Some Anime S02E05",
            ),
            (
                Unset,
                "Некий сериал / Some Show / Сезон: 5 / Серии: 1-8 из 16 [2012, США, HDRip]",
                "Некий сериал S05E01-E08",
            ),
            (
                Unset,
                "Некий сериал (1 сезон: 1-8 серии из 8) / Some Show / 2012 / WEB-DL (1080p)",
                "Некий сериал S01E01-E08",
            ),
            (Unset, "Некий сериал 2 сезон 5 серия", "Некий сериал S02E05"),
            (Unset, "Некий сериал Сезон 2 Серия 5", "Некий сериал S02E05"),
            // A film whose title has the word.
            (
                Movie,
                "Open.Season.2.2008.1080p.BluRay",
                "Open Season 2 (2008)",
            ),
            (
                Unset,
                "Open.Season.2.2008.1080p.BluRay",
                "Open Season 2 (2008)",
            ),
            // Not a video's name, or said not to be one.
            (
                Unset,
                "Artist - Album (2001) [FLAC]",
                "Artist - Album (2001) [FLAC]",
            ),
            (
                Unset,
                "Some.Album.Remastered.DTS",
                "Some.Album.Remastered.DTS",
            ),
            (Unset, "Artist - 01 - Song.mp3", "Artist - 01 - Song.mp3"),
            (Music, "Live.2010.1080p.BluRay", "Live.2010.1080p.BluRay"),
            (Other, "Clip.720p.mp4", "Clip.720p.mp4"),
            (
                Unset,
                "ubuntu-26.10-desktop-amd64.iso",
                "ubuntu-26.10-desktop-amd64.iso",
            ),
            (Movie, "", ""),
        ] {
            let mut details = TorrentDetails {
                category,
                ..TorrentDetails::default()
            };
            assert_eq!(display_title(&details, name), title, "{name}");
            details.title = Some("Mine.1080p".to_owned());
            assert_eq!(display_title(&details, name), "Mine.1080p");
        }
    }

    /// Names from many kinds of releases: each must keep what tells it from
    /// the others of its show.
    #[test]
    fn episodes_seasons_and_dates_stay_in_the_title() {
        for (name, title) in [
            // The season in words, the episode without.
            (
                "[Erai-raws] Some Show 2nd Season - 05 [1080p][Multiple Subtitle].mkv",
                "Some Show S02E05",
            ),
            ("Some Show Season 2 - 05 [1080p].mkv", "Some Show S02E05"),
            ("Some Show S01 Episode 5 1080p", "Some Show S01E05"),
            ("Some Show 24 Episode 5 1080p", "Some Show 24 E05"),
            (
                "Star Wars Episode 4 A New Hope 1977 1080p",
                "Star Wars Episode 4 A New Hope (1977)",
            ),
            (
                "Кухня (6 сезонов, 120 серий) (2012-2016) DVDRip",
                "Кухня (2012)",
            ),
            ("Название 2 сезон 10 серий из 10 WEB-DL", "Название S02"),
            ("M3GAN.2.0.2025.1080p.WEBRip.x265", "M3GAN 2.0 (2025)"),
            ("9-1-1.S07E01.1080p.WEB.h264-GRP", "9-1-1 S07E01"),
            (
                "[SubsPlease] Kaiju No. 8 - 15v2 (1080p) [ABCD1234].mkv",
                "Kaiju No. 8 E15",
            ),
            // Season and episode apart.
            ("Название.S01.E05.2012.WEB-DL.1080p.mkv", "Название S01E05"),
            ("Some Show S01 E05 1080p WEB-DL", "Some Show S01E05"),
            ("Some.Show.S01.Ep05.1080p", "Some Show S01E05"),
            ("Some.Show.S01.Ep.05.1080p", "Some Show S01E05"),
            ("Some Show Season 1 S01E05 1080p", "Some Show S01E05"),
            (
                "Stranger.Things.S04.Part.1.1080p.WEB-DL",
                "Stranger Things S04 Part 1",
            ),
            ("Some.Show.S01E05-1080p.mkv", "Some Show S01E05"),
            // Several episodes or seasons.
            ("Some.Show.S01E02E03.720p", "Some Show S01E02-E03"),
            ("Some.Show.S01E02-03.720p", "Some Show S01E02-E03"),
            (
                "Рик и Морти / Rick and Morty [06x01-05 из 10] (2022) WEB-DL 1080p",
                "Рик и Морти S06E01-E05",
            ),
            (
                "Название [01-08 из 10] (2012) WEB-DLRip",
                "Название E01-E08",
            ),
            ("Some.Show.S01.S02.S03.1080p", "Some Show S01-S03"),
            ("Some Show S01 - S05 1080p", "Some Show S01-S05"),
            ("Some Show Season 1 & 2 1080p", "Some Show Season 1 & 2"),
            ("Some Show Seasons 1 to 5 1080p", "Some Show Seasons 1 to 5"),
            ("[Group] Show - 01 ~ 12 [1080p]", "Show E01-E12"),
            ("Название 1-3 сезон WEB-DL", "Название S01-S03"),
            // Long series.
            ("Naruto Season 1 Episode 101 720p", "Naruto S01E101"),
            ("[Group] One Piece - 101 [1080p]", "One Piece E101"),
            ("Клон / 1-250 серии из 250 [2001, DVDRip]", "Клон E01-E250"),
            (
                "Клон / Сезон: 1 / Серии: 126-250 из 250 [2001, DVDRip]",
                "Клон S01E126-E250",
            ),
            ("Сериал 1 сезон 101 серия WEB-DL", "Сериал S01E101"),
            // Numbers in the title before the season.
            (
                "Беверли-Хиллз 90210 Сезон 1 (1990) DVDRip",
                "Беверли-Хиллз 90210 S01",
            ),
            ("Зона 51 Сезон 2 WEB-DL", "Зона 51 S02"),
            ("24 Сезон 1 DVDRip", "24 S01"),
            // Brackets.
            (
                "[Nekomoe kissaten][Show Name][05][1080p][JPSC].mp4",
                "Show Name E05",
            ),
            ("[Show Name][1080p].mp4", "Show Name"),
            (
                "[Sakurato] Show Name [05][AVC-8bit 1080p AAC][CHS].mp4",
                "Show Name E05",
            ),
            (
                "The Office (US) S01E01 1080p WEB-DL",
                "The Office (US) S01E01",
            ),
            (
                "Nymphomaniac (Vol. 1) 2013 1080p BluRay",
                "Nymphomaniac (Vol. 1) (2013)",
            ),
            (
                "Birdman or (The Unexpected Virtue of Ignorance) 2014 1080p",
                "Birdman or (The Unexpected Virtue of Ignorance) (2014)",
            ),
            ("[Group] Show.Name.S01E01.1080p.mkv", "Show Name S01E01"),
            (
                "[ Torrent911.com ] Movie.Name.2010.FRENCH.BRRip.x264-GRP.mkv",
                "Movie Name (2010)",
            ),
            (
                "Movie.Name.2010.1080p.BluRay.x264-GRP [TGx]",
                "Movie Name (2010)",
            ),
            ("[REC] (2007) 1080p BluRay", "[REC] (2007)"),
            ("[REC].2007.1080p.BluRay.mkv", "[REC] (2007)"),
            // A daily show has a date.
            (
                "The.Daily.Show.2024.05.13.Guest.720p.WEB.h264-GRP",
                "The Daily Show 2024-05-13",
            ),
            (
                "Last Week Tonight 2024-05-12 1080p.mkv",
                "Last Week Tonight 2024-05-12",
            ),
            // Numbered films, and words that are tags elsewhere.
            (
                "James Bond - 007 - Goldfinger (1964).mkv",
                "James Bond - 007 - Goldfinger (1964)",
            ),
            (
                "The.Proper.Care.and.Feeding.of.an.American.Messiah.2006.1080p.mkv",
                "The Proper Care and Feeding of an American Messiah (2006)",
            ),
            ("Some.Film.REMASTERED.1080p.BluRay", "Some Film"),
            // A season alone does not make a video.
            (
                "Game of Thrones Season 5 (Music from the HBO Series) FLAC",
                "Game of Thrones Season 5 (Music from the HBO Series) FLAC",
            ),
            (
                "Stranger.Things.S02.Soundtrack.2017.FLAC",
                "Stranger.Things.S02.Soundtrack.2017.FLAC",
            ),
            (
                "Volvo S60 2001-2009 Repair Manual.pdf",
                "Volvo S60 2001-2009 Repair Manual.pdf",
            ),
            (
                "Samsung.Galaxy.S10.Stock.Firmware.zip",
                "Samsung.Galaxy.S10.Stock.Firmware.zip",
            ),
            (
                "The.Walking.Dead.Season.2-RELOADED",
                "The.Walking.Dead.Season.2-RELOADED",
            ),
        ] {
            assert_eq!(
                display_title(&TorrentDetails::default(), name),
                title,
                "{name}"
            );
        }
        let film = TorrentDetails {
            category: TorrentCategory::Movie,
            ..TorrentDetails::default()
        };
        for (name, title) in [
            (
                "Star Wars - 04 - A New Hope (1977) 1080p.mkv",
                "Star Wars - 04 - A New Hope (1977)",
            ),
            ("Open Season 2 [2008]", "Open Season 2 (2008)"),
        ] {
            assert_eq!(display_title(&film, name), title, "{name}");
        }
    }

    /// Odd names must not panic, whatever they hold.
    #[test]
    fn releases_that_differ_are_shown_differently() {
        for (name, title) in [
            // The year after the episode is not an episode.
            ("Кухня 2 сезон 5 серия (2013) WEB-DLRip", "Кухня S02E05"),
            ("Кухня.2.сезон.5.серия.2013.WEB-DLRip", "Кухня S02E05"),
            (
                "Кухня 2 сезон 1-20 серии (2013) WEB-DLRip",
                "Кухня S02E01-E20",
            ),
            ("Кухня (2 сезон, 20 серий) (2013) WEB-DL", "Кухня S02"),
            ("Зона 51 Сезон 2 серия 5 (2013) WEB-DL", "Зона 51 S02E05"),
            // A film's episode, and a series's.
            (
                "Звёздный путь: Эпизод 4 - Новая надежда / Star Path (1977) BDRip 1080p",
                "Звёздный путь: Эпизод 4 - Новая надежда (1977)",
            ),
            ("Некий сериал Эпизод 4 1080p", "Некий сериал E04"),
            ("Некий сериал 4 эпизод Название 1080p", "Некий сериал E04"),
            ("Some Show 12 Episodes 1080p", "Some Show 12 Episodes"),
            ("Дом 2 (выпуск 5000) 2020 SATRip", "Дом 2 E5000"),
            ("Некая игра (2020) Выпуск 5 WEB-DL", "Некая игра (2020) E05"),
            (
                "Некий фильм (2 серии из 2) 1979 DVDRip",
                "Некий фильм (1979)",
            ),
            ("Некий сериал 3 сезона 1080p", "Некий сериал 3 сезона"),
            ("Некий сериал 5 серия 2 сезона 1080p", "Некий сериал S02E05"),
            (
                "5 серия 2 сезона Некий сериал 1080p",
                "5 серия 2 сезона Некий сериал",
            ),
            ("24 сезон 5 серия 3 1080p", "24 S05E03"),
            // Dates as they are written in Russian.
            ("Некое шоу 2020.05.13 WEB-DL", "Некое шоу 2020-05-13"),
            ("Некое шоу [13.05.2020, WEB-DL]", "Некое шоу 2020-05-13"),
            ("Некий фильм (2019) BDRip 13.05.2020", "Некий фильм (2019)"),
            // One digit after a season.
            ("Some Show S1 E2 1080p", "Some Show S01E02"),
            ("Some.Show.S01.E1.1080p", "Some Show S01E01"),
            ("Some Show S1 E2", "Some Show S01E02"),
            // All of them.
            (
                "Некое аниме / Some Anime (Режиссёр) [TV] [25 из 25] [RUS(ext), JAP+Sub] [2013, BDRip] [1080p]",
                "Некое аниме (2013)",
            ),
            ("Кухня [S02] [20 из 20] (2013) WEB-DLRip", "Кухня S02"),
            ("Кухня [S02] [5 из 20] (2013) WEB-DLRip", "Кухня S02E05"),
            (
                "Кухня [S02] [1-5 из 20] (2013) WEB-DLRip",
                "Кухня S02E01-E05",
            ),
            // More than one.
            (
                "[Group] Some Anime (01-28) (1080p) [Batch]",
                "Some Anime E01-E28",
            ),
            ("[Group] Some Show S01+S02 [1080p]", "Some Show S01-S02"),
            ("Some.Show.S01E01-S01E10.1080p", "Some Show S01E01-E10"),
            ("Some Show S01E01 - S01E10 1080p", "Some Show S01E01-E10"),
            ("Some Show S01E01 - E10 1080p", "Some Show S01E01-E10"),
            ("Some Show S02E05 (E30) 1080p", "Some Show S02E05"),
            // The tags' bracket is not the title's.
            ("[Group] Some Show (BD 1080p)", "Some Show"),
            ("Some Film (Extended Cut 1080p BluRay)", "Some Film"),
            // A date and an episode.
            ("Some.Show.2024.05.13.S32E20.720p", "Some Show S32E20"),
            // Events of one year or day.
            (
                "Song.Contest.2024.Semi.Final.1.1080p.WEB-DL",
                "Song Contest (2024) Semi Final 1",
            ),
            (
                "Formula1.2024.Round06.Miami.Race.1080p.WEB",
                "Formula1 (2024) Round06 Miami Race",
            ),
            (
                "NBA.2024.05.13.Thunder.vs.Mavericks.1080p",
                "NBA 2024-05-13 Thunder vs Mavericks",
            ),
            (
                "Формула 1. Сезон 2023. Этап 5. Гран-при Майами [07.05.2023, WEB-DL 1080p]",
                "Формула 1. Сезон 2023. Этап 5. Гран-при Майами 2023-05-07",
            ),
            ("Some.Film.2010.CD1.DVDRip.avi", "Some Film (2010) CD1"),
            ("Some Film (2010) Part 2 1080p", "Some Film (2010) Part 2"),
            // Not events.
            ("Some.Film.2010.3D.1080p.BluRay", "Some Film (2010)"),
            ("Some.Film.2010.25th.Anniversary.1080p", "Some Film (2010)"),
            (
                "Некий фильм [2010, США, 2 DVD, BDRip]",
                "Некий фильм (2010)",
            ),
            (
                "Some.Show.2024.05.13.Some.Guest.720p",
                "Some Show 2024-05-13",
            ),
            ("Кухня 2 сезон (1-8 из 20) WEB-DL", "Кухня S02E01-E08"),
            ("Кухня 2 сезон 15 из 20 (2013) SATRip", "Кухня S02E15"),
            ("Кухня (2 сезон) [1-20 из 20] SATRip", "Кухня S02E01-E20"),
            (
                "Кухня (2 сезон: 1 - 5 серии из 20) SATRip",
                "Кухня S02E01-E05",
            ),
            ("Кухня 2 сезон 5, 6 серии SATRip", "Кухня S02E05-E06"),
            ("Кухня 2 сезон 1-10 эпизоды WEB-DL", "Кухня S02E01-E10"),
            ("Кухня Сезон 2 Эпизоды 11-20 WEB-DL", "Кухня S02E11-E20"),
            ("Кухня 4 сезон 1 часть WEB-DL", "Кухня S04 часть 1"),
            ("Кухня 14 сезон 5 серия (265 серия) SATRip", "Кухня S14E05"),
            ("Дом 2 Выпуск 50 (2020) SATRip", "Дом 2 E50"),
            ("Дом 2: Выпуск 51 (2020) SATRip", "Дом 2 E51"),
            (
                "Некий сериал 5 серия 16 января 2020 WEB-DL",
                "Некий сериал E05",
            ),
            (
                "Мёртвый сезон (2 серии из 2) (Режиссёр) [1968, DVDRip]",
                "Мёртвый сезон (1968)",
            ),
            (
                "Мёртвый сезон (2 серии) (1968) BDRip 1080p",
                "Мёртвый сезон (1968)",
            ),
            (
                "Сезон охоты 2 / Open Season 2 (2008) BDRip 1080p",
                "Сезон охоты 2 (2008)",
            ),
            (
                "Некий фильм / Some Film / 1999 / ДБ, 5 x АП, СТ / BDRip (1080p)",
                "Некий фильм (1999)",
            ),
            (
                "Некий фильм / 1977 / РУ, СТ, 2 серии / BDRip (720p)",
                "Некий фильм (1977)",
            ),
            (
                "Некий фильм (Часть 2) / Some Film (Part Two) [2008, BDRip]",
                "Некий фильм Часть 2 (2008)",
            ),
            (
                "Some Film (1962) (Disc 2) (1080p BluRay)",
                "Some Film (1962) Disc 2",
            ),
            // Names with dots and spaces.
            (
                "Some.Show.S01E01.WEB-DL.1080p.Some Studio.mkv",
                "Some Show S01E01",
            ),
            (
                "Some Show (2024).S01E05.1080p.mkv",
                "Some Show (2024) S01E05",
            ),
            (
                "www.site.org    -    Some.Show.S02E09.1080p.WEB.H264-GRP",
                "Some Show S02E09",
            ),
            // Ranges and parts.
            ("Some.Show.S01EP01-EP20.1080p", "Some Show S01E01-E20"),
            (
                "Some Show Seasons 1 - 10 (1994-2004) DVDRip",
                "Some Show Seasons 1 - 10 (1994)",
            ),
            (
                "Some Show Seasons 1, 2, 3 1080p",
                "Some Show Seasons 1, 2, 3",
            ),
            (
                "Some Show Season 1 Episodes 01 - 08 1080p",
                "Some Show S01E01-E08",
            ),
            (
                "Some Show Season 4 (Part 2) 1080p",
                "Some Show Season 4 Part 2",
            ),
            ("Some Show S06 (Part 2) [1080p]", "Some Show S06 Part 2"),
            ("Some.Show.S03.Part1.1080p", "Some Show S03 Part 1"),
            ("Some Show S04 Vol.1 2160p", "Some Show S04 Vol 1"),
            // Anime.
            (
                "Некое аниме (ТВ-2) / Some Anime [TV] [1-12 из 12] [2015, BDRip]",
                "Некое аниме S02E01-E12",
            ),
            (
                "Некое аниме [ТВ-1, ТВ-2] / Some Anime [TV] [50 из 50] [2006-2008, BDRip]",
                "Некое аниме S01-S02",
            ),
            (
                "Мистические истории [ТВ-3] [2012, SATRip]",
                "Мистические истории (2012)",
            ),
            (
                "[Group] Some Anime S3 - 12 END [1080p].mkv",
                "Some Anime S03E12",
            ),
            (
                "[Group] Some Anime S2 - 05 - The Title [1080p].mkv",
                "Some Anime S02E05",
            ),
            ("[Group] Some Anime [1122][1080p].mp4", "Some Anime E1122"),
            ("Some Anime [1080][CHS].mp4", "Some Anime"),
            // Matches and sessions.
            (
                "Formula 1 2024 Monaco Grand Prix Race 1080p",
                "Formula 1 (2024) Monaco Grand Prix Race",
            ),
            (
                "NBA 2024-05-13 Celtics @ Cavaliers 720p",
                "NBA 2024-05-13 Celtics @ Cavaliers",
            ),
            (
                "Футбол. РПЛ 2023-24. 30 тур. Зенит - Ростов [25.05.2024, WEB-DL 1080p]",
                "Футбол. РПЛ 2023-24. 30 тур. Зенит - Ростов 2024-05-25",
            ),
            (
                "Некое шоу 2020 Эфир от 13.05.2020 WEB-DL",
                "Некое шоу 2020-05-13",
            ),
            // Not videos either.
            (
                "Сборник. Выпуск 22 (1998) MP3/FLAC",
                "Сборник. Выпуск 22 (1998) MP3/FLAC",
            ),
            (
                "Some Game: Эпизод 1-5 (2015) PC RePack",
                "Some Game: Эпизод 1-5 (2015) PC RePack",
            ),
            ("Some Blu-ray Player 6.7.30", "Some Blu-ray Player 6.7.30"),
            (
                "Some Comic 050 (2018) (Webrip).cbr",
                "Some Comic 050 (2018) (Webrip).cbr",
            ),
            ("BMW 740i 2001 Manual", "BMW 740i 2001 Manual"),
            // Not videos.
            ("Samsung Galaxy S9 Firmware", "Samsung Galaxy S9 Firmware"),
            ("Audi S4 2010 Service Manual", "Audi S4 2010 Service Manual"),
            (
                "Журнал Юный техник. Выпуск 5 (2020) DjVu",
                "Журнал Юный техник. Выпуск 5 (2020) DjVu",
            ),
            (
                "Some Show S02 Soundtrack.mp3",
                "Some Show S02 Soundtrack.mp3",
            ),
        ] {
            assert_eq!(
                display_title(&TorrentDetails::default(), name),
                title,
                "{name}"
            );
        }
    }

    #[test]
    fn odd_names_are_read_without_a_panic() {
        let parts = [
            "[",
            "]",
            "(",
            ")",
            "s",
            "S01",
            "e",
            "é",
            "ж",
            "x",
            "1x",
            "01",
            "-",
            "–",
            "~",
            ".",
            " ",
            "_",
            "2010",
            "сезон",
            "Season",
            "из",
            "1080p",
            "v",
            "05",
            "🎬",
            "ep",
            "/",
        ];
        let mut seed = 7_u32;
        for _ in 0..50_000 {
            let mut name = String::new();
            for _ in 0..8 {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                name.push_str(parts[(seed >> 16) as usize % parts.len()]);
            }
            for category in [
                TorrentCategory::None,
                TorrentCategory::Movie,
                TorrentCategory::Series,
            ] {
                let details = TorrentDetails {
                    category,
                    ..TorrentDetails::default()
                };
                assert!(!display_title(&details, &name).is_empty(), "{name}");
            }
        }
    }
}
