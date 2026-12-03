#![no_main]

use libfuzzer_sys::fuzz_target;
use librqbit_core::magnet::Magnet;
use librqbit_sha1_wrapper::{ISha1, Sha1};
use seedpipe_engine::{Id20, Meta};

// seedpipe's own ingestion paths: a `.torrent` upload, and an info dictionary
// fetched for a magnet (its hash matches, so it is parsed rather than rejected).
fuzz_target!(|data: &[u8]| {
    let _ = Meta::from_torrent(data);
    let mut sha1 = Sha1::new();
    sha1.update(data);
    let _ = Meta::from_info(Id20::new(sha1.finish()), data, Vec::new());
    if let Ok(text) = std::str::from_utf8(data) {
        let _ = Magnet::parse(text);
    }
});
