//! Protocol encryption (MSE/PE) between the transport and the BitTorrent
//! handshake. It runs here rather than inside a [`crate::Transport`] because
//! both directions need the torrent: an outbound exchange is keyed with its
//! info hash, and an inbound one names one of ours. Transports still see every
//! connection first: outbound through [`crate::Transport::connect`], inbound
//! through [`crate::Transport::wrap_inbound`].
//!
//! Without the `mse` feature [`Encryption::Prefer`] behaves as
//! [`Encryption::Off`], and [`Encryption::Require`] refuses every connection
//! rather than fall back to plaintext.

use std::{io, net::SocketAddr, time::Duration};

use librqbit_core::Id20;

use crate::{BoxConn, Dialer, Handshake, Patience, PeerConnection, Role, TransportKind, WireError};

/// How peer connections use MSE/PE.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Encryption {
    /// Plaintext only; inbound MSE is not recognised.
    #[default]
    Off,
    /// Outbound: MSE first, then a plaintext redial if the peer does not
    /// answer it. Inbound: MSE or plaintext.
    Prefer,
    /// MSE only, both ways.
    Require,
}

impl Encryption {
    /// Whether this build can encrypt (the `mse` feature).
    pub const SUPPORTED: bool = cfg!(feature = "mse");
}

/// How long an outbound MSE exchange may take, on top of the transport's
/// connect. It is two round trips; a plaintext-only peer mostly hangs up at
/// once, and one that stays silent holds its dial slot only this long before
/// the plaintext redial.
#[cfg(feature = "mse")]
const INITIATE_TIMEOUT: Duration = Duration::from_secs(4);
/// How long an inbound one may take.
#[cfg(feature = "mse")]
const RESPOND_TIMEOUT: Duration = Duration::from_secs(8);

/// How long the uTP retry of [`Dialer::open_peer`] may take in all, so an
/// address that failed over TCP holds its dial slot only this much longer.
const UTP_RETRY: Duration = Duration::from_secs(6);

/// Why [`Dialer::open_peer`] failed.
#[derive(Debug, thiserror::Error)]
pub enum DialError {
    /// No usable connection: nothing answered, or encryption was refused.
    #[error(transparent)]
    Connect(io::Error),
    /// The peer connected, but not the BitTorrent handshake.
    #[error(transparent)]
    Handshake(WireError),
}

/// How far a dial got, as [`Dialer::open_peer`] reports it. A dial that redials
/// reports a step again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialStep {
    /// The address accepted a connection.
    Connected,
    /// The MSE exchange is done.
    Encrypted,
}

/// A failed try of [`Dialer::open_peer`].
struct Failed {
    error: DialError,
    /// A TCP connection came up and was then reset or went silent, so the same
    /// address may still answer over uTP.
    tcp_cut: bool,
}

/// Whether a connection over `kind` that ended with `error` looks cut by the
/// network. A peer that hangs up in order (it is full, or does not have the
/// torrent) was reached, and uTP would only get the same answer.
fn cut(kind: TransportKind, error: &io::Error) -> bool {
    kind == TransportKind::Tcp && error.kind() != io::ErrorKind::UnexpectedEof
}

impl Dialer {
    /// Connect to `addr` and handshake as `local`, encrypted as
    /// [`Dialer::with_encryption`] says, waiting for the first connection as
    /// `patience` says. `step` hears how far the dial got.
    ///
    /// Some networks let TCP connect and then cut the BitTorrent handshake. The
    /// connection race cannot see that, so a peer whose TCP connection is reset
    /// or goes silent before the handshake is done gets one more try over uTP.
    /// When that fails too, the error is the TCP one.
    pub async fn open_peer(
        &self,
        addr: SocketAddr,
        local: &Handshake,
        patience: Patience,
        step: &(dyn Fn(DialStep) + Sync),
    ) -> Result<PeerConnection<BoxConn>, DialError> {
        let failed = match self.try_open(addr, local, Some(patience), step).await {
            Ok(opened) => return Ok(opened),
            Err(failed) => failed,
        };
        if failed.tcp_cut && self.has_utp() {
            tracing::trace!(%addr, error = %failed.error, "TCP handshake failed; trying uTP");
            let retry = tokio::time::timeout(UTP_RETRY, self.try_open(addr, local, None, step));
            if let Ok(Ok(opened)) = retry.await {
                return Ok(opened);
            }
        }
        Err(failed.error)
    }

