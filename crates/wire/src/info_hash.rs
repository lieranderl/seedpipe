//! Info hashes from outside: links, URLs and DLNA requests.

use std::str::FromStr;

use librqbit_core::Id20;

/// The v1 info hash in `text`: 40 hex digits, or 32 characters of base32.
///
/// Always use this for text from outside, never `Id20`'s own parser: that one
/// panics on 32 characters of valid base32 that hold fewer than 20 bytes. Only
/// padding (`=`) makes them hold fewer, and a whole hash has none.
pub fn parse_info_hash(text: &str) -> Option<Id20> {
    if text.contains('=') {
        return None;
    }
    Id20::from_str(text).ok()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn hex_and_base32_are_the_same_hash() {
        let hex = parse_info_hash("cfe1119f0123456789abcdef0123456789abcdef").unwrap();
        let base32 = parse_info_hash("Z7QRDHYBENCWPCNLZXXQCI2FM6E2XTPP").unwrap();
        assert_eq!(hex, base32);
    }

    #[test]
    fn padded_base32_is_no_hash() {
        for bad in [
            // Found by the metainfo fuzz target: 17 bytes.
            "A55555Y=555555Y=555555Y=55555555",
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
            "AA======AA======AA======AA======",
            "================================",
            "",
            "zz",
        ] {
            assert_eq!(parse_info_hash(bad), None, "{bad:?}");
        }
    }
}
