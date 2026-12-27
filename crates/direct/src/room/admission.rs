use super::*;
use openkart_race_host::authority::AdmissionKind;

impl Rules {
    fn selection_context(&self, source: &Source, slot: usize) -> String {
        let row = self.at(slot);
        let (kart, character) = row.selectors(source);
        let explicit = row.rider.as_ref();
        let origin = match (
            explicit.is_some_and(|r| r.kart.is_some()),
            explicit.is_some_and(|r| r.character.is_some()),
        ) {
            (true, true) => "explicit",
            (false, false) => "default",
            (true, false) => "explicit-kart/default-character",
            (false, true) => "default-kart/explicit-character",
        };
        format!("source={origin} kart={kart} character={character}")
    }

    pub(super) fn preflight_error(
        &self,
        source: &Source,
        track: &str,
        error: AdmissionError,
    ) -> String {
        let selection = match error.selection {
            Some(i) => format!("{} {}", i + 1, self.selection_context(source, i)),
            None => {
                let rows = self
                    .selection_slots(None)
                    .map(|i| format!("[{} {}]", i + 1, self.selection_context(source, i)))
                    .collect::<Vec<_>>()
                    .join(" ");
                format!("all {rows}")
            }
        };
        let pack = match source {
            Source::Legacy(_) => "legacy",
            Source::Content { .. } => "content",
        };
        let hint = match error.kind {
            AdmissionKind::MissingKartIdentity => {
                ". Select a kart with a numeric item ID in this pack or use speed mode."
            }
            _ if error.message.contains("missing kart asset") => {
                ". Select an available kart in --rules."
            }
            _ => "",
        };
        format!(
            "Room preflight seat={selection} mode={} pack={pack} track={track}: {error}{hint}",
            self.mode().as_str()
        )
    }

    pub fn other_drivers<'a>(
        &'a self,
        source: &'a Source,
        track: &'a str,
        focus: usize,
        display: bool,
    ) -> impl Iterator<Item = Result<PreparedRace, String>> + 'a {
        self.drivers(source, track, Some(focus), display)
            .zip(self.selection_slots(Some(focus)))
            .map(move |(peer, slot)| {
                peer.map_err(|e| {
                    self.preflight_error(source, track, AdmissionError::new(Some(slot), e))
                })
            })
    }

    // The presence of per-seat rows decides the selection mode, never
    // equality of their values. A display already owns its focus vehicle.
    pub(super) fn selection_slots(
        &self,
        focus: Option<usize>,
    ) -> impl Iterator<Item = usize> + Clone {
        let count = match &self.riders {
            Some(rows) => rows.len(),
            None if focus.is_some() => 0,
            None => 1,
        };
        (0..count).filter(move |slot| Some(*slot) != focus)
    }

    // Both the desktop and the independent admission pass consume the same
    // bounded reader. Never carry a reader or an admitted grid across passes.
    fn drivers(&self, source: &Source, track: &str, omit: Option<usize>, display: bool) -> Drivers {
        let slots = self.selection_slots(omit);
        let remaining = slots.clone().count();
        let (send, recv) = std::sync::mpsc::sync_channel(0);
        let mut reader = Drivers {
            recv: Some(recv),
            worker: None,
            remaining,
            error: None,
        };
        if remaining == 0 {
            return reader;
        }
        let (rules, source, track) = (self.clone(), source.clone(), track.to_owned());
        match std::thread::Builder::new()
            .name("grid-reader".into())
            .spawn(move || {
                let mut grid = GridReader::new(&source, &track, remaining, rules.options());
                for slot in slots {
                    let peer = grid.load(&rules.at(slot), &source, &track, display);
                    let stop = peer.is_err();
                    if send.send(peer).is_err() || stop {
                        break;
                    }
                }
            }) {
            Ok(worker) => reader.worker = Some(worker),
            Err(e) => reader.error = Some(e.to_string()),
        }
        reader
    }
}

pub(super) fn preflight(
    rules: &Rules,
    source: Source,
    track: &str,
    count: u8,
    race: RaceId,
) -> Outcome<(PreparedRace, Authority)> {
    prepare(rules, source.clone(), track, count, race)
        .map_err(|e| rules.preflight_error(&source, track, e).into())
}

pub(super) fn prepare(
    rules: &Rules,
    source: Source,
    track: &str,
    count: u8,
    race: RaceId,
) -> Result<(PreparedRace, Authority), AdmissionError> {
    let roster = rules.roster(count, race)?;
    let mut drivers = rules.drivers(&source, track, None, false);
    let mut p = drivers
        .next()
        .unwrap_or_else(|| Err("Missing primary driver".into()))
        .map_err(|e| AdmissionError::new(Some(0), e))?;
    let a = configure_grid(&mut p, roster, rules, drivers)?;
    // Speed grids have at least two drivers and item grids publish item rules.
    // Both sides of the room use ordered world baselines for every seat.
    debug_assert!(requires_baselines(a.manifest()));
    Ok((p, a))
}

pub(super) fn configure_grid(
    p: &mut PreparedRace,
    roster: Roster,
    rules: &Rules,
    peers: impl Iterator<Item = Result<PreparedRace, String>>,
) -> Result<Authority, AdmissionError> {
    let mut a = p.authority_with_peers_detailed(roster, POLICY, LIMITS, peers)?;
    if rules.contact {
        a.enable_car_contact()?;
    }
    if let Some(items) = &rules.items {
        a.enable_items_detailed(items.seed, items.boxes.clone())?;
    }
    Ok(a)
}

#[test]
fn identity_hint_depends_on_kind_even_with_identical_messages() {
    let rules = Rules {
        riders: Some(vec![Rider::default(); 8]),
        ..Default::default()
    };
    let render = |e| rules.preflight_error(&Source::legacy("unused"), "ring", e);
    let error = || AdmissionError::new(Some(7), "missing kart item identity".into());
    assert!(!render(error()).contains("numeric item ID"));
    let mut identity = error();
    identity.kind = AdmissionKind::MissingKartIdentity;
    let text = render(identity);
    assert!(text.contains("seat=8 ") && text.contains("numeric item ID"));
}
