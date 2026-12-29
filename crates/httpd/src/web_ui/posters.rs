//! The console's poster search ([`crate::posters`]): **Find poster and title** in the Add
//! and Edit dialogs, and the TMDB key on the Settings page.

use axum::{
    Form, Json,
    extract::{Path, State, rejection::FormRejection, rejection::JsonRejection},
    http::HeaderMap,
    response::Response,
};
use serde::Deserialize;

use super::{Ui, actions, views};
use crate::{
    api,
    i18n::Lang,
    posters::{Fields, IMAGES, Poster, PosterSearch, Wanted, link_name, parse_tmdb_key},
    release::this_year,
};

// ------------------------------------------------------------------ the dialogs

/// The dialog a search belongs to: the prefix of its element ids.
#[derive(Clone, Copy)]
pub(super) enum Dialog {
    Add,
    Edit,
}

impl Dialog {
    const fn id(self) -> &'static str {
        match self {
            Self::Add => "add",
            Self::Edit => "edit",
        }
    }
}

/// The Find poster and title button and the place for its results, below the Poster URL
/// field; nothing without a key. `action` is where the button posts the form's
/// fields to, a chosen file as its name only.
pub(super) fn finder(dialog: Dialog, action: &str, enabled: bool) -> String {
    if !enabled {
        return String::new();
    }
    let id = dialog.id();
    format!(
        r#"<div class="flex min-w-0 flex-col gap-2 sm:col-span-2">
      <button id="{id}-find-poster" class="btn btn-sm self-start" type="button" data-indicator:_finding data-attr:disabled="$_finding"
              data-on:click="@post('{action}', {{payload: Object.fromEntries([...new FormData(el.form)].map(([k, v]) =&gt; [k, v.name ?? v])), retryMaxCount: 0}})"
              data-text="$_finding ? 'Searching…' : 'Find poster and title'">Find poster and title</button>
      {}
    </div>"#,
        results(dialog, "")
    )
}

fn results(dialog: Dialog, content: &str) -> String {
    format!(
        r#"<div id="{}-posters" class="min-w-0 empty:hidden" aria-live="polite">{content}</div>"#,
        dialog.id()
    )
}

/// The posters to choose from. Choosing one fills in the form's Poster URL and,
/// unless that is turned off, its Title; nothing is saved until the form is.
fn choices(dialog: Dialog, wanted: &Wanted, found: &[Poster]) -> String {
    // The switch has no name, so the form does not send it.
    let mut list = format!(
        r#"<p class="mb-2 text-xs text-base-content/75">Choose a poster. Results from TMDB.</p>
<label class="mb-2 flex items-center gap-2 text-sm"><input id="{id}-fill-title" class="toggle toggle-primary" type="checkbox" checked><span>Fill in the title too</span></label>
<ul class="flex gap-3 overflow-x-auto p-1">"#,
        id = dialog.id()
    );
    for poster in found {
        let title = views::escape(&poster.title);
        let year = poster.year.map(|y| y.to_string()).unwrap_or_default();
        list.push_str(&format!(
            r#"<li class="w-20 shrink-0"><button type="button" class="w-full cursor-pointer rounded-field text-left aria-pressed:outline-2 aria-pressed:outline-offset-2 aria-pressed:outline-primary" aria-pressed="false" data-url="{IMAGES}/w500{path}" data-title="{suggested}"
  data-on:click="const field = el.form.elements.poster_url; field.value = el.dataset.url; field.dispatchEvent(new Event('change')); if (el.dataset.title &amp;&amp; document.getElementById('{id}-fill-title').checked) el.form.elements.title.value = el.dataset.title; el.closest('ul').querySelectorAll('button').forEach((b) =&gt; b.setAttribute('aria-pressed', b === el))"><img src="{IMAGES}/w185{path}" alt="" loading="lazy" referrerpolicy="no-referrer" class="h-28 w-20 rounded-field bg-base-300 object-cover"><span class="mt-1 line-clamp-2 text-xs" translate="no">{title}</span><span class="text-xs text-base-content/70">{year}</span></button></li>"#,
            path = views::escape(&poster.path),
            suggested = views::escape(&wanted.title_from(poster)),
            id = dialog.id(),
        ));
    }
    list.push_str("</ul>");
    results(dialog, &list)
}

fn problem(dialog: Dialog, text: &str) -> String {
    results(
        dialog,
        &format!(
            r#"<p class="text-sm text-error" role="alert">{}</p>"#,
            views::escape(text)
        ),
    )
}

