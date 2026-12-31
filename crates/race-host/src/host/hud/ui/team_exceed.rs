//! The speed-team board follows the remote kart's last two gauge packets.
use super::*;
use openkart_race_hud::document::row_attr;

#[derive(Default)]
struct Samples {
    previous: Option<(u32, f32)>,
    latest: Option<(u32, f32)>,
    displayed: f32,
}

impl Samples {
    fn advance(&mut self, sample: (u32, f32), now: u32) -> (f32, bool) {
        if self.latest != Some(sample) {
            self.previous = self.latest.replace(sample);
        }
        let Some((at, value)) = self.previous else {
            return (0., false);
        };
        let (tick, ratio) = sample;
        let interval = tick.wrapping_sub(at);
        let t = if interval == 0 {
            1.
        } else {
            (now.wrapping_sub(tick) as f32 / interval as f32).min(1.)
        };
        let fill = value * (1. - t) + ratio * t;
        let falling = self.displayed - fill > f32::EPSILON;
        self.displayed = fill;
        (fill, falling)
    }
}

pub(in crate::host::hud) struct Gauge {
    row: usize,
    group: u32,
    label: u32,
    offsets: [String; 2],
    bars: [u32; 2],
    end: u32,
    width: f32,
    samples: Samples,
}

pub(super) fn bind(source: &Value, eligible: &[bool]) -> Vec<Gauge> {
    let Some(nodes) = source["nodes"].as_array() else {
        return Vec::new();
    };
    let node = |id: u32| nodes.iter().find(|n| n["id"] == id);
    nodes
        .iter()
        .filter_map(|group| {
            let row = row_attr(group, "rankExceedSlot")?.parse::<usize>().ok()?;
            if !*eligible.get(row.checked_sub(1)?)? {
                return None;
            }
            let child = |name: &str| {
                group["children"].as_array()?.iter().find_map(|id| {
                    let id = id.as_u64()? as u32;
                    (row_attr(node(id)?, "name") == Some(name)).then_some(id)
                })
            };
            // The group starts hidden. Its texture-sized background has no
            // layout bounds until the first sample makes the group visible.
            let texture = row_attr(node(child("exceed_bg")?)?, "texture")?;
            let width = source["resources"]["assets"][texture]["width"].as_u64()? as f32;
            let label = hud_node(source, &format!("openkartRiderName{row}")).ok()?;
            let offset = row_attr(node(label)?, "adjust").unwrap_or("0 0");
            let mut xy = offset.split_whitespace();
            let x = xy.next()?;
            let y = xy.next()?.parse::<f32>().ok()?;
            Some(Gauge {
                row,
                group: group["id"].as_u64()? as u32,
                label,
                offsets: [offset.to_owned(), format!("{x} {}", y - 2.)],
                bars: [child("exceed_0")?, child("exceed_1")?],
                end: child("exceed_1_end")?,
                width,
                samples: Samples::default(),
            })
        })
        .collect()
}

