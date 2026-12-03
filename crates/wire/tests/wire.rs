#![allow(clippy::unwrap_used)]

use seedpipe_wire::{
    Capabilities, Control, FastMessage, Frame, FrameReader, Handshake, Id20, Role, WireError,
    handshake,
};
use std::time::Duration;
use tokio::io::{AsyncWriteExt, duplex};

#[tokio::test]
async fn fragmented_piece_then_control() {
    let (mut sender, receiver) = duplex(8);
    let send = async move {
        let piece = [0, 0, 0, 12, 7, 0, 0, 0, 4, 0, 0, 64, 0, 9, 8, 7];
        let have = [0, 0, 0, 5, 4, 0, 0, 0, 9];
        for part in piece.into_iter().chain(have) {
            sender.write_all(&[part]).await.unwrap();
        }
    };
    let receive = async move {
        let mut reader = FrameReader::new(receiver);
        let Frame::Piece(header) = reader.next().await.unwrap() else {
            panic!("expected Piece")
        };
        assert_eq!((header.index, header.begin, header.len), (4, 16_384, 3));
        let mut dest = [0; 3];
        reader.read_piece_into(&mut dest).await.unwrap();
        assert_eq!(dest, [9, 8, 7]);
        assert!(matches!(
            reader.next().await.unwrap(),
            Frame::Control(Control::Base(seedpipe_wire::Message::Have(9)))
        ));
    };
    tokio::join!(send, receive);
}

#[tokio::test]
async fn oversize_frame_is_rejected_before_reading_body() {
    let (mut sender, receiver) = duplex(4);
    sender.write_all(&u32::MAX.to_be_bytes()).await.unwrap();
    let mut reader = FrameReader::new(receiver);
    assert!(matches!(
        reader.next().await,
        Err(WireError::FrameTooLarge(_))
    ));
    assert!(matches!(reader.next().await, Err(WireError::Poisoned)));
}

#[tokio::test]
async fn fast_message_and_keepalive_roundtrip() {
    let (mut sender, receiver) = duplex(32);
    let expected = FastMessage::AllowedFast(80);
    sender.write_all(expected.encode().as_ref()).await.unwrap();
    sender.write_all(&[0; 4]).await.unwrap();
    let mut reader = FrameReader::new(receiver);
    assert!(
        matches!(reader.next().await.unwrap(), Frame::Control(Control::Fast(message)) if message == expected)
    );
    assert!(matches!(
        reader.next().await.unwrap(),
        Frame::Control(Control::Base(seedpipe_wire::Message::KeepAlive))
    ));
}

fn local(id: u8) -> Handshake {
    Handshake::new(
        Id20::new([1; 20]),
        Id20::new([id; 20]),
        Capabilities {
            extended: true,
            fast: true,
            dht: true,
        },
    )
}

#[tokio::test]
async fn inbound_and_outbound_handshake() {
    let (left, right) = duplex(8);
    let client = local(2);
    let server = local(3);
    let (a, b) = tokio::join!(
        handshake(left, &client, Role::Outbound),
        handshake(right, &server, Role::Inbound)
    );
    assert_eq!(a.unwrap().1, local(3));
    assert_eq!(b.unwrap().1, local(2));
}

#[tokio::test(start_paused = true)]
async fn handshake_deadline() {
    let (stream, muted) = duplex(68);
    let started = tokio::time::Instant::now();
    let result = handshake(stream, &local(2), Role::Outbound).await;
    assert!(matches!(result, Err(WireError::HandshakeTimeout)));
    assert_eq!(started.elapsed(), Duration::from_secs(8));
    drop(muted);
}

#[tokio::test(start_paused = true)]
async fn quiet_peer_is_not_a_timeout() {
    let (mut sender, receiver) = duplex(64);
    let mut reader = FrameReader::new(receiver);
    let send = async move {
        tokio::time::sleep(Duration::from_secs(300)).await;
        sender.write_all(&[0, 0, 0, 1, 2]).await.unwrap();
        sender
    };
    let (frame, _sender) = tokio::join!(reader.next(), send);
    assert!(matches!(
        frame.unwrap(),
        Frame::Control(Control::Base(seedpipe_wire::Message::Interested))
    ));
}