/// `POST /ui/posters` and `/ui/torrents/{ih}/posters`: search for what the Add
/// dialog holds, or a torrent's Edit dialog.
pub(super) async fn search(
    State(ui): State<Ui>,
    ih: Option<Path<String>>,
    headers: HeaderMap,
    fields: Result<Json<Fields>, JsonRejection>,
) -> Response {
    let fields = fields.map(|Json(fields)| fields).unwrap_or_default();
    let (dialog, name) = match ih {
        Some(Path(ih)) => match api::get_entry(&ui.engine, &ih) {
            Ok(entry) => (Dialog::Edit, entry.name().to_owned()),
            Err(error) => return actions::patches(problem(Dialog::Edit, error.detail()), None),
        },
        None => match link_name(&fields.link) {
            name if name.is_empty() => (Dialog::Add, fields.torrent.clone()),
            name => (Dialog::Add, name),
        },
    };
    let wanted = Wanted::of(&fields, &name, this_year());
    let found = ui.posters.find(&ui.engine, &wanted, Lang::of(&headers));
    let html = match found.await {
        Ok(found) => choices(dialog, &wanted, &found),
        Err(text) => problem(dialog, text),
    };
    actions::patches(html, None)
}

// ----------------------------------------------------------------- the settings

#[derive(Deserialize)]
pub(super) struct KeyInput {
    tmdb_key: String,
}

/// The Posters section of the Settings page. It says whether there is a key,
/// never what it is.
pub(super) fn section(posters: &PosterSearch) -> String {
    form(posters, "", false)
}

pub(super) async fn save(
    State(ui): State<Ui>,
    input: Result<Form<KeyInput>, FormRejection>,
) -> Response {
    let key = match input {
        Ok(Form(input)) => parse_tmdb_key(&input.tmdb_key),
        Err(_) => Err("Could not read the settings form.".to_owned()),
    };
    match key {
        Ok(key) => {
            store(
                &ui,
                Some(key),
                "Key saved. The Add and Edit dialogs now offer Find poster and title.",
            )
            .await
        }
        Err(error) => actions::patches(form(&ui.posters, &error, true), None),
    }
}

pub(super) async fn forget(State(ui): State<Ui>) -> Response {
    store(&ui, None, "Key removed. Poster search is off.").await
}

async fn store(ui: &Ui, key: Option<String>, done: &str) -> Response {
    let error = if ui.posters.fixed {
        // The form is disabled then; a stale page may still send it.
        "The key is set at launch, so it cannot be changed here."
    } else {
        match ui.posters.save(key).await {
            // A new form, so the key typed does not stay in the page.
            Ok(()) => return actions::replace(&form(&ui.posters, done, false)),
            Err(error) => {
                tracing::error!(%error, "could not save the TMDB key");
                "Could not save the settings. Try again."
            }
        }
    };
    actions::patches(form(&ui.posters, error, true), None)
}