impl Gauge {
    pub(super) fn patch(
        &mut self,
        progress: &ParticipantProgress,
        now: u32,
        reset: bool,
        pending: &mut HashMap<(u32, &'static str), String>,
    ) {
        let slot = crate::desktop::room::grid_slot(progress.primary_slot, self.row);
        let sample = progress.team_exceed[self.row].filter(|_| {
            progress.teams[slot] != 0
                && progress.teams[slot] == progress.teams[progress.primary_slot]
                && !progress.dnf[slot]
        });
        pending.insert((self.group, "visible"), sample.is_some().to_string());
        pending.insert(
            (self.label, "adjust"),
            self.offsets[usize::from(sample.is_some())].clone(),
        );
        if reset || sample.is_none() {
            self.samples = Samples::default();
        }
        let Some(sample) = sample else { return };
        let (fill, falling) = self.samples.advance(sample, now);
        let active = usize::from(falling);
        pending.insert((self.bars[active], "visible"), "true".into());
        pending.insert((self.bars[active], "hudFillX"), fill.to_string());
        pending.insert((self.bars[1 - active], "visible"), "false".into());
        pending.insert((self.end, "visible"), falling.to_string());
        if falling {
            pending.insert((self.end, "hudOffsetX"), (self.width * fill).to_string());
        }
    }
}

#[test]
fn remote_gauge_uses_two_distinct_packets_and_the_displayed_direction() {
    let mut samples = Samples::default();
    assert_eq!(samples.advance((100, 0.75), 100), (0., false));
    assert_eq!(samples.advance((100, 0.75), 105), (0., false));
    assert_eq!(samples.advance((116, 0.25), 116), (0.75, false));
    assert_eq!(samples.advance((116, 0.25), 124), (0.5, true));
    assert_eq!(samples.advance((116, 0.25), 200), (0.25, true));
    assert_eq!(samples.advance((116, 0.25), 201), (0.25, false));
    assert_eq!(samples.advance((132, 1.), 148), (1., false));
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn p3563_team_exceed_rank_rows_follow_the_rotated_driver() -> Result<(), String> {
    use crate::host::inputs::{Entry, ParticipantId, Policy, RaceId, Roster, VehicleId};
    use openkart_native_ui::tree;
    let data = std::env::var("OPENKART_TEST_P3563_DATA").map_err(|e| e.to_string())?;
    let mut client = Client::open(std::path::Path::new(&data))?;
    let pack = client.resource_version()?.to_owned();
    let tacho = Some("gui_/tachometer/dual/tacho.bml");
    let doc = vehicle_document(
        &[],
        &mut client,
        &pack,
        true,
        tacho,
        3,
        None,
        VehicleHudArt::modern(tacho, "", "")
            .with_room_stage(Some(RoomHudStage::SpeedTeam))
            .with_race_roster(true),
        &[],
    )?;
    let (source, images) = paint_source(&doc, &mut client, &["ranklist"])?;
    for suffix in ["bg", "bar_1", "bar_2"] {
        let name = format!("ingame_observer_gauge_{suffix}");
        assert!(doc.asset_tokens.contains(&name) && images.contains_key(&name));
    }
    let mut world = bevy_ecs::world::World::new();
    let tree_id = openkart_native_ui::tree_paint::create_desktop(&mut world, &source.to_string())?;
    let fonts = load_pack_fonts(&mut client, true)?;
    let mut sizes = BTreeMap::new();
    let names = (1..4).map(roster_name).collect::<Vec<_>>();
    let [w, h] = doc.logical_size;
    let board = bind_rank_board(
        &doc,
        &roster_name(0),
        &names,
        true,
        None,
        &mut sizes,
        |id| tree::rectangle(&world, tree_id, id, &[0., 0., w, h], ""),
    )?;
    let mut layout = openkart_race_hud::rank::BoardLayout::live();
    let mut pack = crate::PreparedRace::load(
        data.as_ref(),
        "village_R01",
        "marathonV1",
        "bazzi",
        crate::RaceOptions {
            mode: crate::RaceMode::SpeedTeam,
            ..crate::RaceOptions::new(1)
        },
        crate::Region::Cn,
    )?;
    let roster = Roster::new(
        RaceId(1),
        (0..4)
            .map(|slot| Entry {
                slot,
                participant: ParticipantId(u64::from(slot) + 1),
                vehicle: VehicleId(u64::from(slot) + 1),
            })
            .collect(),
    )?
    .with_teams(vec![1, 2, 1, 1])?;
    let mut race = pack.world_session(
        roster,
        Policy {
            ahead: 2,
            hold_steps: 1,
        },
        None,
    )?;
    let peer = crate::host::bootstrap::peer_kart(&mut pack.0)?;
    assert!(peer.rank_exceed);
    let mut gauges = bind(&source, &[peer.rank_exceed, peer.rank_exceed, false]);
    assert_eq!(gauges.len(), 2);
    let mut values = HudNodeValues::default();
    for ratio in [0.75, 0.25, 0.25] {
        let mut frames = race.advance(&[])?.to_vec();
        frames[..=2].rotate_right(1);
        for frame in &mut frames {
            let gauge = frame
                .motion
                .as_mut()
                .and_then(|m| m.team_exceed.as_mut())
                .ok_or("Missing team Exceed sample")?;
            *gauge = ratio;
        }
        let tick = frames[0].time_ms as u32;
        let mut field = ParticipantProgress::new(2, 3);
        field.teams = [1, 2, 1, 1, 0, 0, 0, 0];
        field.drivers(&frames, |_| false);
        for gauge in &mut gauges {
            gauge.patch(&field, tick, false, &mut values.pending_attrs);
        }
        let rows = ParticipantProgress::grid_ranks(&frames, 2, None, [false; 8])
            .into_iter()
            .map(|rank| openkart_race_hud::rank::Row {
                rank: f64::from(rank.unwrap()),
                finished: false,
                out: false,
            })
            .collect::<Vec<_>>();
        let plan = board.plan_ranked(&mut layout, &rows, false, f64::from(tick), false)?;
        patch_rank_board(plan, &sizes, &mut values.pending_attrs);
        values.submit(BTreeMap::new(), None, &fonts, |patch| {
            tree::patch(&mut world, tree_id, patch).map(|_| ())
        })?;
    }
    let nodes = &tree::get(&world, tree_id)?.nodes;
    let ally = &gauges[0];
    assert!(nodes[&ally.group].is("visible"));
    assert!(!nodes[&gauges[1].group].is("visible"));
    assert!(nodes[&ally.bars[1]].is("visible"));
    assert_eq!(nodes[&ally.bars[1]].a("hudFillX"), Some("0.25"));
    assert_eq!(nodes[&ally.end].a("hudOffsetX"), Some("46.5"));
    assert_eq!(nodes[&ally.label].a("adjust"), Some("0 -3"));
    // A hidden group can accept all the patches without ever being painted.
    let mut paint = TestPaint::default();
    let batches = paint.draw(&mut world, tree_id, doc.logical_size, 100., &images, &fonts)?;
    let mut widths = Vec::new();
    for batch in batches {
        if paint.textures[&batch.image].0 == "ingame_observer_gauge_bar_2" {
            for quad in openkart_native_ui::quads::expand(&batch.bytes)?.chunks_exact(48) {
                widths.push((quad[24] - quad[0]).abs());
            }
        }
    }
    assert_eq!(widths, [46.5, 3.]);
    Ok(())
}