#[tokio::test(start_paused = true)]
async fn cancelled_wait_keeps_the_reader_usable() {
    let (mut sender, receiver) = duplex(64);
    let mut reader = FrameReader::new(receiver);
    assert!(
        tokio::time::timeout(Duration::from_secs(1), reader.next())
            .await
            .is_err()
    );
    // Cancel again with half a frame buffered; the retry resumes the same frame.
    sender.write_all(&[0, 0, 0, 5, 4, 0]).await.unwrap();
    assert!(
        tokio::time::timeout(Duration::from_secs(1), reader.next())
            .await
            .is_err()
    );
    sender.write_all(&[0, 0, 9]).await.unwrap();
    assert!(matches!(
        reader.next().await.unwrap(),
        Frame::Control(Control::Base(seedpipe_wire::Message::Have(9)))
    ));
}

#[tokio::test(start_paused = true)]
async fn started_frame_must_finish_within_the_message_deadline() {
    let (mut sender, receiver) = duplex(64);
    let mut reader = FrameReader::new(receiver);
    sender.write_all(&[0, 0]).await.unwrap();
    assert!(matches!(
        reader.next().await,
        Err(WireError::MessageTimeout)
    ));
    assert!(matches!(reader.next().await, Err(WireError::Poisoned)));
}

#[tokio::test(start_paused = true)]
async fn piece_payload_deadline_starts_with_the_frame() {
    let (mut sender, receiver) = duplex(64);
    let mut reader = FrameReader::new(receiver);
    let send = async move {
        tokio::time::sleep(Duration::from_secs(29)).await;
        sender
            .write_all(&[0, 0, 0, 12, 7, 0, 0, 0, 1, 0, 0, 0, 0])
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_secs(5)).await;
        sender.write_all(&[1, 2, 3]).await.unwrap();
        sender
    };
    let receive = async {
        let Frame::Piece(header) = reader.next().await.unwrap() else {
            panic!("expected Piece")
        };
        assert_eq!(header.len, 3);
        let mut dest = [0; 3];
        reader.read_piece_into(&mut dest).await.unwrap();
        dest
    };
    let (dest, _sender) = tokio::join!(receive, send);
    assert_eq!(dest, [1, 2, 3]);
}

/// Time the caller spends before reading a payload (a rate limit's wait) does not
/// count against the peer's message deadline once it is deferred.
#[tokio::test(start_paused = true)]
async fn a_deferred_piece_deadline_allows_the_callers_wait() {
    let (mut sender, receiver) = duplex(64);
    let mut reader = FrameReader::new(receiver);
    sender
        .write_all(&[0, 0, 0, 12, 7, 0, 0, 0, 1, 0, 0, 0, 0, 1, 2, 3])
        .await
        .unwrap();
    let Frame::Piece(header) = reader.next().await.unwrap() else {
        panic!("expected Piece")
    };
    assert_eq!(header.len, 3);
    let waited = Duration::from_secs(45);
    tokio::time::sleep(waited).await;
    reader.defer_piece_deadline(waited);
    let mut dest = [0; 3];
    reader.read_piece_into(&mut dest).await.unwrap();
    assert_eq!(dest, [1, 2, 3]);
}

/// A peer that stops reading cannot hold a writer (and what it pins) forever:
/// the write fails after the message deadline and poisons the writer.
#[tokio::test(start_paused = true)]
async fn a_write_to_a_peer_that_stops_reading_times_out() {
    let info_hash = Id20::new([9; 20]);
    let caps = Capabilities::default();
    let (ours, theirs) = duplex(1024);
    let (local, remote) = (
        Handshake::new(info_hash, Id20::new([1; 20]), caps),
        Handshake::new(info_hash, Id20::new([2; 20]), caps),
    );
    let (ours, theirs) = tokio::join!(
        seedpipe_wire::PeerConnection::open(ours, &local, Role::Outbound),
        seedpipe_wire::PeerConnection::open(theirs, &remote, Role::Inbound),
    );
    let (_reader, mut writer) = ours.unwrap().into_split();
    let _never_read = theirs.unwrap();
    let payload = vec![0u8; 64 * 1024];
    let started = tokio::time::Instant::now();
    assert!(matches!(
        writer.write(&[], &[&payload]).await,
        Err(WireError::MessageTimeout)
    ));
    assert!(started.elapsed() >= Duration::from_secs(30));
    assert!(matches!(
        writer.write(&[], &[]).await,
        Err(WireError::Poisoned)
    ));
}

