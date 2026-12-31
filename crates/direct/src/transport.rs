//! One ordered stream and latest-value datagrams per authenticated seat.
//! All I/O runs on Tokio workers. The authority only polls bounded queues.
use super::*;
use quinn::{Connection, Endpoint, RecvStream, SendStream};
use ring::{
    digest,
    rand::{SecureRandom, SystemRandom},
};
use std::{
    net::SocketAddr,
    sync::{Arc, OnceLock},
    time::Duration,
};
use subtle::ConstantTimeEq;
use tokio::sync::{mpsc, watch, Semaphore};

pub type Error = Box<dyn std::error::Error + Send + Sync>;
pub type Outcome<T> = Result<T, Error>;
pub type Token = [u8; 32];
const AGREEMENT_REJECTED: u32 = 3;
pub fn random() -> Outcome<Token> {
    let mut t = [0; 32];
    SystemRandom::new()
        .fill(&mut t)
        .map_err(|_| "OS randomness unavailable")?;
    Ok(t)
}
pub fn fingerprint(cert: &[u8]) -> String {
    digest::digest(&digest::SHA256, cert)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
fn config() -> Arc<quinn::TransportConfig> {
    let mut c = quinn::TransportConfig::default();
    // Variable packet delay can reorder several ticks. Use delivery-rate
    // congestion control so random loss does not starve the input datagrams.
    c.packet_threshold(8)
        .congestion_controller_factory(Arc::new(quinn::congestion::BbrConfig::default()));
    c.max_concurrent_bidi_streams(1u32.into())
        .max_concurrent_uni_streams(0u32.into())
        .receive_window((256 * 1024u32).into())
        .send_window(256 * 1024)
        .datagram_receive_buffer_size(Some(8 * MTU))
        .datagram_send_buffer_size(2 * MTU)
        .max_idle_timeout(Some(Duration::from_secs(10).try_into().unwrap()))
        .keep_alive_interval(Some(Duration::from_secs(2)));
    Arc::new(c)
}
pub fn server(bind: SocketAddr) -> Outcome<(Endpoint, Vec<u8>)> {
    let key = rcgen::generate_simple_self_signed(vec!["openkart.local".into()])?;
    let cert = key.cert.der().clone();
    let mut cfg = quinn::ServerConfig::with_single_cert(
        vec![cert.clone()],
        rustls::pki_types::PrivatePkcs8KeyDer::from(key.signing_key.serialize_der()).into(),
    )?;
    cfg.transport_config(config());
    Ok((Endpoint::server(cfg, bind)?, cert.to_vec()))
}
#[derive(Serialize, Deserialize)]
pub struct Hello {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub predict_grid: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub render_grid: bool,
    pub seat: u8,
    pub token: Token,
    pub loaded: Agreement,
}
async fn write(s: &mut SendStream, b: &[u8]) -> Outcome<()> {
    if b.len() > MAX_STREAM {
        return Err("frame too large".into());
    }
    s.write_all(&(b.len() as u32).to_be_bytes()).await?;
    s.write_all(b).await?;
    Ok(())
}
async fn read(s: &mut RecvStream, max: usize) -> Outcome<Vec<u8>> {
    let mut h = [0; 4];
    s.read_exact(&mut h).await?;
    let n = u32::from_be_bytes(h) as usize;
    if n > max {
        return Err("frame too large".into());
    }
    let mut b = vec![0; n];
    s.read_exact(&mut b).await?;
    Ok(b)
}
pub struct Pending(Connection, SendStream, RecvStream);
pub fn listen(ep: Endpoint, race: RaceId) -> mpsc::Receiver<(Hello, Pending)> {
    listen_room(ep, race).0
}

// A separate short request carries no input or agreement. It cannot replace
// a link, spend a retry, rotate an invitation or make a driver ready.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Preparing {
    pub reloading: u8,
    pub token: Token,
}
const PREPARING: u32 = 4;
const PREPARATION_EXPIRED: u32 = 5;
type Requests<T> = mpsc::Receiver<(T, Pending)>;

