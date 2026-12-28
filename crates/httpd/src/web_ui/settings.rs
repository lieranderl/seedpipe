use std::sync::Arc;

use axum::{
    Extension, Form,
    extract::{State, rejection::FormRejection},
    http::header,
    response::{Html, IntoResponse, Response},
};
use seedpipe_engine::{BufferAsk, DEFAULT_PREBUFFER_SECS, MetaStore};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use super::{BrowserSession, Ui, actions, icons, views};
use crate::{MAX_PLAYBACK_TTL_SECS, telemetry::ProfileName};

const SETTINGS_KEY: &str = "web_ui_playback_settings_v1";
const MAX_MINUTES: u16 = (MAX_PLAYBACK_TTL_SECS / 60) as u16;
/// Upper bound of the console's buffer-before-play setting, in seconds.
const MAX_PREBUFFER_SECS: u8 = 60;

/// Fixed choices the form lists after Auto and Off, the same on every
/// platform.
const PREBUFFER_CHOICES: [u8; 7] = [5, 10, 15, 20, 30, 45, 60];

/// The buffer-before-play setting: Auto, or seconds of video (0 is Off).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BufferChoice {
    Auto,
    Secs(u8),
}

impl BufferChoice {
    /// What to ask the engine for; None when buffering is off.
    pub fn ask(self) -> Option<BufferAsk> {
        match self {
            Self::Auto => Some(BufferAsk::Auto),
            Self::Secs(0) => None,
            Self::Secs(secs) => Some(BufferAsk::Secs(f64::from(secs))),
        }
    }

    /// The form's value: "auto" or the seconds.
    fn value(self) -> String {
        match self {
            Self::Auto => "auto".to_owned(),
            Self::Secs(secs) => secs.to_string(),
        }
    }

