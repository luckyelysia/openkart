//! Exclusive append-only journal. One writer per room, off other rooms' clocks.
use super::*;
use openkart_race_host::authority::{valid_finish_segment, MemoryResults, Receipt};
use std::{
    fs::File,
    io::{Read, Write},
    path::Path,
    sync::Arc,
};
use transport::Outcome;

#[derive(Serialize, Deserialize, PartialEq)]
struct Pending {
    race: u64,
    manifest: Agreement,
    result: Finish,
    // Finish exposes interpolated time only. Preserve every GatePass field
    // as well, so distinct authority payloads cannot alias on replay.
    passes: Vec<([u64; 3], bool)>,
}
impl From<&Results> for Pending {
    fn from(r: &Results) -> Self {
        Self {
            race: r.manifest.roster.race().0,
            manifest: Agreement::from(&r.manifest),
            result: Finish::from(r),
            passes: r
                .finishers
                .iter()
                .map(|e| {
                    (
                        [e.pass.fraction, e.pass.t0, e.pass.t1].map(f64::to_bits),
                        e.pass.finish,
                    )
                })
                .collect(),
        }
    }
}

impl Pending {
    fn validate_passes(&self) -> Outcome<()> {
        if self.passes.len() != self.result.ranked.len() {
            return Err("Invalid finish pass count in WAL".into());
        }
        for (&(bits, finish), event) in self.passes.iter().zip(&self.result.ranked) {
            let [fraction, t0, t1] = bits.map(f64::from_bits);
            // Match GatePass::time_ms in finish order, independent of grid slots.
            let time_ms = t0 + fraction * (t1 - t0);
            if !finish || !valid_finish_segment(fraction, t0, t1) || time_ms != event.time_ms {
                return Err("Invalid finish pass in WAL".into());
            }
        }
        Ok(())
    }
}

pub struct Wal {
    file: File,
    records: BTreeMap<u64, Pending>,
    poisoned: bool,
}
impl Wal {
    pub fn open(path: &Path) -> Outcome<Self> {
        let file = File::options()
            .read(true)
            .append(true)
            .create(true)
            .open(path)?;
        file.try_lock()?;
        #[cfg(unix)]
        File::open(
            path.parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new(".")),
        )?
        .sync_all()?;
        Self::replay(file)
    }
    fn replay(mut file: File) -> Outcome<Self> {
        let mut bytes = vec![];
        file.read_to_end(&mut bytes)?;
        let mut records = BTreeMap::new();
        let mut pending = None;
        for line in bytes.split_inclusive(|b| *b == b'\n') {
            let body = line.strip_suffix(b"\n").ok_or("incomplete WAL tail")?;
            if let Some((p, hash)) = pending.take() {
                if body != format!("commit {hash}").as_bytes() {
                    return Err("bad WAL commit".into());
                }
                let p: Pending = p;
                records.insert(p.race, p);
            } else {
                let line = std::str::from_utf8(body)?;
                let (hash, json) = line.split_once(' ').ok_or("bad WAL record")?;
                if hash != transport::fingerprint(json.as_bytes()) {
                    return Err("bad WAL checksum".into());
                }
                let p: Pending = serde_json::from_str(json)
                    .map_err(|e| format!("Incompatible WAL record: {e}"))?;
                p.manifest.check_rules()?;
                let roster = p.manifest.roster(RaceId(p.race))?;
                p.result.validated_ranks(&roster)?;
                p.result.validate_details(roster.entries().len())?;
                p.validate_passes()?;
                let teams = TeamScore::from_ranked_slots(
                    &roster,
                    p.manifest.rules.items.is_some(),
                    p.result.ranked.iter().map(|e| (e.slot, e.rank)),
                )?;
                if p.result.teams != teams || p.result.winning_team != TeamScore::winner(&teams) {
                    return Err("Invalid team settlement in WAL".into());
                }
                if records.contains_key(&p.race) {
                    return Err("duplicate WAL record".into());
                }
                pending = Some((p, hash));
            }
        }
        file.sync_all()?;
        if let Some((p, hash)) = pending {
            writeln!(file, "commit {hash}")?;
            file.sync_all()?;
            records.insert(p.race, p);
        }
        Ok(Self {
            file,
            records,
            poisoned: false,
        })
    }
    pub fn receipts(&self) -> impl Iterator<Item = (RaceId, &Finish)> {
        self.records.iter().map(|(&id, p)| (RaceId(id), &p.result))
    }
    fn stage(&mut self, p: &Pending) -> Outcome<String> {
        self.poisoned = true;
        let json = serde_json::to_string(p)?;
        let hash = transport::fingerprint(json.as_bytes());
        writeln!(self.file, "{hash} {json}")?;
        self.file.sync_all()?;
        Ok(hash)
    }
    pub fn commit(&mut self, r: Arc<Results>) -> Outcome<Receipt> {
        let result = Finish::from(r.as_ref());
        self.commit_room(r, &result)
    }

    pub(crate) fn commit_room(&mut self, r: Arc<Results>, result: &Finish) -> Outcome<Receipt> {
        if self.poisoned {
            return Err("reopen WAL after failed write".into());
        }
        result.validated_ranks(&r.manifest.roster)?;
        result.validate_details(r.manifest.roster.entries().len())?;
        // Check team standings before writing either part of the record.
        let receipt = MemoryResults::default().commit(r.clone())?;
        let mut p = Pending::from(r.as_ref());
        p.result.details_by_seat.clone_from(&result.details_by_seat);
        p.result.perfect = result.perfect;
        if &p.result != result {
            return Err("Room result disagrees with authority".into());
        }
        p.manifest.check_rules()?;
        if let Some(old) = self.records.get(&p.race) {
            if old != &p {
                return Err("conflicting result".into());
            }
        } else {
            let hash = self.stage(&p)?;
            writeln!(self.file, "commit {hash}")?;
            self.file.sync_all()?;
            self.records.insert(p.race, p);
            self.poisoned = false;
        }
        // Only race-host can issue its opaque in-process acknowledgement.
        Ok(receipt)
    }
}