pub(crate) fn listen_room(
    ep: Endpoint,
    race: RaceId,
) -> (Requests<Hello>, Requests<Preparing>, Requests<room::Pick>) {
    let (picks, selections) = mpsc::channel(16);
    let (tx, rx) = mpsc::channel(16);
    let (prepare, requests) = mpsc::channel(16);
    tokio::spawn(async move {
        let permits = Arc::new(Semaphore::new(16));
        // Either receiver can outlive the other. Only drop our endpoint handle.
        let closed = async {
            tx.closed().await;
            prepare.closed().await;
            picks.closed().await;
        };
        tokio::pin!(closed);
        loop {
            let incoming = tokio::select! {
                biased;
                _ = &mut closed => break,
                incoming = ep.accept() => incoming,
            };
            let Some(incoming) = incoming else { break };
            let Ok(permit) = permits.clone().try_acquire_owned() else {
                incoming.refuse();
                continue;
            };
            let tx = tx.clone();
            let prepare = prepare.clone();
            let picks = picks.clone();
            tokio::spawn(async move {
                let _permit = permit;
                let _ = tokio::time::timeout(Duration::from_secs(5), async {
                    let conn = incoming.await?;
                    let (send, mut recv) = conn.accept_bi().await?;
                    let bytes = read(&mut recv, 8192).await?;
                    let h = match decode::<Hello>(race, &bytes) {
                        Ok(h) => h,
                        Err(_) => {
                            if bytes.len() <= 256 {
                                if let Ok(request) = decode::<Preparing>(race, &bytes) {
                                    let _ = prepare.try_send((request, Pending(conn, send, recv)));
                                    return Ok(());
                                }
                            }
                            if let Ok(pick) = decode::<room::Pick>(race, &bytes) {
                                let _ = picks.try_send((pick, Pending(conn, send, recv)));
                                return Ok(());
                            }
                            // Advertise only the public envelope version before authentication.
                            conn.close(AGREEMENT_REJECTED.into(), invalid_invitation().as_bytes());
                            return Ok(());
                        }
                    };
                    let _ = tx.try_send((h, Pending(conn, send, recv)));
                    Ok::<_, Error>(())
                })
                .await;
            });
        }
    });
    (rx, requests, selections)
}

async fn open(addr: SocketAddr, der: &[u8], pin: &str) -> Outcome<(Endpoint, Connection)> {
    if fingerprint(der) != pin {
        return Err("certificate pin mismatch".into());
    }
    let mut roots = rustls::RootCertStore::empty();
    roots.add(der.to_vec().into())?;
    let mut cfg = quinn::ClientConfig::with_root_certificates(Arc::new(roots))?;
    cfg.transport_config(config());
    let mut ep = Endpoint::client(
        if addr.is_ipv4() {
            "0.0.0.0:0"
        } else {
            "[::]:0"
        }
        .parse()?,
    )?;
    ep.set_default_client_config(cfg);
    let c = ep.connect(addr, "openkart.local")?.await?;
    Ok((ep, c))
}

/// Only an authenticated response can distinguish an expired window from
/// an available one. Either still requires normal admission.
pub(crate) async fn preparing(
    addr: SocketAddr,
    der: &[u8],
    pin: &str,
    race: RaceId,
    request: Preparing,
) -> Outcome<bool> {
    let (_ep, c) = open(addr, der, pin).await?;
    let (mut s, _r) = c.open_bi().await?;
    write(&mut s, &encode(race, &request)?).await?;
    match c.closed().await {
        quinn::ConnectionError::ApplicationClosed(close)
            if close.error_code == PREPARING.into() =>
        {
            Ok(true)
        }
        quinn::ConnectionError::ApplicationClosed(close)
            if close.error_code == PREPARATION_EXPIRED.into() =>
        {
            Ok(false)
        }
        _ => Err("Reconnect preparation unavailable".into()),
    }
}

pub(crate) async fn select_riders(
    addr: SocketAddr,
    der: &[u8],
    pin: &str,
    race: RaceId,
    pick: room::Pick,
) -> Outcome<Vec<room::Choice>> {
    let (_ep, c) = open(addr, der, pin).await?;
    let (mut send, mut recv) = c.open_bi().await?;
    write(&mut send, &encode(race, &pick)?).await?;
    send.finish()?;
    Ok(decode(race, &read(&mut recv, 8 * 8192).await?)?)
}