    /// One try of [`Dialer::open_peer`]: MSE, then plaintext, as the policy
    /// allows. `race` is the patience of a TCP and uTP race; `None` dials uTP only.
    async fn try_open(
        &self,
        addr: SocketAddr,
        local: &Handshake,
        race: Option<Patience>,
        step: &(dyn Fn(DialStep) + Sync),
    ) -> Result<PeerConnection<BoxConn>, Failed> {
        // TCP was cut during the MSE exchange. The plaintext redial below says
        // nothing about MSE over uTP, so this outlives its failure to connect.
        #[cfg_attr(not(feature = "mse"), expect(unused_mut))]
        let mut mse_cut = false;
        #[cfg(feature = "mse")]
        if self.encryption != Encryption::Off {
            let (io, kind) = self.dial(addr, race, mse_cut).await?;
            step(DialStep::Connected);
            let exchange =
                tokio::time::timeout(INITIATE_TIMEOUT, crate::mse::initiate(io, &local.info_hash));
            let error = match exchange.await {
                Ok(Ok(stream)) => {
                    step(DialStep::Encrypted);
                    return shake(Box::new(stream), kind, local, mse_cut).await;
                }
                Ok(Err(error)) => error,
                Err(_) => io::Error::new(io::ErrorKind::TimedOut, "MSE exchange timed out"),
            };
            mse_cut = cut(kind, &error);
            if self.encryption == Encryption::Require {
                return Err(Failed {
                    error: DialError::Connect(error),
                    tcp_cut: mse_cut,
                });
            }
            tracing::trace!(%addr, %error, "MSE refused; redialling in plaintext");
        }
        if self.encryption == Encryption::Require && !Encryption::SUPPORTED {
            return Err(Failed {
                error: DialError::Connect(unsupported()),
                tcp_cut: false,
            });
        }
        // The address has just answered a refused exchange: wait in full.
        #[cfg(feature = "mse")]
        let race = if self.encryption == Encryption::Off {
            race
        } else {
            race.map(|_| Patience::Full)
        };
        let (io, kind) = self.dial(addr, race, mse_cut).await?;
        step(DialStep::Connected);
        shake(io, kind, local, mse_cut).await
    }

    async fn dial(
        &self,
        addr: SocketAddr,
        race: Option<Patience>,
        tcp_cut: bool,
    ) -> Result<(BoxConn, TransportKind), Failed> {
        match race {
            Some(patience) => self.race(addr, patience).await,
            None => self.connect_utp(addr).await,
        }
        .map_err(|error| Failed {
            error: DialError::Connect(error),
            tcp_cut,
        })
    }
}

/// The BitTorrent handshake on a connection made over `kind`. `mse_cut`: an
/// earlier TCP connection to the peer was cut during its MSE exchange.
async fn shake(
    io: BoxConn,
    kind: TransportKind,
    local: &Handshake,
    mse_cut: bool,
) -> Result<PeerConnection<BoxConn>, Failed> {
    PeerConnection::open(io, local, Role::Outbound)
        .await
        .map_err(|error| Failed {
            tcp_cut: match (&error, kind) {
                // uTP answered, but was never asked for MSE.
                (WireError::Io(_) | WireError::HandshakeTimeout, TransportKind::Utp) => mse_cut,
                (WireError::Io(error), _) => cut(kind, error),
                (WireError::HandshakeTimeout, _) => true,
                // It answered with the wrong handshake: uTP would get the same.
                _ => false,
            },
            error: DialError::Handshake(error),
        })
}

/// The plaintext handshake's first bytes: its length, then the protocol name.
#[cfg(feature = "mse")]
const PLAIN_HEADER: &[u8; 20] = b"\x13BitTorrent protocol";

/// Take an inbound connection as `policy` allows: recognise MSE by its first
/// bytes and run the responder's side for whichever of the torrents `served`
/// lists the exchange names. Returns the connection to handshake on and, when
/// it was encrypted, the info hash its exchange named.
pub async fn accept_encrypted(
    io: BoxConn,
    policy: Encryption,
    served: impl FnOnce() -> Vec<Id20>,
) -> io::Result<(BoxConn, Option<Id20>)> {
    #[cfg(feature = "mse")]
    if policy != Encryption::Off {
        use tokio::io::AsyncReadExt;
        let exchange = async move {
            let mut io = io;
            let mut first = vec![0; PLAIN_HEADER.len()];
            io.read_exact(&mut first).await?;
            if first == PLAIN_HEADER {
                if policy == Encryption::Require {
                    return Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "plaintext peer refused: encryption is required",
                    ));
                }
                return Ok((
                    Box::new(crate::mse::MseStream::replay(io, first)) as BoxConn,
                    None,
                ));
            }
            let allow_plaintext = policy == Encryption::Prefer;
            let skey = |named: &[u8; 20]| {
                served()
                    .into_iter()
                    .find(|info_hash| crate::mse::req2(info_hash) == *named)
            };
            let (stream, named) = crate::mse::respond(io, first, skey, allow_plaintext).await?;
            Ok((Box::new(stream) as BoxConn, Some(named)))
        };
        return tokio::time::timeout(RESPOND_TIMEOUT, exchange)
            .await
            .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "MSE exchange timed out"))?;
    }
    let _ = served;
    if policy == Encryption::Require && !Encryption::SUPPORTED {
        return Err(unsupported());
    }
    Ok((io, None))
}

/// Encryption is required but this build cannot encrypt.
fn unsupported() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "encryption is required but this build has no MSE (the mse feature)",
    )
}