    fn parse(value: &str) -> Option<Self> {
        let value = value.trim();
        if value.eq_ignore_ascii_case("auto") {
            return Some(Self::Auto);
        }
        // Any whole second up to the maximum: records saved from the old
        // slider may hold values the list no longer offers (25, 35…).
        value
            .parse::<u8>()
            .ok()
            .filter(|secs| *secs <= MAX_PREBUFFER_SECS)
            .map(Self::Secs)
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(from = "SavedPlayback", into = "SavedPlayback")]
struct PlaybackSettings {
    origin: Option<String>,
    ttl_minutes: u16,
    prebuffer: BufferChoice,
    /// Playback links never expire and stay the same, for every client.
    permanent_links: bool,
}

/// [`PlaybackSettings`] as the store keeps it.
#[derive(Clone, Deserialize, Serialize)]
struct SavedPlayback {
    origin: Option<String>,
    ttl_minutes: u16,
    /// Seconds of video to buffer; 0 turns buffering off. Absent in settings
    /// saved before it existed. With Auto it holds the old default, so an
    /// older build reading the record keeps buffering as it did.
    #[serde(default = "default_prebuffer_secs")]
    prebuffer_secs: u8,
    /// Absent in records saved before Auto existed: those count as Auto when
    /// they hold the old default (the form always saved it, so it was never
    /// a choice), and as their fixed seconds otherwise.
    #[serde(default)]
    prebuffer_auto: Option<bool>,
    /// Absent in records saved before it existed.
    #[serde(default)]
    permanent_links: bool,
}

fn default_prebuffer_secs() -> u8 {
    DEFAULT_PREBUFFER_SECS as u8
}

impl From<SavedPlayback> for PlaybackSettings {
    fn from(saved: SavedPlayback) -> Self {
        let auto = saved
            .prebuffer_auto
            .unwrap_or(saved.prebuffer_secs == default_prebuffer_secs());
        Self {
            origin: saved.origin,
            ttl_minutes: saved.ttl_minutes,
            prebuffer: if auto {
                BufferChoice::Auto
            } else {
                BufferChoice::Secs(saved.prebuffer_secs)
            },
            permanent_links: saved.permanent_links,
        }
    }
}

impl From<PlaybackSettings> for SavedPlayback {
    fn from(settings: PlaybackSettings) -> Self {
        let (auto, secs) = match settings.prebuffer {
            BufferChoice::Auto => (true, default_prebuffer_secs()),
            BufferChoice::Secs(secs) => (false, secs),
        };
        Self {
            origin: settings.origin,
            ttl_minutes: settings.ttl_minutes,
            prebuffer_secs: secs,
            prebuffer_auto: Some(auto),
            permanent_links: settings.permanent_links,
        }
    }
}

impl Default for PlaybackSettings {
    fn default() -> Self {
        Self {
            origin: None,
            ttl_minutes: 240,
            prebuffer: BufferChoice::Auto,
            permanent_links: false,
        }
    }
}

/// What playback links from the console use.
pub(super) struct Playback {
    pub origin: String,
    pub ttl_secs: u64,
    pub prebuffer: BufferChoice,
}

#[derive(Deserialize)]
pub(super) struct SettingsInput {
    origin: String,
    ttl_minutes: String,
    /// "auto" or seconds. Optional so older forms and API clients that only
    /// send the first two fields keep the saved value.
    #[serde(default)]
    prebuffer_secs: Option<String>,
    /// "on" or "off"; optional like `prebuffer_secs`.
    #[serde(default)]
    permanent_links: Option<String>,
}

impl SettingsInput {
    /// The settings in the form; a field it lacks keeps its `current` value.
    fn validate(&self, current: &PlaybackSettings) -> Result<PlaybackSettings, String> {
        let origin = match self.origin.trim() {
            "" => None,
            value => Some(parse_web_playback_origin(value)?),
        };
        let ttl_minutes = self
            .ttl_minutes
            .parse::<u16>()
            .ok()
            .filter(|value| (1..=MAX_MINUTES).contains(value))
            .ok_or_else(|| format!("Link lifetime must be between 1 and {MAX_MINUTES} minutes."))?;
        let prebuffer = match self.prebuffer_secs.as_deref() {
            None => current.prebuffer,
            Some(value) => BufferChoice::parse(value).ok_or_else(|| {
                format!(
                    "Buffer before play must be Auto or between 0 and {MAX_PREBUFFER_SECS} seconds."
                )
            })?,
        };
        Ok(PlaybackSettings {
            origin,
            ttl_minutes,
            prebuffer,
            permanent_links: self
                .permanent_links
                .as_deref()
                .map_or(current.permanent_links, |value| value == "on"),
        })
    }
}

impl From<&PlaybackSettings> for SettingsInput {
    fn from(value: &PlaybackSettings) -> Self {
        Self {
            origin: value.origin.clone().unwrap_or_default(),
            ttl_minutes: value.ttl_minutes.to_string(),
            prebuffer_secs: Some(value.prebuffer.value()),
            permanent_links: Some(if value.permanent_links { "on" } else { "off" }.to_owned()),
        }
    }
}

pub fn parse_web_playback_origin(input: &str) -> Result<String, String> {
    let error = "Enter an HTTP(S) origin with no path, query, credentials or fragment.";
    let url = url::Url::parse(input).map_err(|_| error.to_owned())?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
        || url.as_str().len() > 2048
    {
        return Err(error.to_owned());
    }
    Ok(url.origin().ascii_serialization())
}

#[derive(Clone)]
pub(super) struct Settings {
    values: Arc<Mutex<PlaybackSettings>>,
    default_origin: Option<Arc<str>>,
    store: Option<Arc<dyn MetaStore>>,
    /// Kept answering the playback origin's host without a token.
    hosts: crate::PlaybackHosts,
    /// Signs the links, permanent or not.
    auth: Arc<dyn crate::Authenticator>,
}

impl Settings {
    pub async fn load(
        default_origin: Option<String>,
        store: Option<Arc<dyn MetaStore>>,
        hosts: crate::PlaybackHosts,
        auth: Arc<dyn crate::Authenticator>,
    ) -> Self {
        let mut values = PlaybackSettings::default();
        if let Some(store) = store.clone() {
            match read_saved(store).await {
                Ok(Some(saved)) => values = saved,
                Ok(None) => {}
                Err(error) => {
                    tracing::warn!(%error, "could not load browser settings; using defaults")
                }
            }
        }
        let settings = Self {
            values: Arc::new(Mutex::new(values)),
            default_origin: default_origin.map(Arc::from),
            store,
            hosts,
            auth,
        };
        settings.publish(&*settings.values.lock().await);
        settings
    }

    /// Let tokenless playback answer the origin links are given under (the
    /// browser's own origin, when none is set, already passes the Host check),
    /// and make the server's links permanent or not.
    fn publish(&self, values: &PlaybackSettings) {
        self.auth.set_permanent_links(values.permanent_links);
        self.hosts
            .set_console_origin(values.origin.as_deref().or(self.default_origin.as_deref()));
    }

    pub async fn playback(&self, browser_origin: &str) -> Playback {
        let values = self.values.lock().await;
        let origin = values
            .origin
            .as_deref()
            .unwrap_or_else(|| self.fallback_origin(browser_origin));
        Playback {
            origin: origin.to_owned(),
            ttl_secs: u64::from(values.ttl_minutes) * 60,
            prebuffer: values.prebuffer,
        }
    }

    pub async fn prebuffer(&self) -> BufferChoice {
        self.values.lock().await.prebuffer
    }

