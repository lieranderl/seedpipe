#![allow(clippy::unwrap_used)]

use seedpipe_wire::{
    Capabilities, Dialer, Handshake, Id20, Role, TcpTransport, UtpTransport, handshake,
};
use std::{net::SocketAddr, sync::Arc};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn loopback() -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], 0))
}

#[tokio::test]
async fn tcp_loopback_handshake() {
    let listener = tokio::net::TcpListener::bind(loopback()).await.unwrap();
    let addr = listener.local_addr().unwrap();
    let dialer = Dialer::desktop(Arc::new(TcpTransport), None);
    let info = Id20::new([12; 20]);
    let local = Handshake::new(info, Id20::new([1; 20]), Capabilities::default());
    let remote = Handshake::new(info, Id20::new([2; 20]), Capabilities::default());
    let server = async {
        let (stream, _) = listener.accept().await.unwrap();
        handshake(stream, &remote, Role::Inbound).await.unwrap().1
    };
    let client = async {
        let stream = dialer.connect(addr).await.unwrap();
        handshake(stream, &local, Role::Outbound).await.unwrap().1
    };
    let (from_client, from_server) = tokio::join!(server, client);
    assert_eq!((from_client, from_server), (local, remote));
}

#[tokio::test]
async fn utp_serves_when_tcp_refuses() {
    let server = UtpTransport::bind(loopback()).await.unwrap();
    let source = Arc::new(UtpTransport::bind(loopback()).await.unwrap());
    let dialer = Dialer::desktop(Arc::new(TcpTransport), Some(source));
    let transfer = async {
        let mut peer = server.accept().await.unwrap().0;
        let mut bytes = [0; 4];
        peer.read_exact(&mut bytes).await.unwrap();
        bytes
    };
    let send = async {
        let mut peer = dialer.connect(server.local_addr()).await.unwrap();
        peer.write_all(b"seed").await.unwrap();
        peer.flush().await.unwrap();
    };
    let (received, ()) = tokio::join!(transfer, send);
    assert_eq!(&received, b"seed");
}

#[tokio::test(start_paused = true)]
async fn configured_limit_leaves_room_for_both_transports() {
    use seedpipe_wire::{ConnectFuture, Transport};
    use tokio::{
        sync::mpsc,
        task::JoinSet,
        time::{Duration, timeout},
    };

    struct PendingTransport(mpsc::UnboundedSender<()>);

    impl Transport for PendingTransport {
        fn connect(&self, _: SocketAddr) -> ConnectFuture<'_> {
            self.0.send(()).unwrap();
            Box::pin(std::future::pending())
        }
    }

    let (started, mut starts) = mpsc::unbounded_channel();
    let transport = Arc::new(PendingTransport(started));
    let dialer = Arc::new(Dialer::with_limit(transport.clone(), Some(transport), 40));
    let mut dials = JoinSet::new();
    for _ in 0..20 {
        let dialer = dialer.clone();
        dials.spawn(async move { dialer.connect(loopback()).await });
    }
    let all_started = timeout(Duration::from_secs(1), async {
        for _ in 0..40 {
            starts.recv().await.unwrap();
        }
    })
    .await;
    assert!(all_started.is_ok(), "all 20 TCP/uTP races should start");
}

