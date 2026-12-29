//! Desktop resource and countdown inputs for the shared resident pet rigs.
use super::{
    race_equipment::RacePetModel,
    textures::{pack_rgba_texture, TextureSampler},
};
use crate::assets::{table_attr, Client};
use openkart_race_engine::{
    resources::{ResourceAsset, ResourcePetAnimation},
    DriverPetModel, DriverPets, RuntimeError,
};
use openkart_resources::{
    image_codecs::decode_png,
    parameters::{race_pet_presentation, RacePetClock, RacePetCommand, RacePetCountdown},
    textures::compose_character,
};
use std::collections::BTreeSet;

/// A grid seat owns both admitted models, regardless of camera focus.
pub(super) struct SeatPets<'a> {
    pub ordinary: Option<&'a RacePetModel>,
    pub flying: Option<&'a RacePetModel>,
}

impl<'a> SeatPets<'a> {
    pub fn new(
        ordinary: &'a Option<RacePetModel>,
        flying: &'a Option<RacePetModel>,
        hidden: bool,
    ) -> Self {
        let display = race_pet_presentation(ordinary.is_some(), flying.is_some(), true, !hidden);
        Self {
            ordinary: ordinary.as_ref().filter(|_| display.rider_pet),
            flying: flying.as_ref().filter(|_| display.flying_follower),
        }
    }

    pub fn peer(peer: &'a crate::session::feed::PeerVisual) -> Self {
        Self::new(&peer.pet, &peer.flying, peer.display.options.hide_character)
    }
}

pub(super) fn flying_hits(
    media: &crate::item_media::ItemMedia,
    focus: usize,
) -> impl Iterator<Item = u64> + '_ {
    media.view.active.iter().filter_map(move |row| {
        use openkart_rules::race_items::Item::{HoneyBee, InfectedWaterFly, SnowWaterFly};
        let variant_hit = media.ordinary_p3563_room_display
            && matches!(row.item, SnowWaterFly | InfectedWaterFly | HoneyBee)
            && row.phase == "hit"
            && row.target == focus;
        (variant_hit || flying_hit(row, focus)).then_some(row.cast)
    })
}

// Both lockdown variants switch the primary rider's follower on a
// balloon-reduced hit or the main pulse, never on a secondary shock.
pub(super) fn flying_hit(row: &openkart_rules::race_items::Visible, focus: usize) -> bool {
    use openkart_rules::race_items::Item::*;
    row.target == focus
        && match row.item {
            // An explosion's area and a lingering slot lock can both outlive
            // the receiver's reaction. Neither should keep the follower hidden.
            WaterBomb | PrisonBomb | WaterMine | SnowBomb | InfectedBomb | PumpkinBomb
            | TimeBomb | TimeCokeBomb | TimeInfectedBomb | GoldRocket | CandyRocket
            | DinoEggRocket | FoxTailRocket | TigerRocket | DinoClawRocket | DeliveryRocket
            | LionMaskRocket | PantherRocket => row.phase == "hit",
            item if item.placed_mine() => row.phase == "hit",
            item if item.lockdown() || matches!(item, Rocket | GuideRocket | RandomRocket) => {
                matches!(row.phase.as_str(), "hit" | "small")
            }
            _ => false,
        }
}

fn flying_pet_switch(root: &serde_json::Value) -> Option<bool> {
    root["children"].as_array()?.iter().rev().find_map(|row| {
        (row["name"] == "content" && table_attr(row, "name") == Some("inGameFlyingPetVisible"))
            .then(|| matches!(table_attr(row, "enable"), Some("true" | "1")))
    })
}

fn visibility(enabled: Option<bool>, preference: Option<&str>) -> bool {
    enabled.unwrap_or(preference == Some("1"))
}

pub(super) fn flying_pet_visible(client: &mut Client<'_>) -> Result<bool, String> {
    Ok(visibility(
        pack_switch(client)?,
        std::env::var("OPENKART_SHOW_FLYING_PET").ok().as_deref(),
    ))
}

