//! **Support Seedpipe** in the settings: the ways to donate, as the README's
//! "Support the project" and the TV apps list them. Crypto goes by the README
//! itself: an installed program keeps what it was built with, and a transfer to
//! an address no longer in use is lost.

use std::fmt::Write as _;

use qrcodegen::{QrCode, QrCodeEcc, QrSegment, Version};

use super::icons;
use crate::i18n::Lang;

/// A way to donate: its name, who it is for, and its address. The names of
/// services are not translated.
struct Method {
    name: &'static str,
    hint: &'static str,
    url: &'static str,
}

const KO_FI: Method = Method {
    name: r#"<span translate="no">Ko-fi</span>"#,
    hint: "Does not take Russian bank cards.",
    url: "https://ko-fi.com/Y7A52CL4UC",
};
const YOOMONEY: Method = Method {
    name: r#"<span translate="no">ЮMoney</span>"#,
    hint: "Russian bank cards and ЮMoney wallets, in roubles.",
    url: "https://yoomoney.ru/fundraise/1M7MNPHO2G2.261217",
};
const CRYPTO: Method = Method {
    name: "Crypto",
    hint: "USDT, USDC or BTC. Opens the page with the addresses.",
    url: "https://github.com/lieranderl/seedpipe#support-the-project",
};

/// The ways to donate: a link each, and where the screen is not a phone's own
/// its QR code for one. The likeliest to work for the reader comes first.
pub(super) fn section(lang: Lang) -> String {
    let methods = if lang == Lang::Ru {
        [YOOMONEY, KO_FI, CRYPTO]
    } else {
        [KO_FI, YOOMONEY, CRYPTO]
    };
    let mut html =
        String::from(r#"<ul class="grid grid-cols-[repeat(auto-fit,minmax(13rem,1fr))] gap-3">"#);
    for (index, Method { name, hint, url }) in methods.into_iter().enumerate() {
        let button = if index == 0 { "btn btn-primary" } else { "btn" };
        let _ = write!(
            html,
            r#"
  <li class="flex flex-col gap-3 rounded-box border border-base-300 p-4">{code}
    <a class="{button}" href="{url}" target="_blank" rel="noopener noreferrer">{name} {external}</a>
    <p class="text-sm text-base-content/75">{hint}</p>
  </li>"#,
            code = qr(url),
            external = icons::icon(icons::EXTERNAL, 16, false),
        );
    }
    html.push_str("\n</ul>");
    html
}

/// `text` as a QR code, 4 px a module with a light border of 4 modules, or
/// nothing should it not fit one. Version 4 (33 modules) at least, which holds
/// every address above: the codes have one size. The link beside it says the
/// same, so it is decorative.
fn qr(text: &str) -> String {
    let Ok(code) = QrCode::encode_segments_advanced(
        &QrSegment::make_segments(text),
        QrCodeEcc::Medium,
        Version::new(4),
        Version::MAX,
        None,
        true,
    ) else {
        return String::new();
    };
    let modules = code.size();
    // Each row's dark stretches, as strokes one module thick.
    let mut path = String::new();
    for y in 0..modules {
        let mut x = 0;
        while x < modules {
            let start = x;
            while code.get_module(x, y) {
                x += 1;
            }
            if x > start {
                let _ = write!(path, "M{start} {y}h{}", x - start);
            }
            x += 1;
        }
    }
    let side = modules + 8;
    format!(
        r##"
    <svg class="hidden self-center rounded-field bg-white sm:block" width="{px}" height="{px}" viewBox="-4 -4.5 {side} {side}" shape-rendering="crispEdges" aria-hidden="true"><path stroke="#000" d="{path}"/></svg>"##,
        px = side * 4,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The console and the README lead to the same places.
    #[test]
    fn the_readmes_list_every_address() {
        let english = include_str!("../../../../README.md");
        for readme in [english, include_str!("../../../../README.ru.md")] {
            for url in [KO_FI.url, YOOMONEY.url] {
                assert!(readme.contains(&format!("({url})")), "{url}");
            }
        }
        assert!(english.contains("\n## Support the project\n"));
        assert!(
            CRYPTO
                .url
                .ends_with("/lieranderl/seedpipe#support-the-project")
        );
    }

    #[test]
    fn russian_starts_with_yoomoney() {
        let order = |lang| {
            let html = section(lang);
            html.find(YOOMONEY.url) < html.find(KO_FI.url)
        };
        assert_eq!([Lang::Ru, Lang::En].map(order), [true, false]);
    }

    /// A link and a code each, with the names of the services as they are.
    #[test]
    fn every_way_has_a_link_and_a_code() {
        let html = section(Lang::En);
        for way in [KO_FI, YOOMONEY, CRYPTO] {
            let link = format!(
                r#"href="{}" target="_blank" rel="noopener noreferrer">{} <svg"#,
                way.url, way.name
            );
            assert!(html.contains(&link), "{html}");
        }
        let code = r##"viewBox="-4 -4.5 41 41" shape-rendering="crispEdges" aria-hidden="true"><path stroke="#000" d="M0 0h7"##;
        assert_eq!(html.matches(code).count(), 3, "{html}");
        let ru = crate::i18n::russian_html(&html);
        assert!(
            ru.contains(">Криптовалюта <svg")
                && ru.contains(">Не принимает карты российских банков.<")
                && ru.contains(r#"<span translate="no">Ko-fi</span>"#),
            "{ru}"
        );
        assert_eq!(
            crate::i18n::untranslated(&html, &["USDT", "USDC", "BTC"]),
            Vec::<String>::new()
        );
    }
}