/// The remote's extended handshake usually arrives after the connection is split:
/// the writer learns its ids then, and only then can send PEX (BEP 11).
#[tokio::test]
async fn a_split_writer_learns_extension_ids_late() {
    use seedpipe_wire::{
        ExtendedHello, Message,
        extended::{ExtendedMessage, PeerExtendedMessageIds, ut_pex::UtPex},
    };
    let info_hash = Id20::new([9; 20]);
    let caps = Capabilities {
        extended: true,
        ..Capabilities::default()
    };
    let (ours, theirs) = duplex(4096);
    let (local, remote) = (
        Handshake::new(info_hash, Id20::new([1; 20]), caps),
        Handshake::new(info_hash, Id20::new([2; 20]), caps),
    );
    let (ours, theirs) = tokio::join!(
        seedpipe_wire::PeerConnection::open(ours, &local, Role::Outbound),
        seedpipe_wire::PeerConnection::open(theirs, &remote, Role::Inbound),
    );
    let (_reader, mut writer) = ours.unwrap().into_split();
    let mut theirs = theirs.unwrap();
    let peer: std::net::SocketAddr = "198.51.100.7:6881".parse().unwrap();
    let pex = UtPex::from_addrs([peer].into_iter(), std::iter::empty());
    let message = Message::Extended(ExtendedMessage::UtPex(pex.as_borrowed()));
    let mut out = Vec::new();
    assert!(
        writer.encode(&message, &mut out).is_err(),
        "no ut_pex id yet"
    );
    writer.set_extensions(PeerExtendedMessageIds::my());
    ExtendedHello {
        pex: true,
        reqq: 32,
        client: "test",
        ..ExtendedHello::default()
    }
    .encode(&mut out);
    writer.encode(&message, &mut out).unwrap();
    writer.write(&out, &[]).await.unwrap();
    let Frame::Control(Control::Base(Message::Extended(ExtendedMessage::Handshake(hello)))) =
        theirs.receive().await.unwrap()
    else {
        panic!("expected the extended handshake")
    };
    assert!(hello.m.ut_pex.is_some() && hello.m.ut_metadata.is_none());
    let Frame::Control(Control::Base(Message::Extended(ExtendedMessage::UtPex(pex)))) =
        theirs.receive().await.unwrap()
    else {
        panic!("expected PEX")
    };
    assert_eq!(
        pex.added_peers().map(|p| p.addr).collect::<Vec<_>>(),
        [peer]
    );
}

/// BEP 10: a later extended handshake changes only the keys it carries, and an
/// id of 0 turns that extension off. The reader keeps the merged view.
#[tokio::test]
async fn later_extended_handshakes_merge_and_zero_turns_off() {
    use seedpipe_wire::extended::PeerExtendedMessageIds;
    let info_hash = Id20::new([9; 20]);
    let caps = Capabilities {
        extended: true,
        ..Capabilities::default()
    };
    let (ours, mut theirs) = duplex(4096);
    let local = Handshake::new(info_hash, Id20::new([1; 20]), caps);
    let remote = Handshake::new(info_hash, Id20::new([2; 20]), caps);
    let send = async move {
        theirs.write_all(&remote.encode()).await.unwrap();
        for dict in [
            &b"d1:md11:ut_metadatai3e6:ut_pexi1ee4:reqqi64ee"[..],
            b"d1:md6:ut_pexi0eee",
            b"d1:v4:teste",
        ] {
            let len = u32::try_from(dict.len() + 2).unwrap();
            theirs.write_all(&len.to_be_bytes()).await.unwrap();
            theirs.write_all(&[20, 0]).await.unwrap();
            theirs.write_all(dict).await.unwrap();
        }
        theirs
    };
    let (conn, _theirs) = tokio::join!(
        seedpipe_wire::PeerConnection::open(ours, &local, Role::Outbound),
        send
    );
    let (mut reader, _writer) = conn.unwrap().into_split();
    let mut seen = Vec::new();
    for _ in 0..3 {
        reader.receive().await.unwrap();
        seen.push((reader.extensions(), reader.reqq()));
    }
    let ids = |ut_metadata, ut_pex| PeerExtendedMessageIds {
        ut_metadata,
        ut_pex,
    };
    assert_eq!(
        seen,
        [
            (ids(Some(3), Some(1)), Some(64)),
            (ids(Some(3), None), Some(64)),
            (ids(Some(3), None), Some(64)),
        ]
    );
}