fn pack_switch(client: &mut Client<'_>) -> Result<Option<bool>, String> {
    // Later content entries replace earlier ones. Local preferences only fill a missing key.
    let directory = format!("zeta_/{}/content", client.pack_region());
    for stem in ["content", "config"] {
        let paths = ["bml", "xml"].map(|ext| format!("{directory}/{stem}.{ext}"));
        if let Some((path, bytes)) = client.find_first(&paths)? {
            let root = super::bootstrap::parse_pack_table_root(&path, &bytes)?;
            if let Some(enabled) = flying_pet_switch(&root) {
                return Ok(Some(enabled));
            }
        }
    }
    Ok(None)
}

fn find(
    client: &mut Client<'_>,
    pet: &RacePetModel,
    name: &str,
) -> Result<Option<Vec<u8>>, String> {
    for root in &pet.folders {
        if let Some(bytes) = client.find(&format!("{root}/{name}"))? {
            return Ok(Some(bytes));
        }
    }
    Ok(None)
}

fn required(client: &mut Client<'_>, pet: &RacePetModel, name: &str) -> Result<Vec<u8>, String> {
    find(client, pet, name)?.ok_or_else(|| format!("pet {} is missing {name}", pet.id))
}

fn texture(
    upload: &mut impl FnMut(&[u32], &[u8]) -> Result<u32, String>,
    client: &mut Client<'_>,
    pet: &RacePetModel,
    mask: Option<&str>,
    detail: &str,
) -> Result<Option<u32>, String> {
    let Some(bytes) = find(client, pet, detail)? else {
        return Ok(None);
    };
    let (width, height, mut pixels) = decode_png(&bytes)?;
    if let Some(mask) = mask {
        match find(client, pet, mask)? {
            Some(mask)
                if mask.get(24..26) == Some(&[8, 6]) && bytes.get(24..26) == Some(&[8, 6]) =>
            {
                let (w, h, base) = decode_png(&mask)?;
                if (w, h) == (width, height) {
                    pixels = compose_character(&base, &pixels, 0, 0)?;
                } else if detail != "1.png" {
                    return Ok(None);
                }
            }
            _ if detail != "1.png" => return Ok(None),
            _ => {}
        }
    }
    let sampler = TextureSampler {
        min_filter: 1003,
        mag_filter: 1003,
        ..TextureSampler::repeat_linear()
    };
    let layout = pack_rgba_texture([width, height], &pixels, sampler);
    upload(&layout, &pixels).map(Some)
}

fn textures(
    upload: &mut impl FnMut(&[u32], &[u8]) -> Result<u32, String>,
    client: &mut Client<'_>,
    pet: &RacePetModel,
    face_ids: impl IntoIterator<Item = u32>,
) -> Result<(u32, Vec<[u32; 2]>), String> {
    let body = texture(upload, client, pet, Some("0.png"), "1.png")?
        .ok_or_else(|| format!("pet {} is missing body texture", pet.id))?;
    let split_faces = find(client, pet, "f00_0.png")?.is_some();
    let mut faces = Vec::new();
    for id in face_ids {
        let mask = format!("f{id:02}_0.png");
        let detail = if split_faces {
            format!("f{id:02}_1.png")
        } else {
            format!("f{id:02}.png")
        };
        if let Some(tex) = texture(
            upload,
            client,
            pet,
            split_faces.then_some(mask.as_str()),
            &detail,
        )? {
            faces.push([id, tex]);
        }
    }
    Ok((body, faces))
}

pub(super) struct FlyingPetAssets {
    model: ResourceAsset,
    idle: ResourcePetAnimation,
    follower: ResourceAsset,
    flight: ResourcePetAnimation,
    body: u32,
    faces: Vec<[u32; 2]>,
}

