#![no_main]

use libfuzzer_sys::fuzz_target;
use seedpipe_httpd::{RangeReq, parse_range};

// The `Range` header parser. Input: an 8-byte little-endian representation
// length, then the header value. A partial answer must lie inside the body.
fuzz_target!(|data: &[u8]| {
    let Some((len, header)) = data.split_first_chunk::<8>() else {
        return;
    };
    let len = u64::from_le_bytes(*len);
    let Ok(header) = std::str::from_utf8(header) else {
        return;
    };
    match parse_range(header, len) {
        RangeReq::Partial { start, end } => {
            assert!(start <= end && end < len, "{start}..={end} of {len}");
        }
        RangeReq::Unsatisfiable => assert!(header.trim().starts_with("bytes=")),
        RangeReq::Full => {}
    }
});