pub async fn connect(
    addr: SocketAddr,
    der: &[u8],
    pin: &str,
    race: RaceId,
    hello: Hello,
) -> Outcome<(Endpoint, Link, Token)> {
    let (ep, c) = open(addr, der, pin).await?;
    let (mut s, mut r) = c.open_bi().await?;
    write(&mut s, &encode(race, &hello)?).await?;
    let reply = read(&mut r, 256)
        .await
        .map_err(|error| match c.close_reason() {
            Some(quinn::ConnectionError::ApplicationClosed(close))
                if close.error_code == AGREEMENT_REJECTED.into() =>
            {
                Error::from(rejection_message(&String::from_utf8_lossy(&close.reason)))
            }
            _ => error,
        })?;
    let token = decode(race, &reply)?;
    Ok((ep, Pending(c, s, r).start(race, None), token))
}
pub(crate) fn invalid_invitation() -> String {
    format!("Invalid invitation or agreement (expected direct protocol {VERSION})")
}

pub struct Ticket {
    seat: u8,
    secret: Token,
    retry: Option<(Token, std::time::Instant)>,
}
impl Ticket {
    pub fn new(seat: u8) -> Outcome<Self> {
        Ok(Self {
            seat,
            secret: random()?,
            retry: None,
        })
    }
    pub fn initial(&self) -> Token {
        self.secret
    }
    pub(crate) fn owns(&self, seat: u8, token: &Token) -> bool {
        self.seat == seat && bool::from(self.secret.ct_eq(token))
    }

    pub(crate) fn current(&self, request: &Preparing) -> bool {
        self.seat != 0 && self.owns(request.reloading, &request.token)
    }
    pub fn saved(&mut self) {
        self.retry = None
    }
    pub fn reclaim(
        &mut self,
        seat: u8,
        token: &Token,
        expired: bool,
        disconnected: bool,
    ) -> Outcome<Token> {
        self.reclaim_checked(seat, token, expired, disconnected, || Ok(()))
    }

    pub(crate) fn admit(
        &mut self,
        hello: &Hello,
        expired: bool,
        disconnected: bool,
        manifest: &Manifest,
    ) -> Outcome<Token> {
        self.reclaim_checked(hello.seat, &hello.token, expired, disconnected, || {
            hello.loaded.check(manifest)
        })
    }

    // Authenticate before revealing field differences. A rejected agreement
    // must never rotate the invitation or consume the lost-ack retry.
    fn reclaim_checked(
        &mut self,
        seat: u8,
        token: &Token,
        expired: bool,
        disconnected: bool,
        check: impl FnOnce() -> Result<(), String>,
    ) -> Outcome<Token> {
        // Only a current credential may learn that a seat is retired.
        // A lost-ack retry cannot reclaim a retired seat or reveal its status.
        let retry = !expired
            && disconnected
            && self.retry.as_ref().is_some_and(|(old, at)| {
                at.elapsed() < Duration::from_secs(4) && bool::from(old.ct_eq(token))
            });
        if seat != self.seat || (!retry && !bool::from(self.secret.ct_eq(token))) {
            return Err(invalid_invitation().into());
        }
        if expired {
            return Err("Driver marked DNF, reconnect window closed".into());
        }
        check()?;
        if retry {
            self.saved();
            return Ok(self.secret);
        }
        self.rotate(seat, token, expired)
    }
    pub fn rotate(&mut self, seat: u8, token: &Token, expired: bool) -> Outcome<Token> {
        if expired || seat != self.seat || !bool::from(self.secret.ct_eq(token)) {
            return Err("invalid ticket".into());
        }
        let next = random()?;
        self.retry = Some((self.secret, std::time::Instant::now()));
        self.secret = next;
        Ok(self.secret)
    }
}
pub struct Link {
    pub conn: Connection,
    outgoing: mpsc::Sender<Reliable>,
    incoming: mpsc::Receiver<Reliable>,
    failure: Arc<OnceLock<&'static str>>,
    latest: watch::Sender<Vec<u8>>,
    packets: mpsc::Receiver<Vec<u8>>,
}
impl Drop for Link {
    fn drop(&mut self) {
        self.conn.close(0u32.into(), b"done")
    }
}
impl Pending {
    pub(crate) fn reply(self, bytes: Vec<u8>) {
        let Pending(conn, mut send, _) = self;
        tokio::spawn(async move {
            if write(&mut send, &bytes).await.is_ok() && send.finish().is_ok() {
                let _ = send.stopped().await;
            }
            drop(conn);
        });
    }