impl FlyingPetAssets {
    pub(super) fn prepare(
        client: &mut Client<'_>,
        pet: &RacePetModel,
        upload: &mut impl FnMut(&[u32], &[u8]) -> Result<u32, String>,
    ) -> Result<Self, String> {
        let model = ResourceAsset::new("model", &required(client, pet, "model.1s")?)
            .map_err(|err| err.to_string())?;
        let follower = ResourceAsset::new("model", &required(client, pet, "model2.1s")?)
            .map_err(|err| err.to_string())?;
        let mut faces = BTreeSet::new();
        let mut animation = |path| {
            let sequence = ResourceAsset::new("petSequence", &required(client, pet, path)?)
                .map_err(|err| err.to_string())?;
            faces.extend(sequence.pet_faces().map_err(|err| err.to_string())?);
            ResourcePetAnimation::new(sequence.handle()).map_err(|err| err.to_string())
        };
        let idle = animation("unequipped/f00.1s")?;
        let flight = animation("equipped/f40.1s")?;
        let (body, faces) = textures(upload, client, pet, faces)?;
        Ok(Self {
            model,
            idle,
            follower,
            flight,
            body,
            faces,
        })
    }

    pub fn models(&self) -> [DriverPetModel<'_>; 2] {
        let part = |model, animation| DriverPetModel {
            model,
            animation,
            body_texture: self.body,
            faces: &self.faces,
        };
        [
            part(&self.model, self.idle.handle()),
            part(&self.follower, self.flight.handle()),
        ]
    }
}

pub(super) struct OrdinaryPetAssets {
    pub presentation: OrdinaryPet,
    ground: ResourceAsset,
    head: ResourceAsset,
    head_animation: ResourcePetAnimation,
    body: u32,
    faces: Vec<[u32; 2]>,
}

impl OrdinaryPetAssets {
    pub(super) fn prepare(
        client: &mut Client<'_>,
        pet: &RacePetModel,
        upload: &mut impl FnMut(&[u32], &[u8]) -> Result<u32, String>,
    ) -> Result<Self, String> {
        let ground = ResourceAsset::new("model", &required(client, pet, "model.1s")?)
            .map_err(|err| err.to_string())?;
        let head = ResourceAsset::new("model", &required(client, pet, "model2.1s")?)
            .map_err(|err| err.to_string())?;
        let mut face_ids = BTreeSet::new();
        let mut animation = |directory: &str,
                             motions: &[u32],
                             required_motions: &[u32]|
         -> Result<ResourcePetAnimation, String> {
            let path = |motion| format!("{directory}/f{motion:02}.1s");
            let sequence =
                ResourceAsset::new("petSequence", &required(client, pet, &path(motions[0]))?)
                    .map_err(|err| err.to_string())?;
            let owner =
                ResourcePetAnimation::new(sequence.handle()).map_err(|err| err.to_string())?;
            for &motion in motions {
                let other;
                let sequence = if motion == motions[0] {
                    &sequence
                } else if let Some(bytes) = find(client, pet, &path(motion))? {
                    other =
                        ResourceAsset::new("petSequence", &bytes).map_err(|err| err.to_string())?;
                    &other
                } else if required_motions.contains(&motion) {
                    return Err(format!("pet {} is missing {}", pet.id, path(motion)));
                } else {
                    continue;
                };
                face_ids.extend(sequence.pet_faces().map_err(|err| err.to_string())?);
                owner
                    .register_motion(motion, sequence.handle())
                    .map_err(|err| err.to_string())?;
            }
            Ok(owner)
        };
        let ground_animation = animation(
            "unequipped",
            &[0, 10, 1, 11, 21, 20, 8, 6, 5, 7, 12, 13, 30],
            &[30],
        )?;
        let head_animation = animation(
            "equipped",
            &[40, 41, 42, 45, 46, 47, 48, 49, 50, 51, 52, 53],
            &[],
        )?;
        let (body, faces) = textures(upload, client, pet, face_ids)?;
        ground_animation
            .race_begin(1, u32::from(pet.id))
            .map_err(|err| err.to_string())?;
        Ok(Self {
            presentation: OrdinaryPet {
                ground_animation,
                peers: Vec::new(),
                id: pet.id,
                countdown: RacePetCountdown::default(),
            },
            ground,
            head,
            head_animation,
            body,
            faces,
        })
    }

    pub fn models(&self) -> DriverPets<'_> {
        let model = |model, animation| DriverPetModel {
            model,
            animation,
            body_texture: self.body,
            faces: &self.faces,
        };
        DriverPets {
            ground: model(&self.ground, self.presentation.ground_animation.handle()),
            head: model(&self.head, self.head_animation.handle()),
        }
    }
}

