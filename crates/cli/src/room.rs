//! Adapt a direct invitation to the same race loader and desktop controls.
use super::RunArgs;
use openkart_direct::room::{self, NativeClient};
use openkart_runtime::{
    session::{
        feed::{FieldUpdate, RaceFeed},
        Action,
    },
    Race,
};

pub(super) fn configure(
    args: &mut RunArgs,
) -> Result<(room::Rules, room::Rules, Option<room::Source>), String> {
    let rules = room::Rules::load(args.rules.as_deref())?;
    let rules = match (&args.kart, &args.character) {
        (Some(k), Some(c)) => rules.with_defaults(k, c),
        _ => rules,
    };
    let focus = rules.display_rider(args.invite.as_deref().ok_or("missing invitation")?)?;
    // Reject invalid rosters before requesting a seat hold. A valid returning
    // driver still needs protection during pack discovery and scene loading.
    room::prepare_reconnect(
        args.connect.as_deref().ok_or("missing address")?,
        args.invite.as_deref().ok_or("missing invitation")?,
        args.pin.as_deref().ok_or("missing server fingerprint")?,
    )?;
    let source = if let Some(root) = &args.content {
        let (kart, character) = if let (Some(k), Some(c)) = (&args.kart, &args.character) {
            (k.clone(), c.clone())
        } else {
            let data = openkart_content::Collection::open(root).map_err(|e| e.to_string())?;
            let [_, k, c] = data
                .catalog()
                .select(args.track.as_deref(), None, None)
                .map_err(|e| e.to_string())?
                .ids;
            (k.into(), c.into())
        };
        let source = room::Source::Content {
            root: root.clone(),
            kart,
            character,
        };
        let (kart, character) = focus.selectors(&source);
        args.kart = Some(kart.into());
        args.character = Some(character.into());
        Some(source)
    } else {
        args.region = Some(room::REGION);
        args.kart = Some(focus.kart().into());
        args.character = Some(focus.character().into());
        args.laps = Some(room::LAPS);
        None
    };
    args.mode = Some(rules.mode().as_str().into());
    args.speed = Some("standard".into());
    args.ghost = Some("off".into());
    args.records = Some(super::RecordMode::Off);
    args.no_loadout_defaults = true;
    args.no_profile = true;
    Ok((rules, focus, source))
}

struct Connection {
    client: NativeClient,
    actions: std::path::PathBuf,
}

// Append to the full invite name so even an invitation named exactly like a
// cursor cannot be replaced. The pin has already been verified by the client.
fn action_file(invite: &std::path::Path, pin: &str, seat: u8) -> std::path::PathBuf {
    invite.with_added_extension(format!("openkart-{pin}-{seat}.actions"))
}

pub(super) fn attach(
    race: &mut Race,
    args: &RunArgs,
    source: room::Source,
    track: &str,
    rules: room::Rules,
) -> Result<(), String> {
    let invite = args.invite.as_deref().ok_or("missing invitation")?;
    let pin = args.pin.as_deref().ok_or("missing server fingerprint")?;
    let client = NativeClient::with_source(
        args.connect.as_deref().ok_or("missing address")?,
        track,
        source.clone(),
        invite,
        pin,
        rules.clone(),
    )?;
    let slot = client.seat().checked_sub(1).map(usize::from);
    // The summary describes the focused car, including for a spectator.
    // Use the frozen invitation label just like the in-race roster.
    let focus = slot.unwrap_or(0);
    let name = client.nicknames().get(focus).map_or("", String::as_str);
    race.set_nickname(&openkart_runtime::room_nickname(focus, name)?)?;
    // The verified server fingerprint and the original seat (zero for a
    // spectator) stay stable when the invitation token rotates.
    let actions = action_file(invite, pin, client.seat());
    race.follow_field_with_peers(
        client.count().into(),
        slot,
        Connection { client, actions },
        rules.other_drivers(&source, track, focus, true),
    )
}

impl RaceFeed for Connection {
    fn driver_action_file(&self) -> Option<&std::path::Path> {
        Some(&self.actions)
    }

    fn lobby_ready(&self) -> Option<(u8, u8)> {
        self.client.lobby_ready()
    }
    fn lobby_remaining(&self) -> Option<std::time::Duration> {
        self.client.lobby_remaining()
    }

    fn nicknames(&self) -> &[String] {
        self.client.nicknames()
    }

    fn bind_grid(&mut self, grid: &openkart_runtime::authority::GridBinding) -> Result<(), String> {
        self.client.bind_grid(grid)
    }
    fn manifest(&self) -> Option<&openkart_runtime::authority::Manifest> {
        self.client.manifest()
    }
    fn item_teams(&self) -> bool {
        self.client.item_teams()
    }
    fn item_boxes(&self) -> Option<&[[f64; 3]]> {
        self.client.item_boxes()
    }
    fn reconnecting(&self) -> bool {
        self.client.reconnecting()
    }
    fn start(&mut self) -> Result<(), String> {
        self.client.start()
    }
    fn drive(&mut self, action: Action) -> Result<(), String> {
        self.client.drive(action.mask())
    }
    fn reset(&mut self) -> Result<(), String> {
        self.client.reset()
    }
    fn poll(&mut self) -> Result<Option<FieldUpdate>, String> {
        let Some(frame) = self.client.poll()? else {
            return Ok(None);
        };
        let receipt = if let Some(result) = frame.receipt {
            let mut ranks = vec![None; frame.frames.len()];
            let mut seen = vec![false; ranks.len()];
            for event in result.ranked {
                let i = usize::from(event.slot);
                if i >= ranks.len() || seen[i] {
                    return Err("Invalid finisher slot".into());
                }
                seen[i] = true;
                ranks[i] = Some(event.rank);
            }
            for seat in result.dnf {
                let i = usize::try_from(seat)
                    .ok()
                    .and_then(|n| n.checked_sub(1))
                    .ok_or("Invalid DNF seat")?;
                if i >= ranks.len() || seen[i] {
                    return Err("Invalid DNF slot".into());
                }
                seen[i] = true;
            }
            if seen.contains(&false) {
                return Err("Incomplete race receipt".into());
            }
            Some(ranks)
        } else {
            None
        };
        Ok(Some(FieldUpdate {
            step: frame.step,
            status: frame.status,
            frames: frame.frames,
            receipt,
        }))
    }
}

#[test]
fn action_file_never_reuses_the_rotated_invitation() -> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    let pin = "b".repeat(64);
    let invite = dir.path().join(format!(".openkart-{pin}-1.actions"));
    std::fs::write(&invite, b"rotated invitation")?;
    let path = action_file(&invite, &pin, 1);
    assert_ne!(path, invite);
    assert_ne!(path, action_file(&invite, &pin, 0));
    assert_ne!(path, action_file(&invite, &"c".repeat(64), 1));
    std::fs::write(&path, b"cursor")?;
    assert_eq!(std::fs::read(&invite)?, b"rotated invitation");
    Ok(())
}