    pub(crate) fn preparation(self, available: bool) {
        let code = if available {
            PREPARING
        } else {
            PREPARATION_EXPIRED
        };
        self.0.close(code.into(), b"")
    }
    pub(crate) fn reject(self, reason: &str) {
        self.0.close(AGREEMENT_REJECTED.into(), reason.as_bytes());
    }

    pub fn start(self, race: RaceId, token: Option<Token>) -> Link {
        let Pending(conn, mut s, mut r) = self;
        let (outgoing, mut send) = mpsc::channel(64);
        // A single eight-car tick can emit 28 pair contacts plus gates and items.
        let (receive, incoming) = mpsc::channel(if token.is_some() { 16 } else { 64 });
        let (latest, mut updates) = watch::channel(Vec::<u8>::new());
        let (data, packets) = mpsc::channel(16);
        // Keep the first local cause even if the reliable queue is full.
        // Never forward peer-controlled frame contents or error text.
        let failure = Arc::new(OnceLock::new());
        let cause = failure.clone();
        let c = conn.clone();
        tokio::spawn(async move {
            let writer = async {
                if let Some(ref t) = token {
                    let bytes = encode(race, t).map_err(|_| "admission reply encoding failed")?;
                    write(&mut s, &bytes)
                        .await
                        .map_err(|_| "admission reply write failed")?;
                }
                while let Some(m) = send.recv().await {
                    let bytes = encode(race, &m).map_err(|_| "reliable frame encoding failed")?;
                    write(&mut s, &bytes)
                        .await
                        .map_err(|_| "reliable stream write failed")?;
                }
                Err::<(), _>("reliable sender closed")
            };
            let reader = async {
                let max = if token.is_some() { 4096 } else { MAX_STREAM };
                loop {
                    let bytes = read(&mut r, max)
                        .await
                        .map_err(|_| "reliable stream read failed")?;
                    let msg = decode(race, &bytes).map_err(|_| "invalid reliable frame")?;
                    // A lost segment can release many ordered frames at once.
                    // Apply stream backpressure on the client. Keep the server's
                    // strict bound for untrusted commands.
                    if token.is_none() {
                        receive
                            .send(msg)
                            .await
                            .map_err(|_| "reliable receiver closed")?;
                    } else if let Err(error) = receive.try_send(msg) {
                        return Err::<(), _>(match error {
                            mpsc::error::TrySendError::Full(_) => "reliable stream overflow",
                            mpsc::error::TrySendError::Closed(_) => "reliable receiver closed",
                        });
                    }
                }
            };
            let transmit = async {
                while updates.changed().await.is_ok() {
                    let bytes = updates.borrow_and_update().clone();
                    // A path MTU change or disabled datagrams must not end the stream.
                    let _ = c.send_datagram(bytes.into());
                }
            };
            let receive_packets = async {
                while let Ok(bytes) = c.read_datagram().await {
                    if bytes.len() <= MTU {
                        let _ = data.try_send(bytes.to_vec());
                    }
                }
            };
            let reason = tokio::select! {
                Err(reason) = writer => reason,
                Err(reason) = reader => reason,
                _ = transmit => "datagram sender closed",
                _ = receive_packets => "connection closed",
            };
            let reason = cause.get_or_init(|| reason);
            c.close(1u32.into(), reason.as_bytes());
        });
        Link {
            conn,
            outgoing,
            incoming,
            failure,
            latest,
            packets,
        }
    }
}
impl Link {
    pub fn send(&self, m: Reliable) -> bool {
        if self.failure.get().is_some() {
            return false;
        }
        let reason = match self.outgoing.try_send(m) {
            Ok(()) => return true,
            Err(mpsc::error::TrySendError::Full(_)) => "slow consumer",
            Err(mpsc::error::TrySendError::Closed(_)) => "reliable sender closed",
        };
        let reason = self.failure.get_or_init(|| reason);
        self.conn.close(2u32.into(), reason.as_bytes());
        false
    }
    pub(crate) fn queued(&self) -> usize {
        self.outgoing.max_capacity() - self.outgoing.capacity()
    }
    /// Drain accepted messages in order before reporting a terminal error.
    pub fn try_poll(&mut self) -> Result<Option<Reliable>, &'static str> {
        let received = self.incoming.try_recv();
        self.finish_poll(received)
    }
    fn finish_poll(
        &mut self,
        mut received: Result<Reliable, mpsc::error::TryRecvError>,
    ) -> Result<Option<Reliable>, &'static str> {
        // The reader can enqueue a final receipt and publish EOF after our empty
        // read. Close admission and retry. An outstanding permit can still send,
        // so only Disconnected proves the queue is drained.
        if matches!(received, Err(mpsc::error::TryRecvError::Empty)) && self.failure.get().is_some()
        {
            self.incoming.close();
            received = self.incoming.try_recv();
        }
        match received {
            Ok(message) => Ok(Some(message)),
            Err(mpsc::error::TryRecvError::Empty) => Ok(None),
            Err(mpsc::error::TryRecvError::Disconnected) => Err(self.failure.get_or_init(|| {
                let reason = "reliable channel disconnected";
                self.conn.close(1u32.into(), reason.as_bytes());
                reason
            })),
        }
    }
    /// Compatibility for callers that check `conn.close_reason()` separately.
    pub fn poll(&mut self) -> Option<Reliable> {
        self.try_poll().ok().flatten()
    }
    pub fn packet(&mut self) -> Option<Vec<u8>> {
        self.packets.try_recv().ok()
    }
    pub fn datagram(&self, b: Vec<u8>) {
        if b.len() <= MTU {
            self.latest.send_replace(b);
        }
    }
    // Quinn reports the path's smoothed RTT. A snapshot already spent
    // half a round trip in transit. Budget the return leg and two ticks.
    pub fn ahead(&self) -> u32 {
        lead(self.conn.rtt())
    }
}
fn lead(rtt: Duration) -> u32 {
    (rtt.as_millis()
        .div_ceil(u128::from(openkart_race_host::TICK_MS))
        + 2)
    .clamp(4, 20) as u32
}
#[test]
fn rotation_and_limits() {
    let mut t = Ticket::new(1).unwrap();
    let k = t.initial();
    assert!(t.rotate(2, &k, false).is_err());
    assert!(t.rotate(1, &k, true).is_err());
    let next = t.rotate(1, &k, false).unwrap();
    assert!(t.rotate(1, &k, false).is_err());
    assert_ne!(next, t.rotate(1, &next, false).unwrap());
    assert_eq!(
        [1, 100, 500].map(|ms| lead(Duration::from_millis(ms))),
        [4, 9, 20]
    );
}

