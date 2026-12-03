#![allow(clippy::unwrap_used)]

use std::{net::SocketAddr, time::Duration};

use librqbit_core::{peer_id::generate_azereus_style, torrent_metainfo::torrent_from_bytes};
use seedpipe_wire::{
    Capabilities, Control, FastMessage, Frame, Handshake, Message, PeerConnection, Request, Role,
    TcpTransport, Transport, UtpTransport, extended, fetch_metadata,
};

#[tokio::test]
#[ignore = "requires external BitTorrent seeders; see CONTRIBUTING.md"]
async fn interop_handshake_metadata_and_block() {
    let descriptor = std::fs::read(std::env::var("SEEDPIPE_INTEROP_TORRENT").unwrap()).unwrap();
    let data = std::fs::read(std::env::var("SEEDPIPE_INTEROP_PAYLOAD").unwrap()).unwrap();
    let torrent = torrent_from_bytes(&descriptor).unwrap();
    assert_eq!(torrent.info.data.length, Some(data.len() as u64));
    assert!(torrent.info.data.piece_length >= 32_768 && data.len() >= 32_768);
    let block = &data[..16_384];
    let seeders = std::env::var("SEEDPIPE_INTEROP_SEEDERS").unwrap();
    let utp = UtpTransport::bind("0.0.0.0:0".parse().unwrap())
        .await
        .unwrap();

    for endpoint in seeders.split(',') {
        let address: SocketAddr = endpoint.parse().unwrap();
        for (name, transport) in [("tcp", &TcpTransport as &dyn Transport), ("utp", &utp)] {
            eprintln!("testing {address} over {name}");
            let local = || {
                Handshake::new(
                    torrent.info_hash,
                    generate_azereus_style(*b"SP", (0, 1, 0, 0)),
                    Capabilities {
                        extended: true,
                        fast: true,
                        dht: false,
                    },
                )
            };
            let io = tokio::time::timeout(Duration::from_secs(6), transport.connect(address))
                .await
                .unwrap()
                .unwrap();
            let info = fetch_metadata(local(), vec![io], Duration::from_secs(8))
                .await
                .unwrap();
            assert_eq!(info, torrent.info.raw_bytes.as_ref());

            let io = tokio::time::timeout(Duration::from_secs(6), transport.connect(address))
                .await
                .unwrap()
                .unwrap();
            let mut peer = PeerConnection::open(io, &local(), Role::Outbound)
                .await
                .unwrap();
            let caps = peer.capabilities();
            assert!(caps.extended);
            let handshake = extended::handshake::ExtendedHandshake::new();
            peer.send(&Message::Extended(extended::ExtendedMessage::Handshake(
                handshake,
            )))
            .await
            .unwrap();
            peer.send(&Message::Interested).await.unwrap();
            let (rejected, cancelled_arrived) =
                tokio::time::timeout(Duration::from_secs(10), async {
                    loop {
                        if matches!(
                            peer.receive().await.unwrap(),
                            Frame::Control(Control::Base(Message::Unchoke))
                        ) {
                            break;
                        }
                    }
                    let cancelled = Request {
                        index: 0,
                        begin: block.len() as u32,
                        length: block.len() as u32,
                    };
                    let request = Request {
                        index: 0,
                        begin: 0,
                        length: block.len() as u32,
                    };
                    peer.send(&Message::Request(cancelled)).await.unwrap();
                    peer.send(&Message::Cancel(cancelled)).await.unwrap();
                    peer.send(&Message::Request(request)).await.unwrap();
                    let mut received = vec![0; block.len()];
                    let mut rejected = 0;
                    let mut cancelled_arrived = 0;
                    loop {
                        match peer.receive().await.unwrap() {
                            Frame::Piece(header) => {
                                assert_eq!(header.index, 0);
                                assert_eq!(header.len, received.len() as u32);
                                peer.read_piece_into(&mut received).await.unwrap();
                                if header.begin == 0 {
                                    assert_eq!(received, block);
                                    break (rejected, cancelled_arrived);
                                }
                                assert_eq!(header.begin, cancelled.begin);
                                cancelled_arrived += 1;
                            }
                            Frame::Control(Control::Fast(FastMessage::Reject {
                                index,
                                begin,
                                length,
                            })) => {
                                assert_eq!(
                                    (index, begin, length),
                                    (cancelled.index, cancelled.begin, cancelled.length)
                                );
                                rejected += 1;
                            }
                            _ => {}
                        }
                    }
                })
                .await
                .unwrap();
            eprintln!(
                "{address} {name} fast={} rejects={rejected} cancelled_arrivals={cancelled_arrived}",
                caps.fast
            );
        }
    }
}

