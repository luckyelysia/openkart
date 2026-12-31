//! Private, per-seat LAN invitations. The code never travels over the
//! network. A TCP connection to the game port receives only sealed packets.
use super::{runtime, Invite, Rules};
use crate::{
    player_text,
    transport::{self, Outcome},
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64, Engine};
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_128_GCM};
use serde::{Deserialize, Serialize};
use std::{
    net::{IpAddr, SocketAddr},
    path::Path,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpSocket, TcpStream},
    time::timeout,
};

const PREFIX: &str = "OK1-";
const LIMIT: usize = 512 * 1024;

#[derive(Clone, Copy, Default)]
pub(super) enum Mode {
    #[default]
    Off,
    Guest,
    All,
}

fn invalid() -> &'static str {
    player_text("bad_code")
}

fn address_bytes(addr: SocketAddr) -> Result<Vec<u8>, &'static str> {
    let mut raw = match addr.ip() {
        IpAddr::V4(ip) if ip.is_private() || ip.is_loopback() || ip.is_link_local() => {
            ip.octets().to_vec()
        }
        IpAddr::V6(ip) if ip.is_loopback() || ip.is_unique_local() => ip.octets().to_vec(),
        _ => return Err(player_text("code_address")),
    };
    if addr.port() == 0 {
        return Err(invalid());
    }
    raw.extend(addr.port().to_be_bytes());
    Ok(raw)
}

struct Code {
    address: SocketAddr,
    key: LessSafeKey,
    aad: Vec<u8>,
}

impl Code {
    fn new(address: SocketAddr, secret: &[u8]) -> Result<Self, &'static str> {
        let mut aad = PREFIX.as_bytes().to_vec();
        aad.extend(address_bytes(address)?);
        let key = LessSafeKey::new(UnboundKey::new(&AES_128_GCM, secret).map_err(|_| invalid())?);
        Ok(Self { address, key, aad })
    }

    fn parse(text: &str) -> Result<Self, &'static str> {
        let encoded = text.strip_prefix(PREFIX).ok_or_else(invalid)?;
        if !matches!(encoded.len(), 30 | 46) {
            return Err(invalid());
        }
        let raw = B64.decode(encoded).map_err(|_| invalid())?;
        let (endpoint, secret) = raw.split_at(raw.len() - 16);
        let (ip, port) = endpoint.split_at(endpoint.len() - 2);
        let ip = match ip.len() {
            4 => IpAddr::from(<[u8; 4]>::try_from(ip).unwrap()),
            16 => IpAddr::from(<[u8; 16]>::try_from(ip).unwrap()),
            _ => return Err(invalid()),
        };
        Self::new(
            SocketAddr::new(ip, u16::from_be_bytes([port[0], port[1]])),
            secret,
        )
    }

    // Each seat gets a fresh key and nonce. Seal once, then serve the same
    // ciphertext to every reader until the race starts.
    fn issue(addr: SocketAddr, mut bytes: Vec<u8>) -> Outcome<(String, String)> {
        let random = transport::random()?;
        let secret = &random[..16];
        let code = Self::new(addr, secret)?;
        let nonce = &random[16..28];
        code.key
            .seal_in_place_append_tag(
                Nonce::try_assume_unique_for_key(nonce).map_err(|_| invalid())?,
                Aad::from(&code.aad),
                &mut bytes,
            )
            .map_err(|_| invalid())?;
        let mut raw = address_bytes(addr)?;
        raw.extend(secret);
        Ok((
            format!("{PREFIX}{}", B64.encode(raw)),
            B64.encode([nonce, &bytes].concat()),
        ))
    }

    fn open(&self, packet: &[u8]) -> Option<Invitation> {
        let mut data = B64.decode(packet).ok()?;
        let (nonce, sealed) = data.split_at_mut_checked(12)?;
        let plain = self
            .key
            .open_in_place(
                Nonce::try_assume_unique_for_key(nonce).ok()?,
                Aad::from(&self.aad),
                sealed,
            )
            .ok()?;
        serde_json::from_slice(plain).ok()
    }
}

#[derive(Serialize, Deserialize)]
struct Invitation {
    track: String,
    rules: Rules,
    invite: Invite,
}

pub(super) struct Lobby {
    task: tokio::task::JoinHandle<()>,
    pub codes: Vec<(u8, String)>,
}

impl Drop for Lobby {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Lobby {
    pub(super) fn publish(
        addr: SocketAddr,
        track: &str,
        rules: &Rules,
        invites: Vec<Invite>,
    ) -> Outcome<Self> {
        let socket = if addr.is_ipv4() {
            TcpSocket::new_v4()?
        } else {
            TcpSocket::new_v6()?
        };
        // Permit a new round on the same port after the last TCP close.
        #[cfg(unix)]
        socket.set_reuseaddr(true)?;
        let listener = socket
            .bind(addr)
            .and_then(|_| socket.listen(32))
            .map_err(|e| format!("{} {addr}: {e}", player_text("code_bind")))?;
        let addr = listener.local_addr()?;
        let mut body = Vec::new();
        let mut codes = Vec::new();
        for invite in invites {
            let seat = invite.seat;
            let data = Invitation {
                track: track.into(),
                rules: rules.clone(),
                invite,
            };
            let (code, packet) = Code::issue(addr, serde_json::to_vec(&data)?)?;
            body.extend(packet.bytes());
            body.push(b'\n');
            codes.push((seat, code));
        }
        if body.len() > LIMIT {
            return Err(player_text("code_size").into());
        }
        let task = tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let _ = timeout(Duration::from_secs(1), socket.write_all(&body)).await;
            }
        });
        Ok(Self { task, codes })
    }
}