#[tokio::test]
async fn as05_idle_listener_releases_port_after_last_receiver_drops() -> Outcome<()> {
    let (ep, _) = server("127.0.0.1:0".parse()?)?;
    let addr = ep.local_addr()?;
    let incoming = listen(ep, RaceId(1));
    tokio::task::yield_now().await;
    drop(incoming);

    // Quinn's endpoint driver can release the socket on a later runtime turn.
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            match std::net::UdpSocket::bind(addr) {
                Ok(_) => return Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                Err(e) => return Err(e.into()),
            }
        }
    })
    .await?
}

#[tokio::test]
async fn as05_listener_exit_keeps_external_endpoint_usable() -> Outcome<()> {
    let (ep, der) = server("127.0.0.1:0".parse()?)?;
    drop(listen(ep.clone(), RaceId(1)));
    tokio::task::yield_now().await;

    let addr = ep.local_addr()?;
    let pin = fingerprint(&der);
    let accept = async {
        let incoming = ep.accept().await.ok_or("shared endpoint closed")?;
        Ok::<_, Error>(incoming.await?)
    };
    tokio::time::timeout(Duration::from_secs(5), async {
        tokio::try_join!(accept, open(addr, &der, &pin))
    })
    .await??;
    Ok(())
}

#[tokio::test]
async fn as05_hello_only_listener_accepts_driver() -> Outcome<()> {
    let (ep, der) = server("127.0.0.1:0".parse()?)?;
    let addr = ep.local_addr()?;
    let manifest = crate::agreement_tests::manifest();
    let race = manifest.roster.race();
    let mut incoming = listen(ep, race);
    let hello = Hello {
        predict_grid: false,
        render_grid: false,
        seat: 1,
        token: [1; 32],
        loaded: Agreement::from(&manifest),
    };
    tokio::time::timeout(Duration::from_secs(5), async {
        let (_peer, conn) = open(addr, &der, &fingerprint(&der)).await?;
        let (mut send, _recv) = conn.open_bi().await?;
        write(&mut send, &encode(race, &hello)?).await?;
        let (received, _pending) = incoming.recv().await.ok_or("hello listener stopped")?;
        assert_eq!(received.seat, hello.seat);
        Ok(())
    })
    .await?
}