#[tokio::test]
async fn inbound_connections_pass_through_their_transport() {
    use seedpipe_wire::{BoxConn, ConnectFuture, Transport, TransportKind};

    /// Sends its tag on every inbound connection it wraps.
    struct Tagging(&'static [u8]);

    impl Transport for Tagging {
        fn connect(&self, _: SocketAddr) -> ConnectFuture<'_> {
            Box::pin(async { Err(std::io::ErrorKind::Unsupported.into()) })
        }

        fn wrap_inbound(&self, mut connection: BoxConn) -> ConnectFuture<'_> {
            Box::pin(async move {
                connection.write_all(self.0).await?;
                Ok(connection)
            })
        }
    }

    async fn tag(dialer: &Dialer, kind: TransportKind) -> [u8; 3] {
        let (local, mut remote) = tokio::io::duplex(64);
        let _conn = dialer.wrap_inbound(kind, Box::new(local)).await.unwrap();
        let mut tag = [0; 3];
        remote.read_exact(&mut tag).await.unwrap();
        tag
    }

    let both = Dialer::desktop(Arc::new(Tagging(b"tcp")), Some(Arc::new(Tagging(b"utp"))));
    assert_eq!(&tag(&both, TransportKind::Tcp).await, b"tcp");
    assert_eq!(&tag(&both, TransportKind::Utp).await, b"utp");
    let tcp_only = Dialer::desktop(Arc::new(Tagging(b"tcp")), None);
    assert_eq!(&tag(&tcp_only, TransportKind::Utp).await, b"tcp");
}

#[tokio::test]
async fn supervisor_accepts_tcp_and_utp_on_the_same_port() {
    use seedpipe_wire::{SocketSupervisor, Transport, TransportKind};
    use tokio::time::{Duration, timeout};

    let mut supervisor = SocketSupervisor::bind(loopback()).await.unwrap();
    let addr = supervisor.local_addr();
    let tcp = TcpTransport.connect(addr);
    let remote = UtpTransport::bind(loopback()).await.unwrap();
    let utp = remote.connect(addr);
    let accept = async {
        let mut received = vec![
            supervisor.accept().await.unwrap().kind,
            supervisor.accept().await.unwrap().kind,
        ];
        received.sort_unstable();
        received
    };
    let (tcp, utp, received) = timeout(Duration::from_secs(2), async {
        tokio::join!(tcp, utp, accept)
    })
    .await
    .unwrap();
    assert!(tcp.is_ok());
    assert!(utp.is_ok());
    assert_eq!(received, [TransportKind::Tcp, TransportKind::Utp]);
}

/// `Require` never falls back to plaintext, in builds with or without the `mse`
/// feature: a peer that only speaks plaintext is refused both ways.
#[tokio::test]
async fn required_encryption_never_falls_back_to_plaintext() {
    use seedpipe_wire::{BoxConn, Encryption, accept_encrypted};
    let listener = tokio::net::TcpListener::bind(loopback()).await.unwrap();
    let addr = listener.local_addr().unwrap();
    let dialer = Dialer::desktop(Arc::new(TcpTransport), None).with_encryption(Encryption::Require);
    let plain_peer = tokio::spawn(async move {
        // Accept and hang up: a peer that does not answer MSE.
        while let Ok((stream, _)) = listener.accept().await {
            drop(stream);
        }
    });
    let local = Handshake::new(
        Id20::new([3; 20]),
        Id20::new([1; 20]),
        Capabilities::default(),
    );
    let opened = dialer.open_peer(addr, &local, seedpipe_wire::Patience::Full, &|_| {});
    assert!(opened.await.is_err());
    plain_peer.abort();

    let (mut theirs, ours) = tokio::io::duplex(256);
    theirs.write_all(b"\x13BitTorrent protocol").await.unwrap();
    let accepted = accept_encrypted(Box::new(ours) as BoxConn, Encryption::Require, Vec::new).await;
    assert!(accepted.is_err());
}

/// Never answers: a stale address.
struct Silent;

impl seedpipe_wire::Transport for Silent {
    fn connect(&self, _: SocketAddr) -> seedpipe_wire::ConnectFuture<'_> {
        Box::pin(std::future::pending())
    }
}

/// Refuses at once: a closed port.
struct Refusing;

impl seedpipe_wire::Transport for Refusing {
    fn connect(&self, _: SocketAddr) -> seedpipe_wire::ConnectFuture<'_> {
        Box::pin(std::future::ready(Err(std::io::Error::from(
            std::io::ErrorKind::ConnectionRefused,
        ))))
    }
}