    fn fallback_origin<'a>(&'a self, browser_origin: &'a str) -> &'a str {
        self.default_origin.as_deref().unwrap_or(browser_origin)
    }

    async fn update(&self, values: PlaybackSettings) -> Result<(), String> {
        let settings = self.clone();
        // Once saving starts, finishing it must not depend on the request remaining open.
        tokio::spawn(async move {
            let mut current = settings.values.lock().await;
            if let Some(store) = settings.store.clone() {
                let bytes = serde_json::to_vec(&values).map_err(|error| error.to_string())?;
                tokio::task::spawn_blocking(move || store.put_value(SETTINGS_KEY, &bytes))
                    .await
                    .map_err(|error| error.to_string())?
                    .map_err(|error| error.to_string())?;
            }
            settings.publish(&values);
            *current = values;
            Ok(())
        })
        .await
        .map_err(|error| error.to_string())?
    }
}

async fn read_saved(store: Arc<dyn MetaStore>) -> Result<Option<PlaybackSettings>, String> {
    let bytes = tokio::task::spawn_blocking(move || store.get_value(SETTINGS_KEY))
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| error.to_string())?;
    bytes
        .map(|bytes| {
            let saved = serde_json::from_slice::<PlaybackSettings>(&bytes)
                .map_err(|error| error.to_string())?;
            SettingsInput::from(&saved).validate(&saved)
        })
        .transpose()
}

pub(super) async fn page(
    State(ui): State<Ui>,
    Extension(session): Extension<BrowserSession>,
    profile: Option<Extension<ProfileName>>,
) -> Response {
    render_page(
        &ui,
        &session,
        profile,
        &super::network_access::Outcome::default(),
    )
    .await
}

pub(super) async fn render_page(
    ui: &Ui,
    session: &BrowserSession,
    profile: Option<Extension<ProfileName>>,
    network: &super::network_access::Outcome,
) -> Response {
    let input = SettingsInput::from(&*ui.settings.values.lock().await);
    let form = form(&ui.settings, &session.link_origin, &input, "", false);
    let effective =
        super::engine_settings::section(ui, profile.map(|Extension(name)| name.0)).await;
    let body = include_str!("assets/settings.html")
        .replace("{{form}}", &form)
        .replace("{{effective}}", &effective)
        .replace("{{posters}}", &super::posters::section(&ui.posters))
        .replace("{{access}}", &access(ui, ui.settings.store.is_some()))
        .replace(
            "{{network_access}}",
            &super::network_access::section(ui, session, network).await,
        )
        .replace(
            "{{about}}",
            &about(
                ui.update.as_ref(),
                ui.engine_settings.persisted() && !ui.engine_settings.locked().update_check,
            ),
        );
    (
        [(header::CACHE_CONTROL, "no-store")],
        Html(views::layout(
            views::Page::Settings,
            ui.session_key.is_some(),
            &body,
        )),
    )
        .into_response()
}

pub(super) async fn save(
    State(ui): State<Ui>,
    Extension(session): Extension<BrowserSession>,
    input: Result<Form<SettingsInput>, FormRejection>,
) -> Response {
    let current = ui.settings.values.lock().await.clone();
    let (input, message, failed) = match input {
        Ok(Form(input)) => match input.validate(&current) {
            Ok(values) => match ui.settings.update(values.clone()).await {
                Ok(()) => (
                    SettingsInput::from(&values),
                    "Playback settings saved.".into(),
                    false,
                ),
                Err(error) => {
                    tracing::warn!(%error, "could not save browser settings");
                    (
                        input,
                        "Could not save the settings. Try again.".into(),
                        true,
                    )
                }
            },
            Err(error) => (input, error, true),
        },
        Err(_) => {
            let values = ui.settings.values.lock().await;
            (
                SettingsInput::from(&*values),
                "Could not read the settings form.".into(),
                true,
            )
        }
    };
    actions::patches(
        form(&ui.settings, &session.link_origin, &input, &message, failed),
        None,
    )
}

fn form(
    settings: &Settings,
    browser_origin: &str,
    input: &SettingsInput,
    message: &str,
    failed: bool,
) -> String {
    let hint = if settings.store.is_some() {
        "The address and lifetime apply to new console links. Changes are saved across restarts."
    } else {
        "The address and lifetime apply to new console links. Changes reset when the daemon restarts."
    };
    include_str!("assets/settings-form.html")
        .replace("{{hint}}", hint)
        .replace("{{maximum}}", &MAX_MINUTES.to_string())
        .replace("{{message}}", &views::message(message, failed))
        .replace(
            "{{fallback}}",
            &views::escape(settings.fallback_origin(browser_origin)),
        )
        .replace("{{origin}}", &views::escape(&input.origin))
        .replace("{{ttl}}", &views::escape(&input.ttl_minutes))
        .replace(
            "{{ttl_default}}",
            &PlaybackSettings::default().ttl_minutes.to_string(),
        )
        .replace("{{prebuffer_options}}", &prebuffer_options(input))
        .replace(
            "{{permanent}}",
            if input.permanent_links.as_deref() == Some("on") {
                " selected"
            } else {
                ""
            },
        )
}