#[tokio::test]
async fn as05_preparing_only_listener_accepts_request() -> Outcome<()> {
    let (ep, der) = server("127.0.0.1:0".parse()?)?;
    let addr = ep.local_addr()?;
    let race = RaceId(1);
    let (incoming, mut requests, _) = listen_room(ep, race);
    drop(incoming);
    let request = Preparing {
        reloading: 1,
        token: [1; 32],
    };
    let pin = fingerprint(&der);
    let respond = async {
        let (received, pending) = requests.recv().await.expect("preparation listener stopped");
        assert_eq!(received.reloading, 1);
        pending.preparation(true);
    };
    let (_, available) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(respond, preparing(addr, &der, &pin, race, request))
    })
    .await?;
    assert!(available?);
    Ok(())
}

#[cfg(test)]
async fn loopback_link() -> Outcome<(Endpoint, Endpoint, Connection, SendStream, Link)> {
    let (ep, der) = server("127.0.0.1:0".parse()?)?;
    let mut roots = rustls::RootCertStore::empty();
    roots.add(der.into())?;
    let mut peer = Endpoint::client("127.0.0.1:0".parse()?)?;
    let mut cfg = quinn::ClientConfig::with_root_certificates(Arc::new(roots))?;
    let mut transport = quinn::TransportConfig::default();
    transport.datagram_receive_buffer_size(None);
    cfg.transport_config(Arc::new(transport));
    peer.set_default_client_config(cfg);
    let connect = peer.connect(ep.local_addr()?, "openkart.local")?;
    let (client, host) = tokio::join!(connect, async { ep.accept().await.unwrap().await });
    let client = client?;
    let host = host?;
    let (mut tx, _recv) = client.open_bi().await?;
    write(&mut tx, &encode(RaceId(1), &Reliable::Resync)?).await?;
    let (send, recv) = host.accept_bi().await?;
    let link = Pending(host, send, recv).start(RaceId(1), None);
    Ok((ep, peer, client, tx, link))
}

#[tokio::test]
async fn reliable_poll_distinguishes_idle_from_disconnected() -> Outcome<()> {
    let (_ep, _peer, _client, _tx, mut link) = loopback_link().await?;
    assert_eq!(link.try_poll(), Ok(None));
    link.incoming.close();
    assert_eq!(link.try_poll(), Err("reliable channel disconnected"));
    assert!(link.conn.close_reason().is_some());
    Ok(())
}

