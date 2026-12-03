//! Pairing a phone with the web console (DESIGN §11, "Pairing"): the console's
//! LAN address with a one-time code in its fragment, as a terminal QR code.
//! `serve` prints one at startup when its console is on the LAN, and
//! `seedpipe pair` asks a running daemon for another.

use std::net::{IpAddr, SocketAddr};

use qrcodegen::{QrCode, QrCodeEcc};

/// Modules of light border around the code; scanners want some, and two keep
/// it small enough for an 80×24 terminal.
const QUIET: i32 = 2;

/// The page a phone opens to pair: the code rides in the fragment, which the
/// browser never sends, and the sign-in page's script submits it. `pinned`
/// adds the port and certificate fingerprint (hex) of a self-signed HTTPS
/// listener, for an app that redeems the code there instead.
pub(crate) fn console_url(
    ip: IpAddr,
    port: u16,
    code: &str,
    pinned: Option<(u16, &str)>,
) -> String {
    let mut url = format!("http://{}/ui#code={code}", SocketAddr::new(ip, port));
    if let Some((port, fingerprint)) = pinned {
        url.push_str(&format!("&https={port}&fp={fingerprint}"));
    }
    url
}

/// `text` as a QR code in half-block characters, two module rows per line.
/// With `color`, dark modules are black on a white field, whatever the
/// terminal's colours; without, light modules are drawn as blocks, which
/// reads right on the usual dark background.
pub(crate) fn qr(text: &str, color: bool) -> Option<String> {
    let code = QrCode::encode_text(text, QrCodeEcc::Low).ok()?;
    let size = code.size();
    // Out of range is light: the quiet zone.
    let dark = |x: i32, y: i32| code.get_module(x, y);
    let mut out = String::new();
    for y in (-QUIET..size + QUIET).step_by(2) {
        if color {
            out.push_str("\x1b[30;107m");
        }
        for x in -QUIET..size + QUIET {
            let (top, bottom) = (dark(x, y), dark(x, y + 1));
            let (top, bottom) = if color {
                (top, bottom)
            } else {
                (!top, !bottom)
            };
            out.push(match (top, bottom) {
                (true, true) => '█',
                (true, false) => '▀',
                (false, true) => '▄',
                (false, false) => ' ',
            });
        }
        if color {
            out.push_str("\x1b[0m");
        }
        out.push('\n');
    }
    Some(out)
}

/// What `serve` and `seedpipe pair` show: the QR code (to a terminal only),
/// the address and the code to type instead.
pub(crate) fn show(url: &str, code: &str, expires_in_secs: u64, qr_to_terminal: bool) -> String {
    let mut out = String::new();
    if qr_to_terminal && let Some(qr) = qr(url, crate::status::color()) {
        out.push_str(&qr);
    }
    out.push_str(&format!(
        "Scan to pair a phone, or open {} and type the code {code} (one use, {} minutes).\n",
        url.split_once('#').map_or(url, |(page, _)| page),
        expires_in_secs.div_ceil(60)
    ));
    out
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use super::*;

    #[test]
    fn console_urls_carry_the_code_in_the_fragment() {
        let ip: IpAddr = "192.168.1.5".parse().unwrap_or(Ipv4Addr::LOCALHOST.into());
        assert_eq!(
            console_url(ip, 7373, "ABCD-EFGH", None),
            "http://192.168.1.5:7373/ui#code=ABCD-EFGH"
        );
        assert_eq!(
            console_url(ip, 7373, "ABCD-EFGH", Some((8443, "ab01"))),
            "http://192.168.1.5:7373/ui#code=ABCD-EFGH&https=8443&fp=ab01"
        );
        let ip: IpAddr = "fd00::5".parse().unwrap_or(Ipv4Addr::LOCALHOST.into());
        assert_eq!(
            console_url(ip, 80, "X", None),
            "http://[fd00::5]:80/ui#code=X"
        );
    }

    #[test]
    fn qr_codes_are_square_with_a_quiet_zone() {
        let url = "http://192.168.100.200:65535/ui#code=ABCD-EFGH";
        let plain = qr(url, false).unwrap_or_default();
        let lines: Vec<&str> = plain.lines().collect();
        // Version 3 (29 modules) holds this URL at level L.
        let side = 29 + 2 * QUIET as usize;
        assert!(lines.iter().all(|line| line.chars().count() == side));
        assert_eq!(lines.len(), side.div_ceil(2));
        // The quiet zone is light: full blocks on a dark terminal.
        assert!(lines[0].chars().all(|c| c == '█'));
        let colored = qr(url, true).unwrap_or_default();
        assert!(colored.starts_with("\x1b[30;107m"));
        assert!(colored.lines().all(|line| line.ends_with("\x1b[0m")));
    }

    #[test]
    fn the_hint_names_the_page_without_the_code() {
        let text = show(
            "http://10.0.0.7:7373/ui#code=ABCD-EFGH",
            "ABCD-EFGH",
            300,
            false,
        );
        assert_eq!(
            text,
            "Scan to pair a phone, or open http://10.0.0.7:7373/ui and type the code ABCD-EFGH (one use, 5 minutes).\n"
        );
    }
}