pub struct Destination {
    pub address: String,
    pub track: String,
    pub pin: String,
}

/// Fetch and authenticate first. The caller owns a fresh private directory
/// for the normal client to rotate its ticket and save reconnect state.
pub fn receive(text: &str, dir: &Path) -> Outcome<Destination> {
    let code = Code::parse(text)?;
    let mut body = Vec::new();
    runtime()?
        .block_on(async {
            timeout(Duration::from_secs(4), async {
                let socket = TcpStream::connect(code.address).await?;
                socket.take((LIMIT + 1) as u64).read_to_end(&mut body).await
            })
            .await
        })
        .ok()
        .and_then(Result::ok)
        .ok_or(player_text("code_offline"))?;
    if body.len() > LIMIT {
        return Err(invalid().into());
    }
    let data = body
        .split(|&b| b == b'\n')
        .take(8)
        .find_map(|packet| code.open(packet))
        .ok_or_else(invalid)?;
    if data.track.is_empty()
        || data.track.starts_with('-')
        || data.track.chars().any(char::is_control)
        || data.invite.seat == 0
        || data.invite.seat > data.invite.count
        || data.invite.reconnect
    {
        return Err(invalid().into());
    }
    data.rules
        .validate_grid(data.invite.count)
        .map_err(|_| invalid())?;
    let pin = transport::fingerprint(&data.invite.cert);
    data.invite.save(&dir.join("invite.json"))?;
    std::fs::write(dir.join("rules.json"), serde_json::to_vec(&data.rules)?)?;
    Ok(Destination {
        address: code.address.to_string(),
        track: data.track,
        pin,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn invite(seat: u8) -> Invite {
        Invite {
            race: 17,
            count: 8,
            seat,
            cert: vec![1, 2, 3],
            token: [seat; 32],
            nicknames: Vec::new(),
            choices: None,
            reconnect: false,
        }
    }

    #[test]
    fn only_the_issued_code_opens_an_unmodified_invitation() -> Outcome<()> {
        let packet = serde_json::to_vec(&Invitation {
            track: "ring".into(),
            rules: Rules::default(),
            invite: invite(2),
        })?;
        for addr in ["127.0.0.1:4555", "[::1]:4555"] {
            let addr = addr.parse()?;
            let (text, sealed) = Code::issue(addr, packet.clone())?;
            let code = Code::parse(&text)?;
            assert_eq!(code.address, addr);
            assert_eq!(code.open(sealed.as_bytes()).unwrap().invite.seat, 2);
            let (other, _) = Code::issue(addr, packet.clone())?;
            assert!(Code::parse(&other)?.open(sealed.as_bytes()).is_none());
            let mut bytes = B64.decode(&sealed)?;
            bytes[13] ^= 1;
            assert!(code.open(B64.encode(bytes).as_bytes()).is_none());
        }
        for bad in ["", "OK1-", "OK1-********", "http://localhost"] {
            assert!(Code::parse(bad).is_err());
        }
        assert!(Code::issue("0.0.0.0:4555".parse()?, packet.clone()).is_err());
        assert!(Code::issue("192.0.2.1:4555".parse()?, packet).is_err());
        Ok(())
    }

    #[test]
    fn eight_players_receive_only_their_own_ticket_and_shared_rules() -> Outcome<()> {
        let rt = runtime()?;
        let rules = Rules {
            contact: true,
            profile_names: vec![Some("private".into())],
            ..Default::default()
        };
        let host = |addr| {
            let _guard = rt.enter();
            let drivers = (1..=8)
                .map(|seat| Invite {
                    choices: Some(vec![]),
                    ..invite(seat)
                })
                .collect();
            Lobby::publish(addr, "ring", &rules, drivers)
        };
        let lobby = host("127.0.0.1:0".parse()?)?;
        let old = lobby.codes[0].1.clone();
        let addr = Code::parse(&old)?.address;
        let root = std::env::temp_dir().join(transport::fingerprint(&transport::random()?));
        std::fs::create_dir(&root)?;
        assert_eq!(lobby.codes.len(), 8);
        for (seat, text) in &lobby.codes {
            let dir = root.join(seat.to_string());
            std::fs::create_dir(&dir)?;
            let dest = receive(text, &dir)?;
            assert_eq!(dest.address, addr.to_string());
            assert_eq!(dest.track, "ring");
            assert_eq!(dest.pin, transport::fingerprint(&[1, 2, 3]));
            let ticket = Invite::load(&dir.join("invite.json"))?;
            assert_eq!(ticket.seat, *seat);
            assert!(ticket.choices.is_some_and(|c| c.is_empty()));
            assert_eq!(ticket.token, [*seat; 32]);
            let received = Rules::load(Some(&dir.join("rules.json")))?;
            assert!(received.contact && received.profile_names.is_empty());
        }
        drop(lobby);
        drop(rt);
        let rt = runtime()?;
        let _next = {
            let _guard = rt.enter();
            Lobby::publish(addr, "ring", &rules, vec![invite(2)])?
        };
        assert!(receive(&old, &root).is_err());
        assert!(!root.join("invite.json").exists());
        std::fs::remove_dir_all(root)?;
        Ok(())
    }
}
