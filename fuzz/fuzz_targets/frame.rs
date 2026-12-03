#![no_main]

use libfuzzer_sys::fuzz_target;
use seedpipe_wire::{Control, FrameHeader, Handshake, decode_control, inspect_frame};

fuzz_target!(|data: &[u8]| {
    if let Ok(Some(header)) = inspect_frame(data) {
        match header {
            FrameHeader::KeepAlive => assert!(decode_control(&data[..4]).is_ok()),
            FrameHeader::Control { body_len, .. } => {
                if let Some(frame) = data.get(..4 + body_len as usize)
                    && let Ok(Control::Fast(fast)) = decode_control(frame)
                {
                    assert_eq!(fast.encode().as_ref(), frame);
                }
            }
            FrameHeader::Piece(piece) => assert!((1..=16_384).contains(&piece.len)),
        }
    }
    if let Some(bytes) = data.get(..68).and_then(|bytes| bytes.try_into().ok()) {
        let _ = Handshake::decode(bytes);
    }
});
