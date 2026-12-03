#![no_main]

use libfuzzer_sys::fuzz_target;
use librqbit_sha1_wrapper::{ISha1, Sha1};
use seedpipe_wire::{Id20, MetadataAssembler};

fuzz_target!(|data: &[u8]| {
    let [index, split, payload @ ..] = data else {
        return;
    };
    if payload.is_empty() || payload.len() > 65_536 {
        return;
    }
    let mut sha1 = Sha1::new();
    sha1.update(payload);
    let length = payload.len() as u32;
    let mut assembler = MetadataAssembler::new(Id20::new(sha1.finish()), length)
        .expect("length is within the metadata limit");
    let split = usize::from(*split).min(payload.len());
    let _ = assembler.insert(u32::from(*index), &payload[..split]);
    let mut accepted = true;
    for (piece, block) in payload.chunks(16_384).enumerate().rev() {
        accepted &= assembler.insert(piece as u32, block).is_ok();
    }
    if accepted && let Ok(metadata) = assembler.finish() {
        assert_eq!(metadata, payload);
    }
});