/// The select's options: Auto, Off and the fixed seconds, the submitted value
/// selected (so a rejected form keeps it) or else the default. A saved value
/// the list does not offer is listed too, so saving another field keeps it.
fn prebuffer_options(input: &SettingsInput) -> String {
    let selected = input
        .prebuffer_secs
        .as_deref()
        .and_then(BufferChoice::parse)
        .unwrap_or(BufferChoice::Auto);
    let mut choices = vec![BufferChoice::Auto, BufferChoice::Secs(0)];
    choices.extend(PREBUFFER_CHOICES.map(BufferChoice::Secs));
    if !choices.contains(&selected) {
        choices.push(selected);
        choices[2..].sort_by_key(|choice| match choice {
            BufferChoice::Secs(secs) => *secs,
            BufferChoice::Auto => 0,
        });
    }
    choices
        .into_iter()
        .map(|choice| {
            let label = match choice {
                BufferChoice::Auto => "Auto".to_owned(),
                BufferChoice::Secs(0) => "Off".to_owned(),
                BufferChoice::Secs(secs) => format!("{secs} s"),
            };
            let mark = if choice == selected { " selected" } else { "" };
            format!(
                r#"<option value="{}"{mark}>{label}</option>"#,
                choice.value()
            )
        })
        .collect()
}

/// The project's public home, for links to its license and privacy notice.
/// None until it is published; the About section then names them as text.
const REPOSITORY_URL: Option<&str> = Some("https://github.com/lieranderl/seedpipe");

/// A log under About (its lines as they were written), or nothing when it is
/// empty. It starts collapsed, with its number of entries in the header (none
/// when it has only other lines). The tab remembers an opened one, as **Save
/// and restart** reloads the page.
fn log_section(id: &str, label: &str, text: &str, entries: usize) -> String {
    if text.is_empty() {
        return String::new();
    }
    let count = match entries {
        0 => String::new(),
        1 => "1 entry".to_owned(),
        _ => format!("{entries} entries"),
    };
    format!(
        r#"
<details id="{id}" class="group rounded-box border border-base-300 px-4"
         data-init="el.open = sessionStorage.getItem(el.id) === 'open'" data-on:toggle="sessionStorage.setItem(el.id, el.open ? 'open' : 'closed')">
  <summary class="flex cursor-pointer list-none items-center gap-2 py-3 text-sm [&::-webkit-details-marker]:hidden">
    <span class="shrink-0 transition-transform group-open:rotate-90">{chevron}</span>
    <span class="font-medium">{label}</span>
    <span class="shrink-0 text-base-content/75">{count}</span>
  </summary>
  <div class="pb-4"><pre class="max-h-80 overflow-auto whitespace-pre-wrap wrap-anywhere font-mono text-xs" tabindex="0" translate="no">{text}</pre></div>
</details>"#,
        chevron = icons::icon(icons::CHEVRON_RIGHT, 16, false),
        text = views::escape(text),
    )
}

/// How many stops the host's text lists. The TV app writes one a line, after
/// its date and time (`2026-12-16 21:14 · `); its other lines say since when
/// the app runs, what Android added to a stop, and what to do about one.
fn stops_listed(text: &str) -> usize {
    text.lines()
        .filter(|line| {
            line.split_once(" · ").is_some_and(|(at, _)| {
                at.len() == 16 && at.starts_with(|first: char| first.is_ascii_digit())
            })
        })
        .count()
}