pub(super) struct OrdinaryPet {
    ground_animation: ResourcePetAnimation,
    peers: Vec<ResourcePetAnimation>,
    id: u16,
    countdown: RacePetCountdown,
}

impl OrdinaryPet {
    pub fn add_peer(&mut self, animation: ResourcePetAnimation) -> Result<(), RuntimeError> {
        animation.race_begin(1, u32::from(self.id))?;
        self.peers.push(animation);
        Ok(())
    }

    pub fn take_cues(&self) -> Result<Vec<u32>, RuntimeError> {
        let mut cues = self.ground_animation.race_cues()?;
        for peer in &self.peers {
            cues.extend(peer.race_cues()?);
        }
        Ok(cues)
    }

    pub fn prepare(&mut self, clock: RacePetClock) -> Result<(), RuntimeError> {
        for command in self.countdown.step(self.id, clock)? {
            // One countdown for the grid, independent rider motion and sockets.
            for animation in std::iter::once(&self.ground_animation).chain(&self.peers) {
                match command {
                    RacePetCommand::Begin { generation, seed } => {
                        animation.race_begin(generation, seed)?
                    }
                    RacePetCommand::Jump { generation, at } => {
                        animation.race_event(generation, 1, 1, at)?
                    }
                    RacePetCommand::Land { generation } => {
                        animation.race_event(generation, 2, 2, 0)?
                    }
                };
            }
        }
        Ok(())
    }
}

#[test]
fn seat_pets_keep_mixed_visibility_and_models_in_grid_order() {
    let pet = |id| {
        Some(RacePetModel {
            id,
            folders: vec![],
            sound_folder: None,
        })
    };
    let seats = [
        (pet(1), pet(2), true),
        (pet(3), None, false),
        (None, pet(4), false),
        (pet(5), pet(6), false),
        (pet(7), pet(8), true),
    ];
    let models = seats.each_ref().map(|(ordinary, flying, hidden)| {
        let pets = SeatPets::new(ordinary, flying, *hidden);
        (pets.ordinary.map(|p| p.id), pets.flying.map(|p| p.id))
    });
    assert_eq!(
        models,
        [
            (None, None),
            (Some(3), None),
            (None, Some(4)),
            (Some(5), Some(6)),
            (None, None),
        ]
    );
}

#[test]
fn flying_pet_visibility_requires_pack_enable_or_missing_key_opt_in() {
    for preference in [None, Some("0"), Some("1"), Some("true"), Some("")] {
        assert!(!visibility(Some(false), preference));
        assert!(visibility(Some(true), preference));
        assert_eq!(visibility(None, preference), preference == Some("1"));
    }
}

#[test]
fn flying_pet_switch_uses_last_enable_and_preserves_absence() {
    let switch = |rows: &str| {
        let xml =
            format!("<?xml version='1.0' encoding='UTF-16'?><contentList>{rows}</contentList>");
        flying_pet_switch(&crate::assets::read_pack_document(xml.as_bytes()).unwrap())
    };
    assert_eq!(
        switch("<content name='itemCatFlyingPet' enable='true'/>"),
        None
    );
    assert_eq!(
        switch("<content name='inGameFlyingPetVisible' enable='true'/>"),
        Some(true)
    );
    assert_eq!(
        switch("<content name='inGameFlyingPetVisible' enable='0'/><content name='inGameFlyingPetVisible' enable='1'/>"),
        Some(true)
    );
    assert_eq!(
        switch("<content name='inGameFlyingPetVisible' visible='true'/>"),
        Some(false)
    );
    assert_eq!(
        switch("<content name='inGameFlyingPetVisible' enable='true'/><content name='inGameFlyingPetVisible' enable='false'/>"),
        Some(false)
    );
}