#[tokio::test]
#[ignore = "requires an external BitTorrent leecher; see CONTRIBUTING.md"]
async fn interop_upload_to_container_leecher() {
    let descriptor = std::fs::read(std::env::var("SEEDPIPE_INTEROP_TORRENT").unwrap()).unwrap();
    let payload = std::fs::read(std::env::var("SEEDPIPE_INTEROP_PAYLOAD").unwrap()).unwrap();
    let torrent = torrent_from_bytes(&descriptor).unwrap();
    assert_eq!(torrent.info.data.length, Some(payload.len() as u64));
    let length = torrent.info.data.piece_length as usize;
    let pieces = payload.len().div_ceil(length);
    let addr: SocketAddr = std::env::var("SEEDPIPE_INTEROP_LISTEN")
        .unwrap()
        .parse()
        .unwrap();
    let listener = tokio::net::TcpListener::bind(addr).await.unwrap();
    eprintln!(
        "fixture seeder listening on {}",
        listener.local_addr().unwrap()
    );

    let (socket, remote) = tokio::time::timeout(Duration::from_secs(30), listener.accept())
        .await
        .unwrap()
        .unwrap();
    let local = Handshake::new(
        torrent.info_hash,
        generate_azereus_style(*b"SP", (0, 1, 0, 0)),
        Capabilities {
            extended: true,
            fast: true,
            dht: false,
        },
    );
    let mut peer = PeerConnection::open(socket, &local, Role::Inbound)
        .await
        .unwrap();
    let mut bitfield = vec![0; pieces.div_ceil(8)];
    for piece in 0..pieces {
        bitfield[piece / 8] |= 0x80 >> (piece % 8);
    }
    peer.send(&Message::Bitfield(bitfield.as_slice().into()))
        .await
        .unwrap();
    let mut sent = std::collections::HashSet::new();
    let mut bytes_sent = 0;
    let mut cancels = 0;
    let mut rejects = 0;
    tokio::time::timeout(Duration::from_secs(20), async {
        while bytes_sent < payload.len() {
            match peer.receive().await.unwrap() {
                Frame::Control(Control::Base(Message::Interested)) => {
                    peer.send(&Message::Unchoke).await.unwrap();
                }
                Frame::Control(Control::Base(Message::Request(request))) => {
                    let offset = request.index as usize * length + request.begin as usize;
                    let end = offset + request.length as usize;
                    let within_piece = request.begin as usize + request.length as usize <= length;
                    if let Some(data) = payload.get(offset..end).filter(|_| within_piece) {
                        peer.send_piece(request.index, request.begin, data)
                            .await
                            .unwrap();
                        if sent.insert(offset) {
                            bytes_sent += data.len();
                        }
                    } else if peer.capabilities().fast {
                        peer.send_fast(FastMessage::Reject {
                            index: request.index,
                            begin: request.begin,
                            length: request.length,
                        })
                        .await
                        .unwrap();
                        rejects += 1;
                    }
                }
                Frame::Control(Control::Base(Message::Cancel(_))) => cancels += 1,
                Frame::Piece(header) => {
                    let mut scratch = [0; 16_384];
                    peer.discard_unsolicited_piece(&mut scratch[..header.len as usize])
                        .await
                        .unwrap();
                }
                _ => {}
            }
        }
    })
    .await
    .unwrap();
    eprintln!("{remote} received {bytes_sent} bytes cancels={cancels} rejects={rejects}");
}
