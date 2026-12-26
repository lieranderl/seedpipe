//! Discovery on a system without IPv6. A thread that may not make an IPv6
//! socket stands in for one, so the tests mean the same on every machine.
#![allow(clippy::unwrap_used)]

use std::{
    collections::HashSet,
    net::{Ipv6Addr, SocketAddr},
    time::Duration,
};

use futures::StreamExt;
use seedpipe_wire::Id20;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, UdpSocket},
};

use crate::{DhtSource, PeerSource, SourceCtx, TrackerSource, network::dht_alive};

/// Runs `test` without IPv6, on a thread of its own: [`forbid_ipv6`] cannot be
/// undone.
fn without_ipv6(test: impl Future<Output = ()> + Send + 'static) {
    let thread = std::thread::spawn(|| {
        forbid_ipv6();
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(test);
    });
    if let Err(panic) = thread.join() {
        std::panic::resume_unwind(panic);
    }
}

/// Makes `socket(AF_INET6, ...)` fail with EAFNOSUPPORT, as it does with IPv6
/// off, for this thread and those it starts from now on.
#[allow(unsafe_code)]
fn forbid_ipv6() {
    use libc::{BPF_ABS, BPF_JEQ, BPF_JMP, BPF_K, BPF_LD, BPF_RET, BPF_W};
    let load = (BPF_LD | BPF_W | BPF_ABS) as u16;
    let equal = (BPF_JMP | BPF_JEQ | BPF_K) as u16;
    let answer = (BPF_RET | BPF_K) as u16;
    // In `seccomp_data`: the call's number at 0, its first argument at 16.
    let mut filter = [
        (load, 0, 0, 0),
        (equal, 0, 3, libc::SYS_socket as u32),
        (load, 0, 0, 16),
        (equal, 0, 1, libc::AF_INET6 as u32),
        (
            answer,
            0,
            0,
            libc::SECCOMP_RET_ERRNO | libc::EAFNOSUPPORT as u32,
        ),
        (answer, 0, 0, libc::SECCOMP_RET_ALLOW),
    ]
    .map(|(code, jt, jf, k)| libc::sock_filter { code, jt, jf, k });
    let program = libc::sock_fprog {
        len: filter.len() as u16,
        filter: filter.as_mut_ptr(),
    };
    // SAFETY: `program` points to `filter`, and both outlive the calls; the
    // kernel copies the filter.
    let set = unsafe {
        libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) == 0
            && libc::prctl(
                libc::PR_SET_SECCOMP,
                libc::SECCOMP_MODE_FILTER,
                &raw const program,
            ) == 0
    };
    assert!(set, "{}", std::io::Error::last_os_error());
    let error = std::net::UdpSocket::bind("[::]:0").unwrap_err();
    assert_eq!(error.raw_os_error(), Some(libc::EAFNOSUPPORT));
}

fn peer(last: u8) -> SocketAddr {
    SocketAddr::from(([198, 51, 100, last], 6881))
}

/// A peer as trackers send it: its IPv4 address and port.
fn compact(last: u8) -> [u8; 6] {
    [198, 51, 100, last, 0x1a, 0xe1]
}

/// The URL of an HTTP tracker that names `peer(1)`.
async fn http_tracker() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/announce", listener.local_addr().unwrap());
    tokio::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                request.push(socket.read_u8().await.unwrap());
            }
            let mut body = b"d8:intervali1800e5:peers6:".to_vec();
            body.extend_from_slice(&compact(1));
            body.push(b'e');
            let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len());
            socket.write_all(head.as_bytes()).await.unwrap();
            socket.write_all(&body).await.unwrap();
        }
    });
    url
}

/// The URL of a UDP tracker (BEP 15) that names `peer(2)`.
async fn udp_tracker() -> String {
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let url = format!("udp://{}", socket.local_addr().unwrap());
    tokio::spawn(async move {
        let mut buf = [0; 512];
        loop {
            let (n, from) = socket.recv_from(&mut buf).await.unwrap();
            // Action and transaction id, as asked.
            let mut answer = buf[8..16].to_vec();
            if n < 98 {
                answer.extend_from_slice(&42u64.to_be_bytes());
            } else {
                for field in [1800u32, 0, 1] {
                    answer.extend_from_slice(&field.to_be_bytes());
                }
                answer.extend_from_slice(&compact(2));
            }
            socket.send_to(&answer, from).await.unwrap();
        }
    });
    url
}

/// The tracker client's one socket is dual-stack, and HTTP trackers went down
/// with it.
#[test]
fn http_and_udp_trackers_answer() {
    without_ipv6(async {
        let urls = [http_tracker().await, udp_tracker().await].map(|url| url.parse().unwrap());
        let source = TrackerSource::new(urls).await.unwrap();
        let peers = source.start(
            Id20::new([18; 20]),
            SourceCtx {
                peer_id: Id20::new([8; 20]),
                port: 6881,
                stats: None,
            },
        );
        let found = tokio::time::timeout(Duration::from_secs(10), peers.take(2).collect());
        let found: HashSet<SocketAddr> = found.await.unwrap();
        assert_eq!(found, HashSet::from([peer(1), peer(2)]));
    });
}

/// With IPv6 switched off by a system setting `[::]` still binds and takes
/// IPv4, but there is no `::1` to ping it on: it was restarted every 5 s.
#[test]
fn a_dht_that_answers_over_ipv4_alone_is_alive() {
    without_ipv6(async {
        let quiet = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let dht = DhtSource::bind(
            "0.0.0.0:0".parse().unwrap(),
            Id20::new([5; 20]),
            Some(vec![quiet.local_addr().unwrap().to_string()]),
        )
        .await
        .unwrap();
        let port = dht.local_addr().port();
        assert!(dht_alive((Ipv6Addr::UNSPECIFIED, port).into()).await);
        assert!(!dht_alive((Ipv6Addr::LOCALHOST, port).into()).await);
    });
}