#[test]
fn flying_hit_only_switches_the_affected_rider() {
    use openkart_rules::race_items::{Item::*, Visible};
    let mut row: Visible = serde_json::from_value(serde_json::json!({
        "cast":7,"item":"Rocket","phase":"hit","owner":1,"target":0,
        "at":100,"until":1600,"from":[0,0,0]
    }))
    .unwrap();
    for item in [
        Mine,
        DuckMine,
        EggMine,
        GoldEggMine,
        SpringMine,
        CogWheelMine,
        WaterMine,
        GoldRocket,
        CandyRocket,
        DinoEggRocket,
        FoxTailRocket,
        SnowBomb,
        InfectedBomb,
        PumpkinBomb,
        TimeBomb,
        TimeCokeBomb,
        TimeInfectedBomb,
        TigerRocket,
        DinoClawRocket,
        DeliveryRocket,
        LionMaskRocket,
        PantherRocket,
    ] {
        row.item = item;
        for phase in [
            "use", "set", "explode", "eat", "eatBonus", "guard", "special", "escape", "small",
            "post", "hit",
        ] {
            row.phase = phase.into();
            assert_eq!(flying_hit(&row, 0), phase == "hit", "{item:?} {phase}");
            assert!(!flying_hit(&row, 1));
        }
    }
    for (item, phase, want) in [
        (Snowman, "hit", false),
        (CokeBomb, "hit", false),
        (TimeSnowBomb, "hit", false),
        (SnowWaterFly, "hit", false),
        (Rocket, "use", false),
        (Rocket, "hit", true),
        (Rocket, "small", true),
        (Rocket, "shield", false),
        (GuideRocket, "hit", true),
        (RandomRocket, "hit", true),
        (LockdownRocket, "small", true),
        (BlockRocket, "small", true),
        (LockdownRocket, "guard", false),
        (LockdownRocket, "empShield", false),
        (LockdownRocket, "empIgnore", false),
        (PrisonBomb, "hit", true),
        (WaterBomb, "set", false),
        (WaterBomb, "hit", true),
        (WaterBomb, "escape", false),
        (Mine, "set", false),
        (Mine, "guard", false),
        (Mine, "eat", false),
        (Mine, "eatBonus", false),
        (WaterMine, "explode", false),
        (WaterMine, "hit", true),
        (WaterMine, "escape", false),
        (WaterMine, "guard", false),
        (Shield, "hit", false),
    ] {
        row.item = item;
        row.phase = phase.into();
        assert_eq!(flying_hit(&row, 0), want, "{item:?} {phase}");
        assert!(!flying_hit(&row, 1));
        // Spectators follow slot zero. A hit on another seat must not
        // switch the follower even when the camera rider fired it.
        row.owner = 0;
        row.target = 1;
        assert!(!flying_hit(&row, 0));
        assert_eq!(flying_hit(&row, 1), want);
        row.owner = 1;
        row.target = 0;
    }
}

#[cfg(test)]
use openkart_rules::race_items::{
    test_fixtures::{field, fixed_destination, racer, test_rules},
    Item, ItemRules, ItemState, ItemView, Racer,
};

#[cfg(test)]
fn pet_view_at(
    state: &mut ItemState,
    rules: &ItemRules,
    cars: &[Racer],
    now: u32,
) -> Result<ItemView, String> {
    state.tick(rules, cars, now, (now / 16).into(), 0, fixed_destination)?;
    Ok(state.presentation())
}