#[tokio::test]
async fn reliable_poll_drains_before_reporting_the_stream_error() -> Outcome<()> {
    for (malformed, expected) in [
        (true, "invalid reliable frame"),
        (false, "reliable stream read failed"),
    ] {
        let (_ep, _peer, client, mut tx, mut link) = loopback_link().await?;
        assert!(link.conn.max_datagram_size().is_none());
        link.datagram(vec![1]);
        tokio::task::yield_now().await;
        if malformed {
            write(&mut tx, &encode(RaceId(1), &"untrusted data")?).await?;
        } else {
            tx.finish()?;
        }
        let closed = tokio::time::timeout(Duration::from_secs(5), client.closed()).await?;
        let quinn::ConnectionError::ApplicationClosed(close) = closed else {
            panic!("expected application close");
        };
        assert_eq!(close.reason.as_ref(), expected.as_bytes());
        assert_eq!(link.try_poll(), Ok(Some(Reliable::Resync)));
        assert_eq!(link.try_poll(), Err(expected));
        assert!(!link.send(Reliable::Saved));
        assert_eq!(link.try_poll(), Err(expected));
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn receipt_and_eof_between_empty_read_and_failure_check() -> Outcome<()> {
    let (_ep, _peer, client, mut tx, mut link) = loopback_link().await?;
    let first = tokio::time::timeout(Duration::from_secs(5), link.incoming.recv()).await?;
    assert_eq!(first, Some(Reliable::Resync));

    // Pause the poll after the empty read until the reader has seen EOF.
    let empty = link.incoming.try_recv();
    assert_eq!(empty, Err(mpsc::error::TryRecvError::Empty));
    let receipt = Reliable::Receipt(Finish {
        steps: 1,
        ranked: vec![],
        dnf: vec![1],
        teams: vec![],
        winning_team: None,
        perfect: None,
        details_by_seat: vec![],
    });
    write(&mut tx, &encode(RaceId(1), &receipt)?).await?;
    tx.finish()?;
    tokio::time::timeout(Duration::from_secs(5), client.closed()).await?;
    assert_eq!(link.finish_poll(empty), Ok(Some(receipt)));
    assert_eq!(link.try_poll(), Err("reliable stream read failed"));
    Ok(())
}

#[tokio::test]
async fn reliable_write_failure_reaches_the_poller() -> Outcome<()> {
    let (_ep, _peer, _client, _tx, mut link) = loopback_link().await?;
    let first = tokio::time::timeout(Duration::from_secs(5), link.incoming.recv()).await?;
    assert_eq!(first, Some(Reliable::Resync));
    let mut oversized = Agreement::from(&crate::agreement_tests::manifest());
    oversized.track = "x".repeat(MAX_STREAM);
    assert!(link.send(Reliable::Loaded(Box::new(oversized))));
    tokio::time::timeout(Duration::from_secs(5), link.conn.closed()).await?;
    assert_eq!(link.try_poll(), Err("reliable stream write failed"));
    Ok(())
}

#[tokio::test]
async fn stalled_writer_is_bounded() -> Outcome<()> {
    // A current-thread runtime cannot run the writer until this test yields.
    let (_ep, _peer, _client, _tx, mut link) = loopback_link().await?;
    for i in 0..=255 {
        link.datagram(vec![i]);
    }
    assert_eq!(&*link.latest.borrow(), &[255]);
    for _ in 0..64 {
        assert!(link.send(Reliable::Resync));
    }
    assert!(!link.send(Reliable::Resync));
    assert_eq!(link.try_poll(), Err("slow consumer"));
    assert!(link.conn.close_reason().is_some());
    Ok(())
}

#[test]
fn preparation_requires_current_driver_without_spending_retry() -> Outcome<()> {
    let mut ticket = Ticket::new(8)?;
    let old = ticket.initial();
    let next = ticket.rotate(8, &old, false)?;
    let request = |seat, token| Preparing {
        reloading: seat,
        token,
    };
    assert!(!ticket.current(&request(8, old)));
    assert!(!ticket.current(&request(7, next)));
    let watch = Ticket::new(0)?;
    assert!(!watch.current(&request(0, watch.initial())));
    assert!(ticket.current(&request(8, next)));
    assert!(ticket.reclaim(8, &old, false, true)? == next);
    Ok(())
}

#[test]
fn m5_ticket_lost_before_save() -> Outcome<()> {
    let mut t = Ticket::new(2)?;
    let old = t.initial();
    let next = t.rotate(2, &old, false)?;
    assert!(t.reclaim(2, &old, false, false).is_err());
    for (seat, token) in [(2, old), (1, next), (2, [0; 32])] {
        let error = t
            .reclaim(seat, &token, true, true)
            .err()
            .ok_or("invalid invite admitted")?;
        assert_eq!(error.to_string(), invalid_invitation());
    }
    let error = t
        .reclaim(2, &next, true, true)
        .err()
        .ok_or("retired driver admitted")?;
    assert!(error.to_string().contains("Driver marked DNF"));
    // No rejection consumed the current credential or the retry.
    assert!(next == t.reclaim(2, &old, false, true)?);
    assert!(t.reclaim(2, &old, false, true).is_err());
    t.rotate(2, &next, false)?;
    t.saved();
    assert!(t.reclaim(2, &next, false, true).is_err());
    Ok(())
}

fn rejection_message(reason: &str) -> String {
    let mut message = format!("Room rejected: {reason}");
    if matches!(
        reason,
        "Incompatible rules.items"
            | "Incompatible rules.items.seed"
            | "Incompatible rules.items.layout"
            | "Incompatible rules.teams"
            | "Incompatible rules.contact"
    ) {
        message.push_str(crate::player_text("rules"));
    }
    message
}

#[test]
fn rule_mismatches_suggest_the_host_file_without_changing_revision_errors() {
    assert!(rejection_message("Incompatible rules.items").contains("--rules"));
    assert!(rejection_message("Incompatible rules.items.seed").contains("--rules"));
    assert_eq!(
        rejection_message("Incompatible rules.items.revision"),
        "Room rejected: Incompatible rules.items.revision"
    );
}