/// How long `dialer` takes to give up on an address with `patience`, on the paused clock.
async fn gives_up_after(dialer: &Dialer, patience: seedpipe_wire::Patience) -> std::time::Duration {
    let start = tokio::time::Instant::now();
    let error = dialer
        .connect_with(loopback(), patience)
        .await
        .err()
        .unwrap();
    assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);
    start.elapsed()
}

#[tokio::test(start_paused = true)]
async fn a_probe_gives_up_on_a_silent_address_sooner_than_a_full_dial() {
    use seedpipe_wire::Patience;
    use std::time::Duration;
    let dialer = Dialer::tv(Arc::new(Silent), Some(Arc::new(Silent)));
    // uTP starts 300 ms after TCP, so it times out last.
    let probe = gives_up_after(&dialer, Patience::Probe).await;
    assert!(
        (Duration::from_millis(1800)..Duration::from_millis(1810)).contains(&probe),
        "{probe:?}"
    );
    let full = gives_up_after(&dialer, Patience::Full).await;
    assert!(
        (Duration::from_secs(4)..Duration::from_millis(4010)).contains(&full),
        "{full:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn a_refused_tcp_waits_only_for_utp_s_single_syn() {
    use seedpipe_wire::Patience;
    use std::time::Duration;
    let dialer = Dialer::tv(Arc::new(Refusing), Some(Arc::new(Silent)));
    // TCP fails at once; uTP was started at once in its place and gets 2 s.
    let full = gives_up_after(&dialer, Patience::Full).await;
    assert!(
        (Duration::from_secs(2)..Duration::from_millis(2010)).contains(&full),
        "{full:?}"
    );
    let probe = gives_up_after(&dialer, Patience::Probe).await;
    assert!(
        (Duration::from_millis(1500)..Duration::from_millis(1510)).contains(&probe),
        "{probe:?}"
    );
}

/// A TCP listener and a uTP socket on one loopback port.
async fn tcp_and_utp() -> (tokio::net::TcpListener, UtpTransport) {
    for _ in 0..20 {
        let tcp = tokio::net::TcpListener::bind(loopback()).await.unwrap();
        if let Ok(utp) = UtpTransport::bind(tcp.local_addr().unwrap()).await {
            return (tcp, utp);
        }
    }
    panic!("no port free for both TCP and uTP");
}

/// A peer whose TCP connections end on their first bytes, reset (`cut`, as some
/// networks do to BitTorrent) or closed in order, while uTP works. Counts the
/// uTP connections it took.
async fn utp_only_peer(
    local: Handshake,
    encryption: seedpipe_wire::Encryption,
    cut: bool,
) -> (SocketAddr, Arc<std::sync::atomic::AtomicUsize>) {
    use seedpipe_wire::{PeerConnection, accept_encrypted};
    let (tcp, utp) = tcp_and_utp().await;
    let addr = utp.local_addr();
    let accepted = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = accepted.clone();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = tcp.accept().await {
            if cut {
                let _ = stream.read_u8().await;
                stream.set_zero_linger().unwrap();
            } else {
                // Everything read, so closing does not reset the connection.
                let _ = stream.read_exact(&mut [0; 68]).await;
            }
        }
    });
    tokio::spawn(async move {
        while let Ok((stream, _)) = utp.accept().await {
            count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            tokio::spawn(async move {
                let served = || vec![local.info_hash];
                let Ok((io, _)) = accept_encrypted(stream, encryption, served).await else {
                    return;
                };
                let _peer = PeerConnection::open(io, &local, Role::Inbound).await;
                // Stay connected until the test is over.
                std::future::pending::<()>().await;
            });
        }
    });
    (addr, accepted)
}

fn hello(info_hash: u8, peer_id: u8) -> Handshake {
    let (info_hash, peer_id) = (Id20::new([info_hash; 20]), Id20::new([peer_id; 20]));
    Handshake::new(info_hash, peer_id, Capabilities::default())
}