#[test]
fn projectile_hits_release_only_the_receivers_flying_pet() -> Result<(), String> {
    use Item::*;
    for item in [
        GoldRocket,
        CandyRocket,
        DinoEggRocket,
        FoxTailRocket,
        SnowBomb,
        InfectedBomb,
        PumpkinBomb,
        TimeBomb,
        TimeCokeBomb,
        TimeInfectedBomb,
        TigerRocket,
        DinoClawRocket,
        DeliveryRocket,
        LionMaskRocket,
        PantherRocket,
    ] {
        let mut rules = test_rules(item);
        let locks_slots = matches!(item, InfectedBomb | PumpkinBomb | TimeInfectedBomb);
        if locks_slots {
            rules
                .defs
                .get_mut(item.name())
                .unwrap()
                .duration
                .insert("post", 5000);
        }
        let mut state = ItemState::new(3, 0, 42);
        let mut cars = field();
        cars[2] = racer(2, 100.);
        // Timed bombs detonate around the owner, thrown bombs at the fixed site.
        let owner = if item.timer() { 0 } else { 1 };
        state.cars[owner].slot = Some(item);
        for (now, hit) in [(0, false), (1504, true), (2992, true), (3008, false)] {
            cars[owner].pressed = now == 0;
            let view = pet_view_at(&mut state, &rules, &cars, now)?;
            // The area remains active after the individual snow hit ends.
            if item == SnowBomb && now >= 1504 {
                assert!(view.active.iter().any(|row| row.phase == "set"));
            }
            if locks_slots && now == 3008 {
                assert!(view
                    .active
                    .iter()
                    .any(|row| row.target == 0 && row.phase == "post"));
            }
            let switched = [0, 1, 2].map(|slot| view.active.iter().any(|r| flying_hit(r, slot)));
            assert_eq!(switched, [hit, false, false], "{item:?} at {now}");
        }
    }
    Ok(())
}

#[cfg(test)]
fn launch_mine(item: Item, rules: &ItemRules) -> Result<(ItemState, [Racer; 3]), String> {
    let mut state = ItemState::new(3, 0, 42);
    let mut cars = field();
    state.cars[1].slot = Some(item);
    cars[1].pressed = true;
    state.tick(rules, &cars, 0, 0, 0, fixed_destination)?;
    cars[1].pressed = false;
    cars[0] = racer(0, -2.);
    Ok((state, cars))
}

#[test]
fn mine_hits_switch_only_the_receivers_flying_pet_until_recovery() -> Result<(), String> {
    use Item::*;
    for item in [
        Mine,
        DuckMine,
        EggMine,
        GoldEggMine,
        SpringMine,
        CogWheelMine,
    ] {
        let rules = test_rules(item);
        let (mut state, cars) = launch_mine(item, &rules)?;
        for (now, hit) in [(1504, true), (2992, true), (3008, false)] {
            let view = pet_view_at(&mut state, &rules, &cars, now)?;
            assert_eq!(
                view.active
                    .iter()
                    .any(|r| r.item == item && r.phase == "hit" && r.target == 0),
                hit,
                "{item:?} {now}"
            );
            let switched = [0, 1, 2].map(|slot| view.active.iter().any(|r| flying_hit(r, slot)));
            assert_eq!(switched, [hit, false, false], "{item:?} {now}");
        }
    }
    Ok(())
}

#[test]
fn water_mine_hit_restores_the_receivers_flying_pet_after_expiry() -> Result<(), String> {
    let item = Item::WaterMine;
    let mut rules = test_rules(item);
    rules.karts[0] = 1;
    let d = rules.defs.get_mut(item.name()).unwrap();
    d.blast = 1.;
    d.duration.insert("explode", 1000);
    let bonus = rules.bonuses.entry(1).or_default();
    bonus.chance.insert("waterMine".into(), 0);
    bonus.chance.insert("waterAngel".into(), 0);
    let (mut state, cars) = launch_mine(item, &rules)?;
    for (now, hit) in [(1504, true), (2992, true), (3008, false)] {
        let view = pet_view_at(&mut state, &rules, &cars, now)?;
        assert_eq!(
            view.active
                .iter()
                .any(|r| r.item == item && r.phase == "hit" && r.target == 0),
            hit,
            "WaterMine {now}"
        );
        let switched = [0, 1, 2].map(|slot| view.active.iter().any(|r| flying_hit(r, slot)));
        assert_eq!(switched, [hit, false, false], "WaterMine {now}");
    }
    Ok(())
}