fn form(posters: &PosterSearch, message: &str, failed: bool) -> String {
    let set = posters.enabled();
    let (badge, disabled, note) = if posters.fixed {
        (
            r#"<span class="badge badge-xs badge-ghost border-base-300">Set at launch</span>"#,
            " disabled",
            r#" Set by <kbd class="kbd kbd-xs">--tmdb-key</kbd> at launch, so it cannot be changed here."#,
        )
    } else {
        (
            r#"<span class="badge badge-xs badge-success badge-soft">Live</span>"#,
            "",
            "",
        )
    };
    let remove = if set && !posters.fixed {
        r#"<button type="button" class="btn btn-ghost" data-attr:disabled="$_savingKey"
            data-on:click="@delete('/ui/settings/posters', {retryMaxCount: 0})">Remove key</button>"#
    } else {
        ""
    };
    include_str!("assets/poster-settings.html")
        .replace("{{badge}}", badge)
        .replace("{{disabled}}", disabled)
        .replace("{{note}}", note)
        .replace("{{remove}}", remove)
        .replace(
            "{{placeholder}}",
            if set { "A key is set" } else { "No key" },
        )
        .replace(
            "{{state}}",
            if set {
                "Poster search is on."
            } else {
                "Poster search is off until you add a key."
            },
        )
        .replace("{{message}}", &views::message(message, failed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::posters::{BAD_KEY, BUSY, FAILED, NO_KEY, NO_TITLE, NOTHING, REFUSED, UNREACHABLE};

    const KEY: &str = "0123456789abcdef0123456789ABCDEF";

    /// Every message and the results read in each language, and no page shows
    /// the key.
    #[tokio::test]
    async fn the_search_speaks_every_language() {
        let on = PosterSearch::load(Some(KEY.into()), None).await;
        let off = PosterSearch::load(None, None).await;
        let mut free = on.clone();
        free.fixed = false;
        let mut html: Vec<String> = [
            BAD_KEY,
            NO_KEY,
            NO_TITLE,
            NOTHING,
            REFUSED,
            BUSY,
            UNREACHABLE,
            FAILED,
        ]
        .into_iter()
        .map(|text| problem(Dialog::Add, text))
        .collect();
        for text in [
            "Key saved. The Add and Edit dialogs now offer Find poster and title.",
            "Key removed. Poster search is off.",
            "The key is set at launch, so it cannot be changed here.",
        ] {
            html.push(form(&free, text, false));
        }
        html.push(section(&on));
        html.push(section(&off));
        html.push(finder(Dialog::Edit, "/ui/x", true));
        html.push(choices(
            Dialog::Edit,
            &Wanted::of(&Fields::default(), "x", 2026),
            &[Poster {
                title: "<b>Film</b>".into(),
                year: Some(2010),
                series: false,
                path: "/a.jpg".into(),
            }],
        ));
        for html in &html {
            assert!(!html.contains(KEY), "{html}");
            assert!(!html.contains("{{"), "{html}");
            assert_eq!(
                crate::i18n::untranslated(html, &["TMDB", "--tmdb-key"]),
                Vec::<String>::new()
            );
        }
        assert!(html.iter().all(|html| !html.contains("<b>Film")));
        assert_eq!(finder(Dialog::Add, "/ui/posters", false), "");
        // A browser lowercases attribute names, so a signal named in one is
        // written in kebab case: `_saving-key` for `$_savingKey`.
        for html in &html {
            for name in html.split(" data-").skip(1) {
                let name = name.split('=').next().unwrap_or_default();
                assert_eq!(name, name.to_lowercase(), "{html}");
            }
        }
    }

    /// Through the console's routes: the Add dialog searches by its link's name,
    /// the Edit dialog by its torrent's.
    #[tokio::test]
    async fn both_dialogs_search() {
        use std::sync::{Arc, PoisonError};

        use axum::{Extension, Router, http::header};
        use tower::ServiceExt;

        let engine = seedpipe_engine::Engine::start(seedpipe_engine::EngineConfig {
            // The stand-in is on loopback.
            fetch_private: true,
            ..seedpipe_engine::EngineConfig::default()
        })
        .await;
        let mut torrent = b"d4:infod6:lengthi1048576e4:name20:Sintel.2010.720p.mkv12:piece lengthi262144e6:pieces80:".to_vec();
        torrent.extend_from_slice(&[7; 80]);
        torrent.extend_from_slice(b"ee");
        let meta = seedpipe_engine::Meta::from_torrent(&torrent).expect("valid torrent");
        let entry = engine
            .add(meta, seedpipe_engine::AddOptions::default())
            .expect("added");
        let (api, asked) = crate::posters::tests::tmdb(
            200,
            r#"{"media_type":"movie","title":"Film","poster_path":"/a.jpg"}"#,
        )
        .await;
        let options = super::super::WebUiOptions {
            posters: Some(crate::posters::tests::asking(api).await),
            ..Default::default()
        };
        let auth = Arc::new(crate::TokenAuth::new("k"));
        let app = super::super::with_web_ui(Router::new(), engine.clone(), auth, options)
            .await
            .expect("the console")
            .layer(Extension(crate::auth::LoopbackPeer(true)));
        let post = |path: String, body: &'static str| {
            let request = axum::http::Request::post(path)
                .header(header::HOST, "127.0.0.1:7373")
                .header(header::ORIGIN, "http://127.0.0.1:7373")
                .header(header::CONTENT_TYPE, "application/json")
                .header("datastar-request", "true")
                .body(axum::body::Body::from(body))
                .expect("request");
            let app = app.clone();
            async move {
                let response = app.oneshot(request).await.expect("infallible");
                let body = axum::body::to_bytes(response.into_body(), 1 << 20).await;
                String::from_utf8_lossy(&body.expect("body")).into_owned()
            }
        };
        let last = || {
            let asked = asked.lock().unwrap_or_else(PoisonError::into_inner);
            asked.last().cloned().unwrap_or_default()
        };

        let add = r#"{"link":"magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&dn=Cosmos.2012.720p.mkv","torrent":"","title":"","original_title":"","category":"none"}"#;
        let html = post("/ui/posters".to_owned(), add).await;
        assert!(html.contains(r#"id="add-posters""#), "{html}");
        assert!(html.contains("/w500/a.jpg"), "{html}");
        assert!(last().contains("query=Cosmos&"), "{}", last());

        let edit = r#"{"link":"","torrent":"","title":"","original_title":"","category":"none"}"#;
        let path = |ih: &str| format!("/ui/torrents/{ih}/posters");
        let html = post(path(&entry.info_hash().as_string()), edit).await;
        assert!(html.contains(r#"id="edit-posters""#), "{html}");
        assert!(html.contains("/w500/a.jpg"), "{html}");
        assert!(last().contains("query=Sintel&"), "{}", last());

        let html = post(path(&"0".repeat(40)), edit).await;
        assert!(html.contains(r#"id="edit-posters""#), "{html}");
        assert!(html.contains(r#"role="alert""#), "{html}");
        engine.shutdown().await;
    }
}