/// The About section: this build, whether a newer one is out (with `update`,
/// the daemon's check; `changeable` when Network & cache can turn it on), the
/// terms it ships under, where to donate, the host's own stops, and the logs of
/// this run and the previous one.
fn about(update: Option<&crate::update::UpdateCheck>, changeable: bool) -> String {
    use seedpipe_types::build;
    let value = |text: Option<&str>| match text {
        Some(text) => format!(
            r#"<span class="font-mono" translate="no">{}</span>"#,
            views::escape(text)
        ),
        None => "not recorded".to_owned(),
    };
    let document = |label: &str, file: &str| match REPOSITORY_URL {
        Some(url) => format!(
            r#"<a class="link" href="{}/blob/main/{file}" rel="noopener" translate="no">{}</a>"#,
            views::escape(url),
            views::escape(label)
        ),
        None => format!(r#"<span translate="no">{}</span>"#, views::escape(label)),
    };
    let now = crate::auth::unix_seconds().unwrap_or_default();
    let stops = crate::recent::host_stops();
    let warnings = crate::recent::this_run(now);
    let previous = crate::recent::previous_run(now);
    format!(
        r#"<dl class="grid gap-x-6 gap-y-3 text-sm sm:grid-cols-[max-content_1fr]">
  <dt class="text-base-content/75">Version</dt><dd>{version}</dd>{updates}
  <dt class="text-base-content/75">Commit</dt><dd>{commit}</dd>
  <dt class="text-base-content/75">Commit date</dt><dd>{date}</dd>
  <dt class="text-base-content/75">License</dt><dd>{license}</dd>
  <dt class="text-base-content/75">Privacy</dt><dd><span>The developers collect no personal data.</span> {privacy}</dd>{donate}
</dl>{stops}{warnings}{previous}"#,
        version = value(Some(build::VERSION)),
        updates = update.map_or_else(String::new, |check| {
            format!(
                r#"
  <dt class="text-base-content/75">Updates</dt><dd>{}</dd>"#,
                updates(
                    &check.status(),
                    crate::auth::unix_seconds().unwrap_or_default(),
                    changeable
                )
            )
        }),
        commit = value(build::COMMIT),
        date = value(build::DATE),
        license = document("Apache-2.0", "LICENSE"),
        privacy = document("PRIVACY.md", "PRIVACY.md"),
        donate = REPOSITORY_URL.map_or_else(String::new, |url| {
            format!(
                r#"
  <dt class="text-base-content/75">Donate</dt><dd><span>seedpipe is free. Donations pay for development time and test devices.</span> <a class="link" href="{}#support-the-project" target="_blank" rel="noopener noreferrer">Ways to donate</a></dd>"#,
                views::escape(url)
            )
        }),
        stops = log_section("recent-stops", "Recent stops", &stops, stops_listed(&stops)),
        warnings = log_section(
            "recent-warnings",
            "Recent warnings",
            &warnings,
            warnings.lines().count(),
        ),
        // Its first line says how that run ended; the rest are entries.
        previous = log_section(
            "previous-run",
            "Previous run",
            &previous,
            previous.lines().count().saturating_sub(1),
        ),
    )
}

/// What the update check last found, from its `status` (as in
/// `GET /api/v1/status`) at `now` (Unix seconds): a newer release, a failed
/// check, up to date, not checked yet, or off. Off, it points to the switch
/// only when `changeable` (saved settings, and no launch option fixes it).
fn updates(status: &serde_json::Value, now: u64, changeable: bool) -> String {
    if status["enabled"] != true {
        return if changeable {
            r##"<span>Off. Turn it on in</span> <a class="link" href="#daemon-settings-heading">Network &amp; cache</a>."##
        } else {
            "<span>Off.</span>"
        }
        .to_owned();
    }
    if status["available"] == true
        && let (Some(latest), Some(url)) = (status["latest"].as_str(), status["url"].as_str())
    {
        return format!(
            r#"<span>seedpipe <span class="font-mono" translate="no">{}</span> is available.</span> <a class="link" href="{}" target="_blank" rel="noopener noreferrer">What's new</a>"#,
            views::escape(latest),
            views::escape(url)
        );
    }
    if let Some(error) = status["error"].as_str() {
        return format!(
            "<span>The last check failed: {}</span>",
            views::escape(error)
        );
    }
    match status["checked_at_unix_ms"].as_u64() {
        Some(checked) => format!(
            "<span>Up to date.</span> <span>{}</span>",
            checked_ago(now.saturating_sub(checked / 1000))
        ),
        None => "<span>Not checked yet.</span>".to_owned(),
    }
}

/// When a check `secs` ago ran, coarsely.
fn checked_ago(secs: u64) -> String {
    let (n, unit) = match secs {
        0..60 => return "Checked just now.".to_owned(),
        60..3600 => (secs / 60, "minute"),
        3600..86400 => (secs / 3600, "hour"),
        _ => (secs / 86400, "day"),
    };
    let plural = if n == 1 { "" } else { "s" };
    format!("Checked {n} {unit}{plural} ago.")
}

fn access(ui: &Ui, persisted: bool) -> String {
    let (token, token_text) = if ui.session_key.is_some() {
        (
            "alert-info",
            "Management token is <strong>on</strong>. Sign-in is required and playback links are signed.",
        )
    } else {
        (
            "alert-warning",
            "Management token is <strong>off</strong>. Anyone who can reach this console can manage it; links do not expire. Start the daemon with <kbd class=\"kbd kbd-xs\">--token</kbd> to require sign-in.",
        )
    };
    // The session key is kept in the store, so sign-ins outlive a restart with
    // the same token; a new token ends them all.
    let sessions = if persisted {
        "Sign-ins survive restarts until the token changes."
    } else {
        "Sign-ins end when the daemon restarts."
    };
    let console = match (ui.lan, ui.session_key.is_some()) {
        (true, _) => format!(
            "Open to devices on your local network (IP addresses only), with sign-in. {sessions}"
        ),
        (false, true) => format!("This computer only (loopback), with sign-in. {sessions}"),
        (false, false) => "This computer only (loopback).".to_owned(),
    };
    let saved = if persisted {
        "Yes. Torrents, resume positions and these settings survive restarts."
    } else {
        "No. Persistence is off, so the library and these settings reset when the daemon restarts."
    };
    format!(
        r#"<div role="status" class="alert alert-soft {token}"><span>{token_text}</span></div>
<dl class="grid gap-x-6 gap-y-3 text-sm sm:grid-cols-[max-content_1fr]">
  <dt class="text-base-content/75">Web console</dt><dd>{console}</dd>
  <dt class="text-base-content/75">Saves library</dt><dd>{saved}</dd>
</dl>"#
    )
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{BufferChoice, PlaybackSettings, SettingsInput};

    fn saved(json: serde_json::Value) -> BufferChoice {
        serde_json::from_value::<PlaybackSettings>(json)
            .unwrap()
            .prebuffer
    }

    /// Records saved before Auto existed: the old default (which the form
    /// always saved) becomes Auto, any other value stays fixed; new records
    /// keep the choice, with the old default for older builds under Auto.
    #[test]
    fn saved_buffer_choices_migrate_to_auto() {
        let old = |secs: Option<u8>| {
            let mut record = json!({"origin": null, "ttl_minutes": 240});
            if let Some(secs) = secs {
                record["prebuffer_secs"] = json!(secs);
            }
            saved(record)
        };
        assert_eq!(old(None), BufferChoice::Auto);
        assert_eq!(old(Some(10)), BufferChoice::Auto);
        assert_eq!(old(Some(0)), BufferChoice::Secs(0));
        assert_eq!(old(Some(25)), BufferChoice::Secs(25));
        for choice in [
            BufferChoice::Auto,
            BufferChoice::Secs(0),
            BufferChoice::Secs(10),
            BufferChoice::Secs(45),
        ] {
            let settings = PlaybackSettings {
                prebuffer: choice,
                ..PlaybackSettings::default()
            };
            let record = serde_json::to_value(&settings).unwrap();
            assert_eq!(record["prebuffer_auto"], choice == BufferChoice::Auto);
            if choice == BufferChoice::Auto {
                assert_eq!(record["prebuffer_secs"], 10);
            }
            assert_eq!(saved(record), choice);
        }
        assert_eq!(PlaybackSettings::default().prebuffer, BufferChoice::Auto);
    }

    /// The form takes "auto" or whole seconds up to 60, keeps the saved
    /// choice when the field is missing, and lists Auto, Off and the fixed
    /// seconds, plus an old value the list lacks.
    #[test]
    fn the_buffer_form_reads_and_lists_choices() {
        let input = |value: Option<&str>| SettingsInput {
            origin: String::new(),
            ttl_minutes: "240".into(),
            prebuffer_secs: value.map(str::to_owned),
            permanent_links: None,
        };
        let current = PlaybackSettings {
            prebuffer: BufferChoice::Secs(30),
            ..PlaybackSettings::default()
        };
        let read = |value| {
            input(value)
                .validate(&current)
                .map(|settings| settings.prebuffer)
        };
        assert_eq!(read(Some("auto")), Ok(BufferChoice::Auto));
        assert_eq!(read(Some("AUTO")), Ok(BufferChoice::Auto));
        assert_eq!(read(Some("0")), Ok(BufferChoice::Secs(0)));
        assert_eq!(read(Some("15")), Ok(BufferChoice::Secs(15)));
        assert_eq!(read(None), Ok(BufferChoice::Secs(30)));
        for bad in ["61", "-5", "fast", ""] {
            assert_eq!(
                read(Some(bad)),
                Err("Buffer before play must be Auto or between 0 and 60 seconds.".into())
            );
        }
        assert_eq!(
            BufferChoice::Auto.ask(),
            Some(seedpipe_engine::BufferAsk::Auto)
        );
        assert_eq!(BufferChoice::Secs(0).ask(), None);
        assert_eq!(
            BufferChoice::Secs(5).ask(),
            Some(seedpipe_engine::BufferAsk::Secs(5.0))
        );

        let options = super::prebuffer_options(&input(Some("auto")));
        assert_eq!(
            options,
            concat!(
                r#"<option value="auto" selected>Auto</option><option value="0">Off</option>"#,
                r#"<option value="5">5 s</option><option value="10">10 s</option>"#,
                r#"<option value="15">15 s</option><option value="20">20 s</option>"#,
                r#"<option value="30">30 s</option><option value="45">45 s</option>"#,
                r#"<option value="60">60 s</option>"#,
            )
        );
        let ru = crate::i18n::russian_html(&options);
        assert!(ru.contains(">Авто<") && ru.contains(">Выкл.<") && ru.contains(">45 с<"));
        let old = super::prebuffer_options(&input(Some("25")));
        assert!(
            old.contains(r#"<option value="20">20 s</option><option value="25" selected>25 s</option><option value="30">"#),
            "{old}"
        );
        assert!(
            super::prebuffer_options(&input(Some("0")))
                .contains(r#"<option value="0" selected>Off</option>"#)
        );
    }

    /// Permanent links are off in records and forms from before they existed;
    /// a form without the field keeps what is saved.
    #[test]
    fn permanent_links_are_off_until_chosen() {
        let old = json!({"origin": null, "ttl_minutes": 240});
        let mut settings: PlaybackSettings = serde_json::from_value(old).unwrap();
        assert!(!settings.permanent_links);
        let read = |value: Option<&str>, current: &PlaybackSettings| {
            SettingsInput {
                permanent_links: value.map(str::to_owned),
                ..SettingsInput::from(current)
            }
            .validate(current)
            .map(|settings| settings.permanent_links)
        };
        assert_eq!(read(None, &settings), Ok(false));
        assert_eq!(read(Some("on"), &settings), Ok(true));
        settings.permanent_links = true;
        assert_eq!(read(None, &settings), Ok(true));
        assert_eq!(read(Some("off"), &settings), Ok(false));
        let record = serde_json::to_value(&settings).unwrap();
        assert_eq!(record["permanent_links"], true);
        let kept: PlaybackSettings = serde_json::from_value(record).unwrap();
        assert!(kept.permanent_links);
    }

    /// About says where to donate, in Russian too.
    #[test]
    fn about_links_to_the_ways_to_donate() {
        let html = super::about(None, false);
        assert!(
            html.contains(
                r#"href="https://github.com/lieranderl/seedpipe#support-the-project" target="_blank" rel="noopener noreferrer">Ways to donate</a>"#
            ),
            "{html}"
        );
        let ru = crate::i18n::russian_html(&html);
        assert!(
            ru.contains(">Поддержать проект<")
                && ru.contains("Пожертвования идут на время разработки")
                && ru.contains(">Способы поддержать<"),
            "{ru}"
        );
    }

    /// The host's stops are counted by their dated lines, in any language, and
    /// a text without stops has no count in its header.
    #[test]
    fn the_hosts_stops_are_counted_by_their_dates() {
        let listed = "Android 14, BRAVIA\nРаботает с 2026-12-28 09:12\n\n\
                      2026-12-27 21:14 · Закрыто очисткой ТВ (TCL) · 212 МБ · в кэше\n  tguard-kill · lowSwapFree\n\
                      2026-12-26 08:03 · Приложение обновлено · на экране\n\n\
                      Это устройство закрывает Seedpipe в фоне.";
        assert_eq!(super::stops_listed(listed), 2);
        let none = "Android 14, BRAVIA\nRunning since 2026-12-28 09:12\n\nNo stops on record.";
        assert_eq!(super::stops_listed(none), 0);
        let html = super::log_section("recent-stops", "Recent stops", none, 0);
        assert!(
            html.contains(">Recent stops<") && html.contains("No stops on record.</pre>"),
            "{html}"
        );
        assert!(!html.contains("entries"), "{html}");
    }

    /// A log starts collapsed under a header with its number of entries, which
    /// reads in every language; its lines are escaped, and an empty log has no
    /// section.
    #[test]
    fn a_log_section_starts_collapsed_with_its_count() {
        assert_eq!(
            super::log_section("previous-run", "Previous run", "", 0),
            ""
        );
        for label in ["Recent stops", "Recent warnings", "Previous run"] {
            let html = super::log_section("log", label, "-1m WARN <b>\n-2m NOTE started", 2);
            let (header, log) = html.split_once("</summary>").unwrap();
            let (details, _) = header.split_once("<summary").unwrap();
            assert!(details.contains(r#"<details id="log" "#), "{html}");
            assert!(!details.contains(" open"), "{html}");
            assert!(
                header.contains(label) && header.contains(">2 entries<"),
                "{html}"
            );
            assert!(
                log.contains("-1m WARN &lt;b&gt;\n-2m NOTE started</pre>"),
                "{html}"
            );
            assert_eq!(crate::i18n::untranslated(&html, &[]), Vec::<String>::new());
        }
        let count = |entries| {
            crate::i18n::russian_html(&super::log_section("log", "Previous run", "x", entries))
        };
        for (entries, text) in [(1, "1 запись"), (3, "3 записи"), (40, "40 записей")]
        {
            assert!(count(entries).contains(&format!(">{text}<")), "{text}");
        }
    }

    /// The About section's Updates row says what the check last found.
    #[test]
    fn the_updates_row_shows_each_state() {
        let status = |enabled: bool,
                      latest: Option<&str>,
                      available: bool,
                      checked: Option<u64>,
                      error: Option<&str>| {
            json!({
                "enabled": enabled,
                "latest": latest,
                "available": available,
                "url": latest.map(crate::update::release_url),
                "checked_at_unix_ms": checked,
                "error": error,
            })
        };
        let now = 1_000_000;
        // Every state reads in Russian too.
        let rows = [
            status(false, None, false, None, None),
            status(true, Some("9.0.0"), true, Some(now * 1000), None),
            status(
                true,
                None,
                false,
                Some(now * 1000),
                Some("GitHub's answer is too large"),
            ),
            status(
                true,
                None,
                false,
                Some(now * 1000),
                Some("GitHub answered 503"),
            ),
            status(true, None, false, None, None),
            status(true, Some("0.0.1"), false, Some(now * 1000), None),
            status(true, Some("0.0.1"), false, Some((now - 120) * 1000), None),
            status(true, Some("0.0.1"), false, Some((now - 3600) * 1000), None),
            status(
                true,
                Some("0.0.1"),
                false,
                Some((now - 5 * 86400) * 1000),
                None,
            ),
        ];
        for row in rows {
            let html = super::updates(&row, now, true);
            assert_eq!(
                crate::i18n::untranslated(&html, &["seedpipe"]),
                Vec::<String>::new(),
                "{html}"
            );
        }
        let failed = super::updates(
            &status(
                true,
                None,
                false,
                None,
                Some("GitHub's answer is too large"),
            ),
            now,
            true,
        );
        assert_eq!(
            crate::i18n::russian_html(&failed),
            "<span>Последняя проверка не удалась: Ответ GitHub слишком большой</span>"
        );
        let ago = super::updates(
            &status(
                true,
                Some("0.0.1"),
                false,
                Some((now - 3 * 3600) * 1000),
                None,
            ),
            now,
            true,
        );
        assert!(
            crate::i18n::russian_html(&ago).contains("Проверено 3 часа назад."),
            "{ago}"
        );
        assert_eq!(
            super::updates(
                &status(false, Some("9.0.0"), false, Some(now * 1000), None),
                now,
                true
            ),
            r##"<span>Off. Turn it on in</span> <a class="link" href="#daemon-settings-heading">Network &amp; cache</a>."##
        );
        assert_eq!(
            super::updates(
                &status(
                    true,
                    Some("9.0.0"),
                    true,
                    Some(now * 1000),
                    Some("GitHub answered 503")
                ),
                now,
                true
            ),
            r#"<span>seedpipe <span class="font-mono" translate="no">9.0.0</span> is available.</span> <a class="link" href="https://github.com/lieranderl/seedpipe/releases/tag/v9.0.0" target="_blank" rel="noopener noreferrer">What's new</a>"#
        );
        assert_eq!(
            super::updates(
                &status(
                    true,
                    None,
                    false,
                    Some(now * 1000),
                    Some("GitHub's <answer>")
                ),
                now,
                true
            ),
            "<span>The last check failed: GitHub&#39;s &lt;answer&gt;</span>"
        );
        assert_eq!(
            super::updates(&status(true, None, false, None, None), now, true),
            "<span>Not checked yet.</span>"
        );
        // Off, and set at launch or without saved settings: no pointer to a
        // switch that cannot turn it on.
        assert_eq!(
            super::updates(&status(false, None, false, None, None), now, false),
            "<span>Off.</span>"
        );
        let checked = |ago: u64| {
            super::updates(
                &status(true, Some("0.0.1"), false, Some((now - ago) * 1000), None),
                now,
                true,
            )
        };
        assert_eq!(
            checked(5),
            "<span>Up to date.</span> <span>Checked just now.</span>"
        );
        assert_eq!(
            checked(60),
            "<span>Up to date.</span> <span>Checked 1 minute ago.</span>"
        );
        assert_eq!(
            checked(3 * 3600 + 5),
            "<span>Up to date.</span> <span>Checked 3 hours ago.</span>"
        );
        assert_eq!(
            checked(2 * 86400),
            "<span>Up to date.</span> <span>Checked 2 days ago.</span>"
        );
    }
}