async fn utp_dialer(encryption: seedpipe_wire::Encryption) -> Dialer {
    let utp = Arc::new(UtpTransport::bind(loopback()).await.unwrap());
    Dialer::desktop(Arc::new(TcpTransport), Some(utp)).with_encryption(encryption)
}

#[tokio::test]
async fn a_peer_whose_tcp_handshake_is_cut_is_reached_over_utp() {
    use seedpipe_wire::{DialStep, Encryption, Patience};
    let mut policies = vec![Encryption::Off, Encryption::Prefer];
    if Encryption::SUPPORTED {
        policies.push(Encryption::Require);
    }
    for policy in policies {
        let (addr, _) = utp_only_peer(hello(5, 2), policy, true).await;
        let dialer = utp_dialer(policy).await;
        let encrypted = std::sync::atomic::AtomicBool::new(false);
        let step = |step| {
            if step == DialStep::Encrypted {
                encrypted.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        };
        let local = hello(5, 1);
        let opened = dialer.open_peer(addr, &local, Patience::Probe, &step).await;
        let peer = opened.unwrap();
        assert_eq!(peer.remote().peer_id, Id20::new([2; 20]));
        let expected = policy != Encryption::Off && Encryption::SUPPORTED;
        assert_eq!(encrypted.into_inner(), expected, "{policy:?}");
    }
}

#[tokio::test]
async fn a_peer_cut_on_both_transports_reports_the_tcp_failure() {
    use seedpipe_wire::{DialError, Encryption, Patience, WireError};
    // The uTP side serves another torrent, so its handshake fails as well.
    let (addr, utp) = utp_only_peer(hello(6, 2), Encryption::Off, true).await;
    let dialer = utp_dialer(Encryption::Off).await;
    let opened = dialer
        .open_peer(addr, &hello(5, 1), Patience::Full, &|_| {})
        .await;
    let error = opened.err().unwrap();
    assert!(
        matches!(error, DialError::Handshake(WireError::Io(_))),
        "{error:?}"
    );
    assert_eq!(utp.load(std::sync::atomic::Ordering::Relaxed), 1);
}

#[tokio::test]
async fn a_peer_that_answers_for_another_torrent_is_not_retried_over_utp() {
    use seedpipe_wire::{DialError, Encryption, Patience, SocketSupervisor, WireError};
    let mut sockets = SocketSupervisor::bind(loopback()).await.unwrap();
    let addr = sockets.local_addr();
    let dialer = utp_dialer(Encryption::Off).await;
    let local = hello(5, 1);
    let mut dial = std::pin::pin!(dialer.open_peer(addr, &local, Patience::Full, &|_| {}));
    let mut inbound = tokio::select! {
        inbound = sockets.accept() => inbound.unwrap(),
        _ = &mut dial => panic!("the dial ended before its handshake"),
    };
    inbound.io.write_all(&hello(6, 2).encode()).await.unwrap();
    let error = dial.await.err().unwrap();
    assert!(
        matches!(error, DialError::Handshake(WireError::InfoHashMismatch)),
        "{error:?}"
    );
    let more = tokio::time::timeout(std::time::Duration::from_millis(200), sockets.accept()).await;
    assert!(more.is_err(), "no second connection");
}

#[tokio::test]
async fn a_peer_that_hangs_up_in_order_is_not_retried_over_utp() {
    use seedpipe_wire::{Encryption, Patience};
    let (addr, utp) = utp_only_peer(hello(5, 2), Encryption::Off, false).await;
    let dialer = utp_dialer(Encryption::Off).await;
    let opened = dialer
        .open_peer(addr, &hello(5, 1), Patience::Full, &|_| {})
        .await;
    assert!(opened.is_err());
    assert_eq!(utp.load(std::sync::atomic::Ordering::Relaxed), 0);
}