#[test]
fn lockdown_only_switches_the_primary_riders_flying_pet_during_the_hit() -> Result<(), String> {
    for item in [Item::LockdownRocket, Item::BlockRocket] {
        let rules = test_rules(item);
        let mut state = ItemState::new(3, 0, 42);
        state.cars[1].slot = Some(item);
        let mut cars = field();
        for (now, primary) in [
            (0, false),
            (1504, false),
            (2016, true),
            (3504, true),
            (3520, false),
        ] {
            cars[1].pressed = now == 0;
            let view = pet_view_at(&mut state, &rules, &cars, now)?;
            // The field and the longer secondary hit outlive the primary hit.
            if now >= 2016 {
                assert!(view
                    .active
                    .iter()
                    .any(|r| r.target == 2 && r.phase == "sub"));
            }
            let switched = [0, 1, 2].map(|slot| view.active.iter().any(|r| flying_hit(r, slot)));
            assert_eq!(switched, [primary, false, false], "{item:?} {now}");
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn missing_ordinary_pet_model_stops_before_upload() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_race(data.into(), crate::Region::Cn)?;
    let pet = RacePetModel {
        id: 87,
        folders: vec!["pet_/missingRoomPet".into()],
        sound_folder: None,
    };
    let result =
        OrdinaryPetAssets::prepare(&mut client, &pet, &mut |_, _| panic!("unexpected upload"));
    assert_eq!(result.err().as_deref(), Some("pet 87 is missing model.1s"));
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn converted_flies_switch_only_the_struck_riders_pet() -> Result<(), String> {
    use crate::item_media::{Purpose, RaceItems};
    use openkart_rules::race_items::{test_fixtures::NoCourse, Item::*};
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), crate::Region::Cn)?;
    for teams in [false, true] {
        let bee = crate::item_tables::ItemTables::water_fly_sender(&mut client, teams, HoneyBee)?;
        for (sender, fly) in [
            (1089, SnowWaterFly),
            (1149, InfectedWaterFly),
            (bee, HoneyBee),
        ] {
            let mut cars = [racer(0, 10.), racer(1, 0.), racer(2, 30.)];
            if teams {
                for (car, team) in cars.iter_mut().zip([1, 2, 2]) {
                    car.team = Some(team);
                }
            }
            let bank = RaceItems::field_for_grid(
                &mut client,
                "village_R01",
                vec![1, sender, 1],
                &[cars[1].pos],
                teams,
                Purpose::Grid,
            )?;
            let mut display = RaceItems::field_for_grid(
                &mut client,
                "village_R01",
                vec![1, sender, 1],
                &[cars[1].pos],
                teams,
                Purpose::Display,
            )?
            .media;
            let rules = &bank.rules;
            let seed = if teams { 1053 } else { 1217 };
            let mut state = ItemState::for_grid([1, 2, 3], 1, seed);
            state.tick_on_course(rules, &cars, 0, 0, 0, &mut NoCourse)?;
            assert_eq!(state.cars[1].slot, Some(fly));
            cars[1].pos[2] = -10.;
            cars[1].pressed = true;
            state.tick_on_course(rules, &cars, 512, 32, 0, &mut NoCourse)?;
            cars[1].pressed = false;
            let def = &rules.defs[fly.name()];
            let impact = 512 + def.use_ms.div_ceil(16) * 16;
            let end = impact + def.affect_ms.div_ceil(16) * 16;
            for shield in [true, false] {
                let mut branch = state.clone();
                if shield {
                    branch.cars[0].shield_until = u64::from(impact / 16 + 1);
                }
                for now in [impact - 16, impact, end - 16, end] {
                    branch.tick_on_course(
                        rules,
                        &cars,
                        now,
                        (now / 16).into(),
                        0,
                        &mut NoCourse,
                    )?;
                    display.accept_view(branch.presentation(), now);
                    let expected = !shield && (impact..end).contains(&now);
                    let active = display
                        .view
                        .active
                        .iter()
                        .any(|row| row.item == fly && row.target == 0 && row.phase == "hit");
                    let mut legacy = crate::item_media::ItemMedia::default();
                    legacy.accept_view(branch.presentation(), now);
                    assert_eq!(flying_hits(&legacy, 0).count(), 0);
                    assert_eq!(active, expected, "{fly:?} shield={shield} at {now}");
                    assert_eq!(
                        [0, 1, 2].map(|slot| flying_hits(&display, slot).count()),
                        [usize::from(expected), 0, 0],
                        "{fly:?} teams={teams} shield={shield} at {now}",
                    );
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod bee_overlap_tests;