#[cfg(test)]
pub(super) fn load_and_advance_to_pending(
    a: &mut Authority,
    m: &Manifest,
) -> Outcome<Arc<Results>> {
    let race = m.roster.race();
    a.begin_loading(0)?;
    for e in m.roster.entries() {
        a.loaded(0, race, e.participant, m)?;
    }
    for t in 1..=500 {
        a.advance(race, t, &[])?;
        if let Some(results) = a.pending() {
            return Ok(results);
        }
    }
    Err("no pending results after 500 steps".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn team_manifest(ids: Vec<u8>) -> Outcome<Manifest> {
        let mut manifest = crate::agreement_tests::manifest();
        manifest.rules.teams.as_mut().unwrap().ids.clone_from(&ids);
        manifest.roster = Roster::new(
            manifest.roster.race(),
            (0..ids.len() as u8)
                .map(|slot| Entry {
                    slot,
                    participant: ParticipantId(u64::from(slot) + 1),
                    vehicle: VehicleId(u64::from(slot) + 21),
                })
                .collect(),
        )?
        .with_teams(ids)?;
        Ok(manifest)
    }

    fn individual_manifest() -> Outcome<Manifest> {
        let mut m = crate::agreement_tests::manifest();
        m.rules.teams = None;
        m.roster = Roster::new(m.roster.race(), m.roster.entries().to_vec())?;
        Ok(m)
    }

    fn pending(m: &Manifest, finished: usize) -> Outcome<Pending> {
        let (ranked, dnf) = m.roster.entries().split_at(finished);
        let ranked: Vec<_> = ranked
            .iter()
            .enumerate()
            .map(|(i, e)| Event {
                id: i as u64,
                step: i as u32,
                slot: e.slot,
                gate: 1,
                lap: 1,
                time_ms: i as f64,
                rank: i as u8 + 1,
            })
            .collect();
        let teams = TeamScore::from_ranked_slots(
            &m.roster,
            m.rules.items.is_some(),
            ranked.iter().map(|e| (e.slot, e.rank)),
        )?;
        Ok(Pending {
            race: m.roster.race().0,
            manifest: Agreement::from(m),
            result: Finish {
                steps: m.roster.entries().len() as u32,
                ranked,
                dnf: dnf.iter().map(|e| e.participant.0).collect(),
                winning_team: TeamScore::winner(&teams),
                teams,
                perfect: None,
                details_by_seat: vec![],
            },
            passes: (0..finished)
                .map(|i| ([0, (i as f64).to_bits(), (i as f64).to_bits()], true))
                .collect(),
        })
    }

    fn recover(p: &Pending, rejection: Option<&str>) -> Outcome<()> {
        let path = std::env::temp_dir().join(transport::fingerprint(&transport::random()?));
        let hash = Wal::open(&path)?.stage(p)?;
        let mut expected = std::fs::read(&path)?;
        if let Some(reason) = rejection {
            let err = Wal::open(&path).err().unwrap().to_string();
            assert!(err.contains(reason), "{err}");
            assert_eq!(std::fs::read(&path)?, expected);
        } else {
            writeln!(expected, "commit {hash}")?;
            for _ in 0..2 {
                let wal = Wal::open(&path)?;
                assert_eq!(
                    wal.receipts().collect::<Vec<_>>(),
                    [(RaceId(p.race), &p.result)]
                );
                // Windows blocks reads through a second handle while the WAL is locked.
                drop(wal);
                assert_eq!(std::fs::read(&path)?, expected);
            }
        }
        std::fs::remove_file(path)?;
        Ok(())
    }

    #[test]
    fn as03_missing_pass() -> Outcome<()> {
        let mut p = pending(&individual_manifest()?, 1)?;
        p.passes.clear();
        recover(&p, Some("pass count"))
    }

    #[test]
    fn as03_extra_pass() -> Outcome<()> {
        let mut p = pending(&individual_manifest()?, 1)?;
        p.passes.push(p.passes[0]);
        recover(&p, Some("pass count"))
    }

    #[test]
    fn as03_non_finish_pass() -> Outcome<()> {
        let mut p = pending(&individual_manifest()?, 2)?;
        p.passes[1].1 = false;
        recover(&p, Some("finish pass"))
    }

    #[test]
    fn as03_non_finite_pass() -> Outcome<()> {
        let mut p = pending(&individual_manifest()?, 1)?;
        for field in 0..3 {
            for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
                p.passes[0].0 = [0; 3];
                p.passes[0].0[field] = value.to_bits();
                recover(&p, Some("finish pass"))?;
            }
        }
        // Finite endpoints can overflow when computing the segment duration.
        p.passes[0].0 = [0.5, -f64::MAX, f64::MAX].map(f64::to_bits);
        recover(&p, Some("finish pass"))
    }

    #[test]
    fn as03_time_must_match_each_pass_in_finish_order() -> Outcome<()> {
        let mut p = pending(&individual_manifest()?, 2)?;
        p.passes.swap(0, 1);
        recover(&p, Some("finish pass"))?;
        p.passes.swap(0, 1);
        p.result.ranked[1].time_ms = 1.0 + f64::EPSILON;
        recover(&p, Some("finish pass"))
    }

    #[test]
    fn recovery_rejects_impossible_segments_even_when_times_match() -> Outcome<()> {
        let mut p = pending(&individual_manifest()?, 1)?;
        for (fraction, t0, t1) in [
            (-0.5_f64, 10., 12.),
            (1.5, 0., 16.),
            (0.5, 16., 0.),
            (0.5, -1., 16.),
        ] {
            p.passes[0].0 = [fraction, t0, t1].map(f64::to_bits);
            p.result.ranked[0].time_ms = t0 + fraction * (t1 - t0);
            recover(&p, Some("finish pass"))?;
        }
        Ok(())
    }

    #[test]
    fn recovery_and_projection_reject_out_of_order_finishes() -> Outcome<()> {
        let m = individual_manifest()?;
        let mut p = pending(&m, 2)?;
        for (i, fraction) in [0.75_f64, 0.25].into_iter().enumerate() {
            p.passes[i].0 = [fraction, 0., 16.].map(f64::to_bits);
            p.result.ranked[i].time_ms = fraction * 16.;
        }
        for (first, second) in [(0, 0), (1, 0), (0, p.result.steps)] {
            p.result.ranked[0].step = first;
            p.result.ranked[1].step = second;
            assert!(p.result.validated_ranks(&m.roster).is_err());
            recover(&p, Some("Invalid finish order"))?;
        }
        p.result.ranked[1].step = 0;
        p.result.ranked[1].time_ms = p.result.ranked[0].time_ms;
        p.passes[1] = p.passes[0];
        recover(&p, None)
    }

    #[test]
    fn as03_committed_bad_pass_is_rejected_without_writing() -> Outcome<()> {
        let mut p = pending(&individual_manifest()?, 1)?;
        p.passes.clear();
        let path = std::env::temp_dir().join(transport::fingerprint(&transport::random()?));
        let mut wal = Wal::open(&path)?;
        let hash = wal.stage(&p)?;
        writeln!(wal.file, "commit {hash}")?;
        drop(wal);
        let bytes = std::fs::read(&path)?;
        assert!(Wal::open(&path).is_err());
        assert_eq!(std::fs::read(&path)?, bytes);
        std::fs::remove_file(path)?;
        Ok(())
    }

    #[test]
    fn as03_sparse_slots_in_finish_order_and_all_dnf_recover() -> Outcome<()> {
        let mut m = individual_manifest()?;
        let mut entries = m.roster.entries().to_vec();
        entries[1].slot = 7;
        m.roster = Roster::new(m.roster.race(), entries)?;
        let mut p = pending(&m, 2)?;
        p.result.ranked[0].slot = 7;
        p.result.ranked[1].slot = 0;
        p.passes[0].0 = [0.25_f64, 0.25, 1.25].map(f64::to_bits);
        p.result.ranked[0].time_ms = 0.5;
        recover(&p, None)?;
        recover(&pending(&m, 0)?, None)
    }

    #[test]
    fn ranked_participant_cannot_also_dnf_in_a_checksummed_pending_record() -> Outcome<()> {
        let m = crate::agreement_tests::manifest();
        let mut p = pending(&m, 1)?;
        assert_eq!(p.result.validated_ranks(&m.roster)?, [Some(1), None]);
        recover(&p, None)?;
        // Slot 0 is participant 1. Staging recomputes the checksum, and the
        // team standings still agree with the sole finisher.
        p.result.dnf = vec![1];
        recover(&p, Some("Duplicate result"))
    }

    #[test]
    fn individual_recovery_requires_exactly_one_result_per_racer() -> Outcome<()> {
        let m = individual_manifest()?;
        let mut p = pending(&m, 2)?;
        p.result.ranked[1].slot = 2;
        recover(&p, Some("Unknown finisher slot"))?;
        p.result.ranked[1].slot = 0;
        recover(&p, Some("Invalid finish order"))?;
        p.result.ranked[1].slot = 1;
        for rank in [0, 1, 3] {
            p.result.ranked[1].rank = rank;
            recover(&p, Some("Invalid finish order"))?;
        }
        let mut p = pending(&m, 0)?;
        recover(&p, None)?;
        p.result.dnf = vec![1, 1];
        recover(&p, Some("Duplicate result"))?;
        p.result.dnf = vec![1, 3];
        recover(&p, Some("Unknown participant"))?;
        p.result.dnf = vec![1];
        recover(&p, Some("Incomplete race receipt"))
    }

    #[test]
    fn receipt_uses_roster_order_for_sparse_slots_and_participant_ids() -> Outcome<()> {
        let mut m = individual_manifest()?;
        let mut entries = m.roster.entries().to_vec();
        entries[0].participant = ParticipantId(91);
        entries[1].participant = ParticipantId(42);
        entries[1].slot = 7;
        m.roster = Roster::new(m.roster.race(), entries)?;
        let mut p = pending(&m, 1)?;
        p.result.ranked[0].slot = 7;
        p.result.dnf = vec![91];
        assert_eq!(p.result.validated_ranks(&m.roster)?, [None, Some(1)]);
        recover(&p, None)?;
        p.result.dnf = vec![42];
        recover(&p, Some("Duplicate result"))
    }

    #[test]
    fn individual_commit_rejects_duplicate_dnfs_before_writing() -> Outcome<()> {
        let path = std::env::temp_dir().join(transport::fingerprint(&transport::random()?));
        let mut wal = Wal::open(&path)?;
        let mut results = Results {
            manifest: individual_manifest()?,
            steps: 2,
            finishers: vec![],
            dnf: vec![ParticipantId(1), ParticipantId(1)],
            teams: vec![],
        };
        assert!(wal.commit(Arc::new(results.clone())).is_err());
        assert_eq!(wal.file.metadata()?.len(), 0);
        results.dnf[1] = ParticipantId(2);
        let results = Arc::new(results);
        let receipt = wal.commit(results.clone())?;
        drop(wal);
        let bytes = std::fs::read(&path)?;
        assert_eq!(Wal::open(&path)?.commit(results)?, receipt);
        assert_eq!(std::fs::read(&path)?, bytes);
        std::fs::remove_file(path)?;
        Ok(())
    }

    #[test]
    fn team_recovery_preserves_two_and_eight_seat_scoring() -> Outcome<()> {
        for (ids, points) in [
            (vec![1, 2], [10, 8]),
            (vec![1, 2, 2, 2, 2, 1, 1, 1], [16, 23]),
        ] {
            let m = team_manifest(ids)?;
            let p = pending(&m, m.roster.entries().len())?;
            assert_eq!(
                p.result.teams.iter().map(|s| s.points).collect::<Vec<_>>(),
                points
            );
            assert_eq!(p.result.winning_team, Some(1));
            recover(&p, None)?;
            let p = pending(&m, 0)?;
            assert_eq!(p.result.winning_team, None);
            recover(&p, None)?;
        }
        Ok(())
    }

    #[test]
    fn team_journal_rechecks_winner_before_completing_a_pending_write() -> Outcome<()> {
        let mut manifest = team_manifest(vec![1, 2, 2, 1])?;
        let mut pending = pending(&manifest, 3)?;
        assert_eq!(
            pending.result.teams,
            [
                TeamScore {
                    team_id: 1,
                    points: 10,
                    best_rank: Some(1),
                },
                TeamScore {
                    team_id: 2,
                    points: 14,
                    best_rank: Some(2),
                },
            ]
        );
        recover(&pending, None)?;
        for revision in 0..openkart_race_host::match_rules::ITEM_REVISION {
            pending.manifest.rules.items.as_mut().unwrap().revision = revision;
            pending.manifest.rules_digest = pending.manifest.rules.digest();
            recover(&pending, Some("Incompatible rules.items.revision"))?;
        }
        pending.manifest = Agreement::from(&manifest);
        pending.result.winning_team = Some(2);
        recover(&pending, Some("team settlement"))?;
        pending.result.teams.reverse();
        recover(&pending, Some("team settlement"))?;
        manifest.rules.items = None;
        pending.manifest = Agreement::from(&manifest);
        recover(&pending, None)
    }

    #[test]
    #[ignore = "P3563"]
    fn m5_wal_restart() -> Outcome<()> {
        restart(false)?;
        restart(true)
    }

    fn restart(with_items: bool) -> Outcome<()> {
        let mut a = crate::m3::authority(&mut crate::m3::load()?, 2)?;
        if with_items {
            a.enable_items(0, vec![[1e5; 3]])?;
        }
        let m = a.manifest().clone();
        let race = m.roster.race();
        let r = load_and_advance_to_pending(&mut a, &m)?;
        let path = std::env::temp_dir().join(format!(
            "m5-{}.wal",
            transport::fingerprint(&transport::random()?)
        ));
        let pending = Pending::from(r.as_ref());
        for physics in [1, 5, 6] {
            let mut obsolete = (*r).clone();
            obsolete.manifest.rules.physics = physics;
            let error = Wal::open(&path)?.commit(Arc::new(obsolete)).err().unwrap();
            assert!(error.to_string().contains("rules.physics"));
            assert_eq!(std::fs::metadata(&path)?.len(), 0);
        }
        Wal::open(&path)?.stage(&pending)?;
        let mut wal = Wal::open(&path)?;
        assert_eq!(
            wal.receipts().next(),
            Some((race, &Finish::from(r.as_ref())))
        );
        if with_items {
            let mut changed = (*r).clone();
            changed.manifest.rules.items.as_mut().unwrap().seed += 1;
            assert!(wal.commit(Arc::new(changed)).is_err());
        }
        let first = wal.commit(r.clone())?;
        drop(wal);
        let mut wal = Wal::open(&path)?;
        assert_eq!(first, wal.commit(r.clone())?);
        let mut bad = (*r).clone();
        bad.steps += 1;
        assert!(wal.commit(Arc::new(bad)).is_err());
        assert_eq!(wal.receipts().count(), 1);
        wal.file.write_all(b"partial")?;
        drop(wal);
        assert!(Wal::open(&path).is_err());

        // An intact outer checksum must not make an obsolete or inconsistent
        // pending record eligible for a commit marker.
        let mut old = serde_json::to_value(&pending)?;
        old["manifest"]["limits"]
            .as_object_mut()
            .unwrap()
            .remove("first_finish_steps");
        let mut stale = serde_json::to_value(&pending)?;
        stale["manifest"]["rules"]["laps"] = serde_json::json!(99);
        let historic = |physics| {
            let mut previous = Pending::from(r.as_ref());
            previous.manifest.rules.physics = physics;
            previous.manifest.rules_digest = previous.manifest.rules.digest();
            serde_json::to_value(previous)
        };
        for (bad, reason) in [
            (old, "first_finish_steps"),
            (stale, "rules digest"),
            (historic(1)?, "rules.physics"),
            (historic(5)?, "rules.physics"),
            (historic(6)?, "rules.physics"),
        ] {
            let body = serde_json::to_string(&bad)?;
            let line = format!("{} {body}\n", transport::fingerprint(body.as_bytes()));
            std::fs::write(&path, &line)?;
            let error = Wal::open(&path).err().unwrap().to_string();
            assert!(error.contains(reason), "{error}");
            assert_eq!(std::fs::read_to_string(&path)?, line);
        }
        std::fs::remove_file(path)?;
        Ok(())
    }
}
