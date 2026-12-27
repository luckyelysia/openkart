//! Thin GPU world scene adapter over `BevyRenderer`.
//! Uses `crates/race-engine`'s real shared world pipeline (`map_create`,
//! `map_gpu_skin`, `map_world_depth16`, `map_raw_source`, `map_driver_actor`,
//! `map_native_view_prepare`, `map_blur`, FXAA, `WORLD_WITH_DEPTH_RESOLVE`)
//! and `HudRenderer` (`hud_scene` + `ui_tree`).
mod character_layers;
pub(crate) mod frame;
mod insets;
mod pending;
mod podium;
mod reticle;
pub(crate) mod studio;

use super::cosmetics::{rider_body_details, RiderCostume, UniformError};
use crate::{
    assets::Client,
    host::{
        audio::{load_track_metadata, MUSIC_THEMES},
        bootstrap::BootstrappedRace,
        ghost::{GhostPlayback, GhostSampler},
        hud::HudRenderer,
        race_pet::{FlyingPetAssets, OrdinaryPetAssets, SeatPets},
        session::FrameObservation,
        textures::{
            compose_layered_actor, decode_image, decode_texture, load_common_plate,
            load_fixed_plate, pack_rgba_texture, pack_texture, scene_texture_candidates,
            TextureBinding, TextureSampler,
        },
    },
    options::AntialiasingMode,
    story::NpcAppearance,
    ActorPaint, VisualAssets,
};
use character_layers::CharacterLayers;
use openkart_race_engine::{
    race_camera_binding::{RaceCameraPlan, READY_CAMERA_PATH},
    race_environment::RaceEnvironmentPlan,
    race_frame_presentation::{
        append_warp_bars, ActionWindows, FrameCapabilities, FramePass, FrameSettings, RaceWorldLook,
    },
    race_track_events::{RaceTrackEventPlan, TrackEventTemplate, TRACK_EVENT_TEXTURE_ROOT},
    race_vehicle::{
        BoostBlurPlan, BoosterSource, DrivingFxAssets, DrivingFxPlan, EffectDraw,
        RaceVehicleOptions, RaceVehiclePlan, SurfaceEffect, SurfaceTexture,
    },
    resources::ResourceAsset,
    BevyRenderer, DriverDecoration, DriverDecorationScene, DriverLinkedCharacter, RuntimeError,
};
use openkart_resources::scene_settings;
use openkart_resources::track_config::{
    advertisement_theme_directories, p2626_advertisement_directories,
    p3563_advertisement_directories, P2626_ADVERTISEMENT_COMMON, P2626_ADVERTISEMENT_CONFIG,
    P3563_ADVERTISEMENT_COMMON, P3563_ADVERTISEMENT_GENERAL,
};
use pending::PendingView;
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::{BTreeSet, HashMap},
    path::Path,
};

/// Z-up authored client space -> Y-up world space (`Rx(-pi/2)`).
const CLIENT_TO_WORLD_TRACK: [f64; 17] = [
    1.0, 0.0, 0.0, 0.0, //
    0.0, 0.0, -1.0, 0.0, //
    0.0, 1.0, 0.0, 0.0, //
    0.0, 0.0, 0.0, 1.0, //
    0.0, // sky = false
];

fn crt_overlay_pixels(
    mode: openkart_race_hud::display_filter::DisplayFilter,
    width: usize,
    height: usize,
) -> Vec<u8> {
    use openkart_race_hud::display_filter::DisplayFilter;
    let heavy = mode == DisplayFilter::CrtHeavy;
    let (vignette_start, vignette_strength, phosphor) = if heavy {
        (0.38, 0.30, 0.18)
    } else {
        (0.50, 0.18, 0.09)
    };
    let mut rgba = Vec::with_capacity(width * height * 4);
    for y in 0..height {
        let row = (y % 4) as f64 + 0.5;
        let scanline = if heavy {
            let edge = row.min(4. - row);
            0.24 * (1. - edge / 1.2).max(0.)
        } else if y % 4 >= 2 {
            0.22
        } else {
            0.
        };
        for x in 0..width {
            let nx = (x as f64 + 0.5) / width as f64 * 2. - 1.;
            let ny = (y as f64 + 0.5) / height as f64 * 2. - 1.;
            let radius = (nx * nx + ny * ny).sqrt() / std::f64::consts::SQRT_2;
            let vignette = ((radius - vignette_start) / (1. - vignette_start)).clamp(0., 1.)
                * vignette_strength;
            let shade = (1. - vignette) * (1. - scanline);
            for channel in 0..3 {
                let intensity = if x % 3 == channel {
                    shade
                } else {
                    shade * (1. - phosphor)
                };
                rgba.push((intensity * 255.).round() as u8);
            }
            rgba.push(255);
        }
    }
    rgba
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoSettings {
    pub antialiasing: AntialiasingMode,
    pub boost_blur: bool,
    pub adaptive_fov: bool,
    pub z7_head_effect: bool,
    pub stress_mirror: bool,
    pub display_filter: openkart_race_hud::display_filter::DisplayFilter,
}

impl Default for VideoSettings {
    fn default() -> Self {
        Self {
            antialiasing: AntialiasingMode::Off,
            boost_blur: false,
            adaptive_fov: false,
            z7_head_effect: true,
            stress_mirror: true,
            display_filter: openkart_race_hud::display_filter::DisplayFilter::Off,
        }
    }
}

/// Physical backbuffer extent, logical window dimensions, and HiDPI scale factor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ViewportMetrics {
    pub physical: [u32; 2],
    pub logical: [f64; 2],
    pub scale_factor: f64,
}

impl ViewportMetrics {
    pub(crate) fn from_physical(physical: [u32; 2], scale_factor: f64) -> Self {
        let scale = if scale_factor.is_finite() && scale_factor > 0.0 {
            scale_factor
        } else {
            1.0
        };
        Self {
            physical,
            logical: [physical[0] as f64 / scale, physical[1] as f64 / scale],
            scale_factor: scale,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SceneManifest {
    textures: Vec<TextureBinding>,
}

impl LinkedCharacterActorAssets {
    fn binding<'a>(&'a self, clips: &'a [&'a ResourceAsset]) -> DriverLinkedCharacter<'a> {
        DriverLinkedCharacter {
            model: &self.model,
            clips,
            motions: &self.motions,
            body_texture: self.body_texture,
            face_texture: self.face_texture,
            face_textures: &self.face_textures,
            always: self.always,
        }
    }
}
struct RoomActor {
    linked: Option<LinkedCharacterActorAssets>,
    animation: openkart_race_engine::race_vehicle::KartAnimationPlan,
    kart_clips: Vec<ResourceAsset>,
    kart: ResourceAsset,
    character: ResourceAsset,
    appearance: DriverAppearance,
    pet: Option<OrdinaryPetAssets>,
    flying: Option<FlyingPetAssets>,
    decorations: Vec<DriverDecoration>,
}

impl RoomActor {
    fn binding<'a>(
        &'a self,
        toon: u32,
        clips: &'a [&'a ResourceAsset],
    ) -> openkart_race_engine::GridOpponent<'a> {
        let [body, suit, face] = self.appearance.textures;
        openkart_race_engine::GridOpponent {
            animation: Some((&self.animation, &self.kart_clips)),
            linked: self.linked.as_ref().map(|a| a.binding(clips)),
            kart: &self.kart,
            character: &self.character,
            clips: &self.appearance.clips,
            motions: &self.appearance.motions,
            textures: [toon, body, suit, face],
            options: &self.appearance.options,
            pets: self.pet.as_ref().map(OrdinaryPetAssets::models),
            flying: self.flying.as_ref().map(FlyingPetAssets::models),
            decorations: &self.decorations,
        }
    }
}

struct DriverAppearance {
    textures: [u32; 3],
    clips: Vec<ResourceAsset>,
    motions: Vec<[i32; 5]>,
    options: openkart_race_engine::DriverActorOptions,
    paths: (String, String, String, Vec<String>),
}

enum PreparedTexture {
    Resident(u32, String),
    Pixels {
        path: String,
        sampler: TextureSampler,
        layout: Vec<u32>,
        rgba: Vec<u8>,
    },
}

impl PreparedTexture {
    fn upload(self, uploader: &mut TextureUploader<'_, '_>) -> Result<(u32, String), String> {
        self.install(&mut uploader.resident, |layout, pixels| {
            uploader
                .renderer
                .map_texture(uploader.view, layout, pixels)
                .map_err(msg)
        })
    }

    fn install(
        self,
        resident: &mut HashMap<(String, TextureSampler), u32>,
        map_texture: impl FnOnce(&[u32], &[u8]) -> Result<u32, String>,
    ) -> Result<(u32, String), String> {
        match self {
            Self::Resident(id, path) => Ok((id, path)),
            Self::Pixels {
                path,
                sampler,
                layout,
                rgba,
            } => {
                let id = map_texture(&layout, &rgba)?;
                resident.insert((path.to_ascii_lowercase(), sampler), id);
                Ok((id, path))
            }
        }
    }
}

enum PreparedFaces {
    // Inherited faces use exact, per-plane lookup. They are always required.
    Inherited(BTreeSet<u32>),
    Own(PreparedTexture, Vec<(u32, Option<PreparedTexture>)>),
}

struct PreparedRider {
    suit: PreparedTexture,
    faces: PreparedFaces,
    clips: Vec<ResourceAsset>,
    motions: Vec<[i32; 5]>,
    award: Vec<[i32; 5]>,
    clip_paths: Vec<String>,
}

impl PreparedRider {
    fn upload(
        self,
        uploader: &mut TextureUploader<'_, '_>,
        kart: PreparedTexture,
        layers: CharacterLayers,
        paint: Option<ActorPaint>,
        mut options: openkart_race_engine::DriverActorOptions,
    ) -> Result<DriverAppearance, String> {
        let (kart_tex, kart_path) = kart.upload(uploader)?;
        let (suit_tex, suit_path) = self.suit.upload(uploader)?;
        let (face_tex, face_path) = match self.faces {
            PreparedFaces::Inherited(ids) => {
                let base = layers.upload_face(uploader, 0, paint)?;
                for id in ids {
                    let (texture, _) = layers.upload_face(uploader, id, paint)?;
                    options.face_textures.push([id, texture]);
                }
                base
            }
            PreparedFaces::Own(base, variants) => {
                let base = base.upload(uploader)?;
                for (id, face) in variants {
                    let texture = match face {
                        Some(texture) => texture.upload(uploader)?.0,
                        None => base.0,
                    };
                    options.face_textures.push([id, texture]);
                }
                base
            }
        };
        options.award_motions = self.award;
        Ok(DriverAppearance {
            textures: [kart_tex, suit_tex, face_tex],
            clips: self.clips,
            motions: self.motions,
            options,
            paths: (kart_path, suit_path, face_path, self.clip_paths),
        })
    }
}

struct PreparedDriver {
    kart: Option<ResourceAsset>,
    character: Option<ResourceAsset>,
    kart_texture: PreparedTexture,
    rider: PreparedRider,
    layers: CharacterLayers,
    paint: Option<ActorPaint>,
    options: openkart_race_engine::DriverActorOptions,
}

struct LoadedDriver {
    kart: Option<ResourceAsset>,
    character: Option<ResourceAsset>,
    actor: DriverAppearance,
}

impl PreparedDriver {
    fn upload(self, uploader: &mut TextureUploader<'_, '_>) -> Result<LoadedDriver, String> {
        Ok(LoadedDriver {
            kart: self.kart,
            character: self.character,
            actor: self.rider.upload(
                uploader,
                self.kart_texture,
                self.layers,
                self.paint,
                self.options,
            )?,
        })
    }
}

fn rider_model(
    path: &str,
    bytes: &[u8],
    kind: &str,
    custom: bool,
) -> Result<ResourceAsset, UniformError> {
    let graph = crate::parse_model(bytes, kind)
        .map_err(|error| UniformError::layer(custom, format!("{path}: {error}")))?;
    // Registry admission can fail even for a valid model.
    Ok(ResourceAsset::from_graph(graph, bytes.len()).map_err(msg)?)
}

fn opponent_uniform(
    client: &mut Client<'_>,
    id: u16,
    npc: bool,
    character: Option<(&str, &str)>,
) -> Result<(Option<RiderCostume>, Option<ResourceAsset>), UniformError> {
    let (name, path) = character.ok_or_else(|| {
        UniformError::Unavailable("missing story opponent character for uniform".into())
    })?;
    let costume = if npc {
        Some(super::cosmetics::npc_uniform(client, name, path, id)?)
    } else {
        super::cosmetics::resolve_uniform(client, name, path, &crate::EquipmentItem::Id(id))?
    };
    let replacement = if let Some(c) = costume.as_ref().filter(|c| c.model != path) {
        let file = client.find_exact(&c.model)?.ok_or_else(|| {
            UniformError::Unavailable(format!("missing story opponent costume {}", c.model))
        })?;
        Some(rider_model(&c.model, &file.bytes, "model", true)?)
    } else {
        None
    };
    Ok((costume, replacement))
}

fn prepare_story_drivers<T>(
    story: Option<&crate::story::Mission>,
    mut prepare: impl FnMut(usize, &Value, NpcAppearance) -> Result<T, String>,
) -> Result<(Vec<T>, bool), String> {
    let mut models = Vec::new();
    let mut decorated = false;
    if let Some(mission) = story {
        for (index, player) in mission.actors.iter().enumerate() {
            let npc = mission
                .npc_appearances
                .get(index)
                .copied()
                .unwrap_or_default();
            models.push(prepare(index, player, npc)?);
            decorated |= npc.balloon.is_some();
        }
    }
    Ok((models, decorated))
}

fn resolve_npc_uniform<T>(
    index: usize,
    npc: NpcAppearance,
    mut resolve: impl FnMut(Option<u16>) -> Result<T, UniformError>,
) -> Result<T, String> {
    if let Some(id) = npc.uniform {
        match resolve(Some(id.get())) {
            Ok(rider) => return Ok(rider),
            Err(UniformError::Resource(error)) => return Err(error),
            Err(UniformError::Unavailable(error)) => {
                eprintln!(
                    "Story rider {} uniform {id} unavailable: {error}; using the stock rider",
                    index + 1
                );
            }
        }
    }
    Ok(resolve(None)?)
}

fn install_ghost<T, U>(
    index: usize,
    prepared: Result<T, String>,
    required_layers: bool,
    install: impl FnOnce(Option<T>) -> Result<U, String>,
) -> Result<U, String> {
    // Only the recorded appearance can be replaced. Never repeat a renderer operation.
    let driver = match prepared {
        Ok(driver) => Some(driver),
        Err(error) if required_layers => return Err(error),
        Err(error) => {
            eprintln!("KSV driver {} appearance unavailable: {error}", index + 1);
            None
        }
    };
    install(driver)
}

pub(super) fn kart_layers(
    client: &mut Client<'_>,
    kart_root: &str,
    shared: Option<&str>,
) -> Result<(String, Vec<String>, String), String> {
    let mut mask = format!("{kart_root}/0.png");
    let mut overlay = format!("{kart_root}/2.png");
    let mut details = ["1.png", "body.dds", "body.tga"]
        .map(|name| format!("{kart_root}/{name}"))
        .to_vec();
    if let Some(shared) = shared {
        for (path, filename) in [(&mut mask, "0.png"), (&mut overlay, "2.png")] {
            let candidates = [path.clone(), format!("{shared}/{filename}")];
            if let Some((found, _)) = client.find_first(&candidates)? {
                *path = found;
            }
        }
        details.extend(["1.png", "body.dds", "body.tga"].map(|name| format!("{shared}/{name}")));
    }
    Ok((mask, details, overlay))
}

impl TextureUploader<'_, '_> {
    fn skydome(
        &mut self,
        track_root: &str,
        directories: &[String],
        missing: &mut BTreeSet<String>,
    ) -> Result<(), String> {
        let sky_path = format!("{track_root}/{}", RaceWorldLook::SKYDOME_NAME);
        if let Some(bytes) = self.client.find(&sky_path)? {
            let sky_raw = ResourceAsset::new("scene", &bytes).map_err(msg)?;
            let sky = RaceWorldLook::skydome_variant(&sky_raw)
                .map_err(|err| format!("{sky_path}: {err}"))?;
            let bindings = self.scene_bindings(&sky, directories, missing)?;
            self.renderer
                .map_raw_source(self.view, &sky, &RaceWorldLook::SKYDOME_PARENT, &bindings)
                .map_err(|err| format!("{sky_path}: {err}"))?;
        }
        Ok(())
    }

    fn kart_layers(
        &mut self,
        kart_root: &str,
        shared: Option<&str>,
    ) -> Result<(String, Vec<String>, String), String> {
        kart_layers(self.client, kart_root, shared)
    }

    fn linked_assets(
        &mut self,
        linked: Option<&crate::assets::KartLinkedCharacter>,
    ) -> Result<Option<LinkedCharacterActorAssets>, String> {
        let uploader = self;
        let Some(linked) = linked else {
            return Ok(None);
        };
        let (path, bytes) = uploader.client.read_character(&linked.name)?;
        let model =
            ResourceAsset::new("model", &bytes).map_err(|error| format!("{path}: {error}"))?;
        let linked_root = parent(&path)?;
        let (body_texture, _) = uploader.layered_actor(
            &format!("{linked_root}/0.png"),
            &[
                format!("{linked_root}/1.png"),
                format!("{linked_root}/body.dds"),
                format!("{linked_root}/body.tga"),
            ],
            None,
            None,
        )?;
        let split_face = [
            format!("{linked_root}/f00_1.png"),
            format!("{linked_root}/f00_1.tga"),
        ];
        let face_texture = if uploader.client.find_first(&split_face)?.is_some() {
            uploader
                .layered_actor(&format!("{linked_root}/f00_0.png"), &split_face, None, None)?
                .0
        } else {
            uploader
                .required(
                    &[
                        format!("{linked_root}/f00_0.tga"),
                        format!("{linked_root}/f00_0.png"),
                        format!("{linked_root}/f00.tga"),
                        format!("{linked_root}/f00.png"),
                    ],
                    TextureSampler::repeat_linear(),
                )?
                .0
        };
        let (clips, motions, _) =
            openkart_race_hud::character_motion::bind_linked(linked_root, |asset_path| {
                uploader
                    .client
                    .find(asset_path)?
                    .map(|bytes| ResourceAsset::new("characterAnimation", &bytes).map_err(msg))
                    .transpose()
            })?;
        let mut face_textures = Vec::new();
        let mut face_ids = BTreeSet::new();
        for clip in &clips {
            face_ids.extend(clip.character_faces().map_err(msg)?.iter().copied());
        }
        for id in face_ids.into_iter().filter(|id| *id != 0) {
            let stem = format!("{linked_root}/f{id:02}");
            let detail = [format!("{stem}_1.png"), format!("{stem}_1.tga")];
            let texture = if uploader.client.find_first(&detail)?.is_some() {
                uploader
                    .layered_actor(&format!("{stem}_0.png"), &detail, None, None)?
                    .0
            } else {
                uploader
                    .first(
                        &[format!("{stem}.png"), format!("{stem}.tga")],
                        TextureSampler::repeat_linear(),
                    )?
                    .map(|(texture, _)| texture)
                    .unwrap_or(face_texture)
            };
            face_textures.push([id, texture]);
        }
        Ok(Some(LinkedCharacterActorAssets {
            model,
            clips,
            motions,
            body_texture,
            face_texture,
            face_textures,
            always: linked.always,
        }))
    }
    fn driver_appearance(
        &mut self,
        kart_root: &str,
        layers: impl Into<CharacterLayers>,
        kart_paint: Option<ActorPaint>,
        character_paint: Option<ActorPaint>,
        plate_path: Option<&str>,
        decal_path: Option<&str>,
        costume: Option<&super::cosmetics::RiderCostume>,
        mut options: openkart_race_engine::DriverActorOptions,
        presentation: &Value,
    ) -> Result<DriverAppearance, String> {
        let kart =
            self.prepare_kart_texture(kart_root, kart_paint, plate_path, decal_path, presentation)?;
        let layers = layers.into();
        let rider = self.prepare_rider(
            &layers,
            character_paint,
            costume,
            options.character_animation_type,
        )?;
        if self.client.resource_version()? == "p872" && presentation["envMap"] == 1 {
            let sampler = TextureSampler::from_authored(
                Some(1),
                Some(1),
                Some(1),
                Some(2),
                Some(0),
                Some(1),
                false,
            );
            options.legacy_reflection = self
                .first(&["etc/env.png".into()], sampler)?
                .map(|(texture, _)| texture);
        }
        rider.upload(self, kart, layers, character_paint, options)
    }

    fn prepare_kart_texture(
        &mut self,
        kart_root: &str,
        kart_paint: Option<ActorPaint>,
        plate_path: Option<&str>,
        decal_path: Option<&str>,
        presentation: &Value,
    ) -> Result<PreparedTexture, String> {
        let uploader = self;
        let shared = if presentation.is_null() {
            uploader.client.shared_model_folder(kart_root)?
        } else {
            uploader
                .client
                .shared_kart_folder(kart_root, presentation["addModelFolder"].as_str())?
        };
        let (mask, mut details, overlay) = uploader.kart_layers(kart_root, shared.as_deref())?;
        if let Some(decal_path) = decal_path {
            details.insert(0, decal_path.to_owned());
        }
        let plate = if let Some(plate_path) = plate_path {
            let bytes = uploader
                .client
                .find(plate_path)?
                .ok_or_else(|| format!("missing equipped plate {plate_path}"))?;
            Some(decode_image(plate_path, &bytes)?)
        } else {
            presentation["fixedPlateModel"]
                .as_str()
                .map(|name| load_fixed_plate(uploader.client, name))
                .transpose()?
                .flatten()
        };
        let secondary = presentation.is_object().then(|| {
            ["secondColorSource", "secondHighColorSource"].map(|field| {
                presentation[field]
                    .as_str()
                    .and_then(crate::discovery::parse_argb)
                    .unwrap_or(0)
            })
        });
        uploader.prepare_layered_actor(
            &mask,
            &details,
            Some(&overlay),
            kart_paint,
            plate.as_ref(),
            secondary,
        )
    }

    fn prepare_rider(
        &mut self,
        layers: &CharacterLayers,
        character_paint: Option<ActorPaint>,
        costume: Option<&super::cosmetics::RiderCostume>,
        animation_type: u8,
    ) -> Result<PreparedRider, UniformError> {
        let uploader = self;
        let character_root = layers.root();
        let suit_mask = costume
            .map(|costume| costume.mask.clone())
            .unwrap_or_else(|| format!("{character_root}/0.png"));
        let suit_mask = layers.body(uploader.client, suit_mask)?;
        let suit_detail =
            rider_body_details(character_root, costume, layers.inherits(character_root))
                .into_iter()
                .map(|path| layers.body(uploader.client, path))
                .collect::<Result<Vec<_>, _>>()?;
        let custom_suit = costume.is_some_and(|c| {
            c.mask != format!("{character_root}/0.png") || !c.uses_stock_body(character_root)
        });
        let suit = uploader
            .prepare_layered_actor(&suit_mask, &suit_detail, None, character_paint, None, None)
            .map_err(|error| UniformError::layer(custom_suit, error))?;
        let motion_root = costume.map_or(character_root, |costume| &costume.motion_root);
        let custom_motions = motion_root != character_root;
        let (clips, motions, award, clip_paths) =
            openkart_race_hud::character_motion::bind_character_layers(
                &layers.motion_roots(motion_root),
                animation_type,
                |path| {
                    let source = if layers.inherits(motion_root) {
                        uploader
                            .client
                            .find_exact(path)
                            .map(|file| file.map(|file| file.bytes))
                    } else {
                        uploader.client.find(path)
                    };
                    // Keep archive and registry failures distinct from an absent clip.
                    Ok(source.transpose().map(|bytes| {
                        rider_model(path, &bytes?, "characterAnimation", custom_motions)
                    }))
                },
            )
            .map_err(|error| UniformError::layer(custom_motions, error))?;
        let clips = clips.into_iter().collect::<Result<Vec<_>, _>>()?;

        let mut ids = BTreeSet::new();
        for clip in &clips {
            ids.extend(
                clip.character_faces()
                    .map_err(|error| UniformError::layer(custom_motions, msg(error)))?
                    .iter()
                    .copied(),
            );
        }
        ids.remove(&0);
        let face_root = costume.map_or(character_root, |costume| &costume.face_root);
        let faces = if layers.inherits(face_root) {
            PreparedFaces::Inherited(ids)
        } else {
            uploader
                .prepare_faces(
                    face_root,
                    ids,
                    character_paint,
                    costume.is_some_and(|c| c.fixed_face),
                )
                .map_err(|error| UniformError::layer(face_root != character_root, error))?
        };
        Ok(PreparedRider {
            suit,
            faces,
            clips,
            motions,
            award,
            clip_paths,
        })
    }

    fn prepare_faces(
        &mut self,
        root: &str,
        ids: BTreeSet<u32>,
        paint: Option<ActorPaint>,
        fixed: bool,
    ) -> Result<PreparedFaces, String> {
        let mut face = |id: u32| {
            let stem = format!("{root}/f{id:02}");
            let detail = [format!("{stem}_1.png"), format!("{stem}_1.tga")];
            if self.client.find_first(&detail)?.is_some() {
                return self
                    .prepare_layered_actor(
                        &format!("{stem}_0.png"),
                        &detail,
                        None,
                        paint,
                        None,
                        None,
                    )
                    .map(Some);
            }
            let candidates = if id == 0 {
                vec![
                    format!("{stem}_0.tga"),
                    format!("{stem}_0.png"),
                    format!("{stem}.tga"),
                    format!("{stem}.png"),
                ]
            } else {
                vec![format!("{stem}.png"), format!("{stem}.tga")]
            };
            self.prepare_first(&candidates, TextureSampler::repeat_linear())
        };
        let base = face(0)?.ok_or_else(|| format!("Missing authored face texture {root}/f00"))?;
        let mut variants = Vec::new();
        for id in ids {
            let texture = if fixed { None } else { face(id)? };
            if !fixed && texture.is_none() && id != 2 {
                return Err(format!("Missing authored face texture {root}/f{id:02}"));
            }
            variants.push((id, texture));
        }
        Ok(PreparedFaces::Own(base, variants))
    }
}

/// Both mesh adapters follow the same sampled pose, route and finish clock.
pub(crate) struct ReplayProgress {
    owner: u32,
    route_owner: u32,
    sampler: GhostSampler,
    recorded_finish_ms: Option<f64>,
    observed_finish_ms: Option<f64>,
}

impl ReplayProgress {
    pub(crate) fn new(
        g: &mut BevyRenderer,
        session: u32,
        surfaces: &[String],
        words: &[f64],
        playback: &GhostPlayback,
    ) -> Result<Self, String> {
        let mut sampler = GhostSampler::new(words, playback.time_offset_ms())?;
        let initial = sampler.sample(0.)?;
        let owner = g.ghost_owner_create(words).map_err(msg)?;
        let route = (|| {
            g.ghost_owner_sample(owner, sampler.effective_time_ms(0.))?;
            let id = g.ghost_route_owner_create(session, surfaces)?;
            let [x, y, z] = initial.position;
            if let Err(e) = g.ghost_route_owner_seed(id, [x, z, -y], owner) {
                g.ghost_route_owner_remove(id);
                return Err(e);
            }
            Ok(id)
        })();
        let route_owner = route.map_err(|e| {
            g.ghost_owner_remove(owner);
            msg(e)
        })?;
        let recorded_finish_ms = (playback.drivers().len() == 1 && playback.best_time_ms() > 0)
            .then_some(playback.best_time_ms() as f64);
        Ok(Self {
            owner,
            route_owner,
            sampler,
            recorded_finish_ms,
            observed_finish_ms: None,
        })
    }
    pub(crate) fn reset(&mut self, g: &mut BevyRenderer) -> Result<(), String> {
        self.observed_finish_ms = None;
        self.sampler.reset()?;
        g.ghost_owner_sample(self.owner, self.sampler.effective_time_ms(0.))
            .map_err(msg)
    }
    pub(crate) fn sample(
        &mut self,
        renderer: &mut BevyRenderer,
        elapsed_ms: f64,
        total_laps: u32,
        progress: &mut super::hud::ParticipantProgress,
    ) -> Result<super::ghost::GhostSample, String> {
        let sample = self.sampler.sample(elapsed_ms)?;
        let ghost_time = self.sampler.effective_time_ms(elapsed_ms);
        renderer
            .ghost_owner_sample(self.owner, ghost_time)
            .map_err(msg)?;
        let route = renderer
            .ghost_route_owner_sample(self.route_owner, ghost_time)
            .map_err(msg)?;
        if self.recorded_finish_ms.is_none() && route[1] > f64::from(total_laps) {
            self.observed_finish_ms.get_or_insert(elapsed_ms);
        }
        let finish = self
            .recorded_finish_ms
            .filter(|&time| elapsed_ms >= time)
            .or(self.observed_finish_ms);

        progress.replay(route[4], finish);
        Ok(sample)
    }
    pub(crate) fn dispose(self, g: &mut BevyRenderer) {
        g.ghost_route_owner_remove(self.route_owner);
        g.ghost_owner_remove(self.owner);
    }
}
struct WorldGhost {
    progress: ReplayProgress,
    name: String,
    tint: Option<u32>,
}

// Everyone starts on the same race clock. Each driver's elapsed time stops
// at their own finish, so the latest accepted value follows the field until
// the last finisher and stays fixed during results, pause and redraw.
pub(crate) fn replay_elapsed_ms(local_ms: f64, peers: &[crate::RolloutFrame]) -> f64 {
    peers.iter().fold(local_ms, |ms, f| ms.max(f.elapsed_ms))
}

struct LinkedCharacterActorAssets {
    model: ResourceAsset,
    clips: Vec<ResourceAsset>,
    motions: Vec<[i32; 5]>,
    body_texture: u32,
    face_texture: u32,
    face_textures: Vec<[u32; 2]>,
    always: bool,
}

// A scene has its own pose and material clocks. Share the decoded geometry
// and texture bindings, and grow this pool only for overlapping effects.
struct ItemScenes {
    alpha: Option<f32>,
    asset: ResourceAsset,
    bindings: Vec<f64>,
    keys: Vec<String>,
    scenes: Vec<(u32, usize)>,
}

impl ItemScenes {
    fn add(&mut self, renderer: &mut BevyRenderer, view: u32) -> Result<(), String> {
        let scene = renderer
            .map_item_source(view, &self.asset, &CLIENT_TO_WORLD_TRACK, &self.bindings)
            .map_err(msg)?;
        if let Some(alpha) = self.alpha {
            renderer.map_item_alpha(view, scene, alpha).map_err(msg)?;
        }
        self.scenes.push((scene, 0));
        Ok(())
    }
}

// Replacing hue with red while retaining HSV saturation and value
// reduces to (max, min, min). Preserve alpha and neutral highlights.
fn repaint_water(rgba: &mut [u8]) {
    for pixel in rgba.chunks_exact_mut(4) {
        let (r, g, b) = (pixel[0], pixel[1], pixel[2]);
        if u16::from(b) * 2 > u16::from(r) + u16::from(g) {
            let low = r.min(g).min(b);
            pixel[..3].copy_from_slice(&[r.max(g).max(b), low, low]);
        }
    }
}

#[test]
fn water_repaint_keeps_alpha_and_strict_blue_threshold() {
    let mut pixels = [
        5, 120, 201, 77, 180, 120, 150, 255, 240, 255, 248, 0, 255, 255, 255, 18,
    ];
    repaint_water(&mut pixels);
    assert_eq!(
        pixels,
        [201, 5, 5, 77, 180, 120, 150, 255, 255, 240, 240, 0, 255, 255, 255, 18]
    );
}

// Actor indices follow camera order. Item targets always use original grid slots.
struct FlyingRider {
    actor: u32,
    slot: usize,
    hits: Vec<u64>,
}

struct ItemRival {
    slot: usize,
    actor: u32,
    hidden: bool,
}

pub struct WorldScene {
    podium: Option<podium::Podium>,
    split: Option<(frame::SplitScreen, crate::desktop::hud::Hud)>,
    #[cfg(any(test, feature = "capture-fixtures"))]
    pub(crate) offscreen: bool,
    item_rivals: Vec<ItemRival>,
    item_aims: [bool; openkart_rules::race_items::STORY_SEATS],
    outlines: super::item_outline::Outlines,
    pending_balloons: Vec<(u32, u32)>,
    story_models: Vec<ItemScenes>,
    session: u32,
    race: u32,
    view: u32,
    driver_actor: u32,
    target: u32,
    size: [u32; 2],
    clear_color: [f32; 4],
    video: VideoSettings,
    crt_overlay: Option<u32>,
    dummy_plane: Option<frame::DummyPlane>,
    has_blur: bool,
    rain_sound: bool,
    rain_volume: Option<f64>,
    rain_on_start: bool,
    event_effects: Vec<bool>,
    diagnostics: bool,
    frame_evidence: Option<serde_json::Value>,
    live_count: usize,
    story_drivers: Vec<crate::story::hud::Driver>,
    primary_slot: usize,
    scanned: Vec<Vec<f64>>,
    insets: insets::Insets,
    reticle: reticle::Reticle,
    item_screens: super::hud::ItemScreens,
    projection: Option<Vec<crate::RolloutFrame>>,
    projected_dnf: [bool; 8],
    rank_teams: [u8; 8],
    receipt: Option<[Option<u8>; 8]>,
    ghost: Vec<WorldGhost>,
    has_opening_particle: bool,
    flying_riders: Vec<FlyingRider>,
    pet: Option<super::race_pet::OrdinaryPet>,
    peer_pets: Vec<super::race_pet::OrdinaryPet>,
    pub(crate) hud: HudRenderer,
}

fn player_minimap_tint(paint: Option<ActorPaint>) -> Option<u32> {
    openkart_race_hud::scene::minimap_marker_tint(None, paint.map(|paint| paint.primary))
}

pub(crate) fn apply_settlement(
    finish: &mut openkart_race_hud::finish::FinishFrame,
    obs: &FrameObservation,
    local_record: Option<(bool, Option<u32>)>,
) {
    // The projected results panel uses the camera driver's best completed lap.
    let (new_record, best_ms) = local_record.map_or((false, obs.best_lap_ms), |(record, best)| {
        (record, f64::from(best.unwrap_or_default()))
    });
    if let Some(results) = &mut finish.results {
        results.whole_race_best_ms = best_ms;
    }
    finish.record_at_ms = if new_record && finish.results.is_some() {
        finish
            .record_at_ms
            .or(finish.finish_at_ms.map(|time| time + 3000.))
    } else {
        None
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use openkart_race_hud::{finish::FinishFrame, orchestrator::RaceResults};

    fn story_pair(balloon: bool) -> crate::story::Mission {
        let mut mission = crate::story::Mission::default();
        mission.actors = vec![Value::Null; 2];
        mission.npc_appearances = vec![
            NpcAppearance {
                uniform: std::num::NonZeroU16::new(7),
                mini: true,
                ..Default::default()
            },
            NpcAppearance {
                balloon: std::num::NonZeroU16::new(u16::from(balloon)),
                ..Default::default()
            },
        ];
        mission
    }

    #[test]
    fn npc_face_only_uniform_keeps_stock_tga_with_or_without_another_balloon() {
        let layers = CharacterLayers::from("character_/rider");
        let root = layers.root();
        let costume = RiderCostume::face_only(root);
        // A single uncompressed BGR pixel. Neither PNG plane is present.
        let tga = [
            0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 0, 24, 0, 3, 2, 1,
        ];
        for balloon in [false, true] {
            let mission = story_pair(balloon);
            let (models, batched) = prepare_story_drivers(Some(&mission), |i, _, npc| {
                resolve_npc_uniform(i, npc, |id| {
                    let details =
                        rider_body_details(root, id.map(|_| &costume), layers.inherits(root));
                    let path = details
                        .iter()
                        .find(|p| *p == "character_/rider/body.tga")
                        .ok_or_else(|| UniformError::Resource("missing stock body".into()))?;
                    let (_, rgba) = decode_image(path, &tga)?;
                    Ok((id, rgba))
                })
            })
            .unwrap();
            assert_eq!(batched, balloon);
            assert_eq!(
                models,
                [(Some(7), vec![1, 2, 3, 255]), (None, vec![1, 2, 3, 255])]
            );
        }
    }

    #[test]
    fn npc_damaged_uniform_uses_stock_with_or_without_another_balloon() {
        for balloon in [false, true] {
            let mission = story_pair(balloon);
            let mut attempts = Vec::new();
            let (models, batched) = prepare_story_drivers(Some(&mission), |i, _, npc| {
                resolve_npc_uniform(i, npc, |id| {
                    attempts.push((i, id));
                    if id.is_some() {
                        rider_model("costume/model/winter.1s", &[0xff], "model", true)?;
                    }
                    Ok((id, npc.mini))
                })
            })
            .unwrap();
            assert_eq!(batched, balloon);
            assert_eq!(models, [(None, true), (None, false)]);
            assert_eq!(attempts, [(0, Some(7)), (0, None), (1, None)]);
        }
    }

    #[test]
    fn npc_required_layers_and_stock_failures_propagate() {
        let npc = story_pair(true).npc_appearances[0];
        let error = resolve_npc_uniform::<()>(0, npc, |id| {
            assert_eq!(id, Some(7), "a required layer must never trigger a retry");
            Err(UniformError::layer(
                false,
                "unreadable inherited motion".into(),
            ))
        })
        .unwrap_err();
        assert_eq!(error, "unreadable inherited motion");
        let error = resolve_npc_uniform::<()>(0, npc, |id| match id {
            Some(_) => Err(UniformError::Unavailable("missing costume model".into())),
            None => Err(UniformError::Resource("missing inherited body".into())),
        })
        .unwrap_err();
        assert_eq!(error, "missing inherited body");
    }

    #[test]
    fn npc_install_error_is_never_retried_as_a_missing_uniform() {
        for balloon in [false, true] {
            let mission = story_pair(balloon);
            let mut attempts = Vec::new();
            let result =
                prepare_story_drivers::<()>(Some(&mission), |i, _, npc| {
                    let uniform = resolve_npc_uniform(i, npc, |id| {
                        attempts.push(id);
                        Ok(id)
                    })?;
                    assert_eq!(uniform, Some(7));
                    let mut resident = HashMap::new();
                    let sampler = TextureSampler::repeat_linear();
                    let texture = PreparedTexture::Pixels {
                        path: "costume/texture/winter.png".into(),
                        sampler,
                        layout: pack_rgba_texture([1, 1], &[255; 4], sampler),
                        rgba: vec![255; 4],
                    };
                    let result = texture.install(&mut resident, |_, _| {
                        Err("renderer rejected texture".into())
                    });
                    assert!(resident.is_empty());
                    result.map(|_| ())
                });
            assert_eq!(result.unwrap_err(), "renderer rejected texture");
            assert_eq!(attempts, [Some(7)]);
        }
    }

    #[test]
    fn ghost_only_replaces_optional_appearance_errors_before_install() {
        let missing = || Err::<u32, _>("missing inherited face".to_owned());
        assert_eq!(
            install_ghost(0, missing(), true, |_| panic!("required layers")),
            Err::<(), _>("missing inherited face".into())
        );
        assert_eq!(
            install_ghost(0, missing(), false, |actor| Ok(actor.unwrap_or(42))),
            Ok(42)
        );
        let error = install_ghost(0, Ok(7), false, |actor| {
            assert_eq!(actor, Some(7));
            Err::<(), _>("renderer rejected actor".into())
        })
        .unwrap_err();
        assert_eq!(error, "renderer rejected actor");
    }

    #[test]
    #[ignore = "requires an isolated desktop GPU process"]
    fn garage_failed_mount_releases_view_and_target() -> Result<(), String> {
        let size = [64, 64];
        let mut gpu = pollster::block_on(BevyRenderer::offscreen(size, true)).map_err(msg)?;
        let session = gpu.simulation_begin().map_err(msg)?;
        let free = gpu.port_free_image_slots().map_err(msg)?;
        let image = |gpu: &mut BevyRenderer| {
            gpu.port_image(1, 1, &[1001, 1001, 1006, 1006], &[0; 4], false)
                .map_err(msg)
        };
        // Abort before commit, as on a missing required texture. Exercise more than
        // the entire view budget on the same renderer.
        for attempt in 0..65 {
            let mut pending = PendingView::new(&mut gpu, size)?;
            let plane = image(pending.renderer)?;
            pending.dummy_plane = Some(frame::DummyPlane::AfterDepthClear(plane));
            pending
                .renderer
                .map_create(pending.view, session, false)
                .map_err(msg)?;
            // Missing crosshair B must not hide a later successful upload.
            let a = image(pending.renderer)?;
            let c = image(pending.renderer)?;
            pending.reticle = Some(reticle::Reticle::with_images([Some(a), None, Some(c)]));
            if attempt % 2 == 0 {
                pending.item_screens = Some(Default::default());
            }
            let images = [pending.target, plane, a, c];
            drop(pending);
            assert!(gpu.port_images_released(&images).map_err(msg)?);
            assert_eq!(gpu.port_free_image_slots().map_err(msg)?, free);
        }
        let mut pending = PendingView::new(&mut gpu, size)?;
        let view = pending.view;
        let id = image(pending.renderer)?;
        pending.reticle = Some(reticle::Reticle::with_images([None, Some(id), None]));
        pending.item_screens = Some(Default::default());
        let (target, mut reticle, mut screens) = pending.commit_race();
        assert_eq!(gpu.port_free_image_slots().map_err(msg)?, free - 2);
        assert!(!gpu.port_images_released(&[id]).map_err(msg)?);
        reticle.dispose(&mut gpu);
        screens.dispose(&mut gpu);
        assert!(gpu.port_images_released(&[id]).map_err(msg)?);
        assert!(!gpu.port_images_released(&[target]).map_err(msg)?);
        gpu.remove_view(view).map_err(msg)?;
        gpu.port_remove(2, target).map_err(msg)?;
        assert_eq!(gpu.port_free_image_slots().map_err(msg)?, free);

        let pending = PendingView::new(&mut gpu, size)?;
        let view = pending.view;
        let target = pending.commit();
        assert!(!gpu.port_images_released(&[target]).map_err(msg)?);
        gpu.remove_view(view).map_err(msg)?;
        gpu.port_remove(2, target).map_err(msg)?;
        gpu.simulation_end(session).map_err(msg)?;

        // A full view table must also roll back the target allocated first.
        let mut views = Vec::new();
        for _ in 0..64 {
            views.push(gpu.create_view().map_err(msg)?);
        }
        assert!(PendingView::new(&mut gpu, size).is_err());
        assert_eq!(gpu.port_free_image_slots().map_err(msg)?, free);
        for view in views {
            gpu.remove_view(view).map_err(msg)?;
        }
        Ok(())
    }

    #[test]
    fn projected_replay_keeps_running_after_the_camera_driver_finishes() -> Result<(), String> {
        let playback = crate::host::ghost::synthetic_ksv(
            "village_R01",
            2_000,
            &[(0, 0, 0, 0), (10, 100, 20, 0), (20, 200, 40, 0)],
        )?;
        let mut replay = playback.sampler()?;
        let first = crate::RolloutFrame {
            finish_ms: Some(1_000.),
            elapsed_ms: 1_000.,
            ..Default::default()
        };
        let mut second = crate::RolloutFrame {
            elapsed_ms: 1_000.,
            ..Default::default()
        };
        let before = replay.sample(replay_elapsed_ms(first.elapsed_ms, &[second]))?;
        second.elapsed_ms = 1_500.;
        let after = replay.sample(replay_elapsed_ms(first.elapsed_ms, &[second]))?;
        assert!(after.position[0] > before.position[0]);
        assert_eq!(after.time_ms, 1_500.);
        assert_eq!(
            replay_elapsed_ms(second.elapsed_ms, &[first]),
            after.time_ms
        );
        second.finish_ms = Some(second.elapsed_ms);
        second.time_ms = 20_000.;
        assert_eq!(
            replay_elapsed_ms(first.elapsed_ms, &[second]),
            after.time_ms
        );
        assert_eq!(replay_elapsed_ms(first.elapsed_ms, &[]), first.elapsed_ms);
        assert_eq!(replay_elapsed_ms(0., &[Default::default()]), 0.);
        Ok(())
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P3563_DATA"]
    fn abyss_hairpin_resolves_authored_pirate_textures() -> Result<(), String> {
        let path = std::path::PathBuf::from(
            std::env::var_os("OPENKART_TEST_P3563_DATA").ok_or("set OPENKART_TEST_P3563_DATA")?,
        );
        let mut client = Client::open_with_region(&path, crate::Region::Cn)?;
        let track = client.read_track("abyss_R02")?;
        let root = parent(&track.path)?;
        let directories = track_texture_directories(&mut client, root, "abyss_R02", false)?;
        for name in ["pira_arrowf01", "pira_bfence", "pira_woodfence"] {
            let candidates = scene_texture_candidates(name, &directories, true);
            let (path, bytes) = client
                .find_first(&candidates)?
                .ok_or_else(|| format!("abyss_R02 is missing {name}"))?;
            assert!(path.starts_with("theme_/pirate/texture/"), "{path}");
            decode_texture(&path, &bytes).map_err(|error| format!("{path}: {error}"))?;
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P872_DATA"]
    fn forest_resolves_mirrored_advertisement_textures() -> Result<(), String> {
        let path = std::path::PathBuf::from(
            std::env::var_os("OPENKART_TEST_P872_DATA").ok_or("set OPENKART_TEST_P872_DATA")?,
        );
        let mut client = Client::open_with_region(&path, crate::Region::Cn)?;
        let track = client.read_track("forest_R04")?;
        let root = parent(&track.path)?;
        let directories = track_texture_directories(&mut client, root, "forest_R04", false)?;
        check_advertisements(&mut client, &directories, "default/village")
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P3563_DATA"]
    fn abyss_hairpin_resolves_authored_advertisements() -> Result<(), String> {
        let path = std::path::PathBuf::from(
            std::env::var_os("OPENKART_TEST_P3563_DATA").ok_or("set OPENKART_TEST_P3563_DATA")?,
        );
        let mut client = Client::open_with_region(&path, crate::Region::Cn)?;
        let directories =
            track_texture_directories(&mut client, "track_/abyss_R02", "abyss_R02", false)?;
        check_advertisements(&mut client, &directories, "tomb/village")
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P1141_DATA, P1243 and P1616"]
    fn legacy_cn_race_textures_use_their_declared_banks() -> Result<(), String> {
        for pack in ["P1141", "P1243", "P1616"] {
            let data =
                std::env::var(format!("OPENKART_TEST_{pack}_DATA")).map_err(|e| e.to_string())?;
            let mut client = Client::open(Path::new(&data))?;
            let directories = advertisement_directories(&mut client, "forest")?;
            check_advertisements(&mut client, &directories, "default/village")?;
            let plate =
                load_fixed_plate(&mut client, "pc방번호판")?.ok_or("missing fixed plate")?;
            assert_eq!(plate.1.len(), (plate.0[0] * plate.0[1] * 4) as usize);
        }
        Ok(())
    }

    #[test]
    fn mixed_track_weather_search_is_ordered_and_keeps_camera_ownership() {
        let mut paths = Vec::new();
        assert!(race_track_config("track_/course", true, |path| {
            paths.push(path.to_owned());
            Ok(None)
        })
        .unwrap()
        .is_none());
        assert_eq!(
            paths,
            [
                "track_/course/track.bml",
                "track/course/track.bml",
                "track_/course/track.Eml",
                "track/course/track.Eml",
                "track_/course/track.kml",
                "track/course/track.kml",
                "track_/course/track.xml",
                "track/course/track.xml",
            ]
        );
        let xml = |text: &str| {
            format!("\u{feff}<?xml version='1.0' encoding='UTF-16'?>{text}")
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>()
        };
        for (i, candidate) in paths.iter().enumerate() {
            let config = race_track_config("track_/course", true, |path| {
                Ok((path == candidate).then(|| xml("<trackInfo/>")))
            })
            .unwrap()
            .unwrap();
            assert_eq!(config.document["name"], "trackInfo");
            assert_eq!(config.camera_source, matches!(i, 0 | 6));
        }
        for other in [&paths[1], &paths[4], &paths[6]] {
            let result = race_track_config("track_/course", true, |path| {
                Ok((path == paths[0] || path == other).then(|| xml("<trackInfo/>")))
            });
            assert!(result.err().unwrap().contains("ambiguous"));
        }
        let broken = race_track_config("track_/course", true, |path| {
            Ok((path == paths[6]).then(|| xml("<trackInfo>")))
        });
        assert!(broken.err().unwrap().contains(&paths[6]));
        let io = race_track_config("track_/course", true, |path| {
            if path == paths[3] {
                return Err("read failed".into());
            }
            Ok((path == paths[0]).then(|| xml("<trackInfo/>")))
        });
        assert_eq!(io.err().as_deref(), Some("read failed"));

        let mut ordinary = Vec::new();
        race_track_config("track_/course", false, |path| {
            ordinary.push(path.to_owned());
            Ok(None)
        })
        .unwrap();
        assert_eq!(ordinary, [paths[0].clone(), paths[6].clone()]);
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P2626_DATA"]
    fn p2626_weather_respects_the_model_and_config_owners() -> Result<(), String> {
        let data = std::env::var("OPENKART_TEST_P2626_DATA").map_err(|e| e.to_string())?;
        let mut client = Client::open_with_region(Path::new(&data), crate::Region::Cn)?;
        assert!(client.is_p2626());
        for (id, has_config, rain, lightning) in [
            ("olympos_S03", false, None, false),
            ("olympos_I01", true, Some((true, true)), true),
            ("god_I02", true, Some((true, false)), true),
            ("god_I03", false, None, true),
            ("camelot_S03", true, Some((false, false)), false),
            ("village_R01", false, Some((false, false)), false),
            ("village_I13:track_rvs", false, None, false),
        ] {
            let asset = client.read_track(id)?;
            let config = race_track_config(parent(&asset.path)?, client.is_p2626(), |path| {
                client.track_config_bytes(path)
            })?;
            assert_eq!(asset.absence_authoritative, id == "village_R01");
            assert_eq!(config.is_some(), has_config, "{id}");
            let track = ResourceAsset::new("track", &asset.bytes).map_err(msg)?;
            let display: Value =
                serde_json::from_str(&track.track_data("display", -1, false, false).map_err(msg)?)
                    .map_err(|e| e.to_string())?;
            assert_eq!(
                display["lightningEffect"]["name"] == "LightningEffect",
                lightning,
                "{id}"
            );
            let plan = RaceEnvironmentPlan::from_track(
                &track,
                asset.path.rsplit('/').next().unwrap(),
                config.as_ref().map(|c| &c.document),
                asset.absence_authoritative,
                &[],
            );
            if let Some(expected) = rain {
                let plan = plan?;
                assert_eq!((plan.rain, plan.rain_on_start), expected, "{id}");
                assert_eq!(plan.rain_volume, lightning.then_some(1.0), "{id}");
                assert_eq!(
                    plan.lightning_uv_rect,
                    lightning.then_some([0., 0., 64., 64.]),
                    "{id}"
                );
            } else {
                assert!(plan
                    .unwrap_err()
                    .contains("authoritative track config absence"));
            }
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P2626_DATA"]
    fn p2626_story_tracks_resolve_offline_advertisements() -> Result<(), String> {
        let data = std::env::var("OPENKART_TEST_P2626_DATA").map_err(|e| e.to_string())?;
        let mut client = Client::open_with_region(Path::new(&data), crate::Region::Cn)?;
        assert!(client.is_p2626());
        for (id, alternate, count) in [
            ("sword_I01", "village", 1),
            ("moonhill_I01_sn08", "mine", 5),
            ("china_R02_sn11", "village", 6),
        ] {
            let track = client.read_track(id)?;
            let directories =
                track_texture_directories(&mut client, parent(&track.path)?, id, false)?;
            let scene = ResourceAsset::new("track", &track.bytes).map_err(msg)?;
            let manifest: SceneManifest =
                serde_json::from_str(&scene.scene_requirements().map_err(msg)?)
                    .map_err(|e| e.to_string())?;
            let names = manifest
                .textures
                .into_iter()
                .filter_map(|binding| binding.name)
                .filter(|name| name.starts_with("ad_"))
                .collect::<BTreeSet<_>>();
            assert_eq!(names.len(), count, "{id}");
            for name in names {
                let candidates = scene_texture_candidates(&name, &directories, true);
                let (path, bytes) = client
                    .find_first(&candidates)?
                    .ok_or_else(|| format!("{id} missing {name}"))?;
                assert_eq!(
                    path,
                    format!("zeta_/cn/ppl/ingame/default/{alternate}/{name}.png")
                );
                let decoded = decode_texture(&path, &bytes)?;
                let width = if name.starts_with("ad_board_") {
                    128
                } else {
                    256
                };
                assert_eq!((decoded.width, decoded.height), (width, 64));
                let pixels = &decoded.levels[0].1;
                assert_eq!(pixels.len(), width as usize * 64 * 4);
                assert!(pixels.chunks_exact(4).all(|pixel| pixel[3] != 0), "{path}");
                assert!(
                    pixels.chunks_exact(4).any(|pixel| pixel != &pixels[..4]),
                    "{path}"
                );
            }
        }
        Ok(())
    }

    fn check_advertisements(
        client: &mut Client<'_>,
        directories: &[String],
        campaign_theme: &str,
    ) -> Result<(), String> {
        for name in [
            "ad_board_a",
            "ad_board_b",
            "ad_board_c",
            "ad_fence_a",
            "ad_fence_b",
            "ad_fence_c",
            "ad_start",
        ] {
            let candidates = scene_texture_candidates(name, directories, true);
            let (path, bytes) = client
                .find_first(&candidates)?
                .ok_or_else(|| format!("Missing {name} for {campaign_theme}"))?;
            assert_eq!(
                path,
                format!("zeta_/cn/ppl/ingame/{campaign_theme}/{name}.png")
            );
            decode_texture(&path, &bytes).map_err(|error| format!("{path}: {error}"))?;
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P3563_DATA"]
    fn abyss_hairpin_road_support_and_wall_contact() -> Result<(), String> {
        use crate::{Race, RaceOptions, Region};

        let path = std::path::PathBuf::from(
            std::env::var_os("OPENKART_TEST_P3563_DATA").ok_or("set OPENKART_TEST_P3563_DATA")?,
        );
        let mut race = Race::load_with_equipment(
            &path,
            "abyss_R02",
            "dragon_redV1",
            "bazzi_bumblebee",
            RaceOptions::new(10),
            Region::Cn,
            None,
        )?
        .into_headless_session()?;
        for tick in 1..=450 {
            race.advance(f64::from(tick * 16), &[])?;
        }
        assert_eq!(race.last.phase, 2);
        // Inject the reproduction pose into the resident kart's position,
        // linear/angular velocity and right/forward/up columns.
        let position = [197.1, 92.139_221, -588.225];
        let velocity = [0., 0., 0.];
        let forward = [-0.354, 0., -0.935];
        let right = [-0.935, 0., 0.354];
        let up = [0., 1., 0.];
        let write_pose =
            |race: &mut crate::NativeSession<openkart_race_engine::HeadlessRaceHost>,
             position: [f64; 3],
             velocity: [f64; 3],
             right: [f64; 3],
             forward: [f64; 3]| {
                let values: Vec<_> = [position, velocity, [0.; 3], right, forward, up]
                    .into_iter()
                    .flatten()
                    .collect();
                race.engine
                    .simulation_write(race.session, 1, 0, 0, 0, &values)
                    .map_err(|error| error.to_string())
            };
        write_pose(&mut race, position, velocity, right, forward)?;
        for tick in 451..=470 {
            let state = race.advance(f64::from(tick * 16), &[])?;
            assert!((state.position[1] - position[1]).abs() < 0.02);
            assert!(!state.reset_kart_action);
            assert_eq!(race.wheel_hits(), [true; 4]);
        }

        write_pose(
            &mut race,
            [197.1, 92.139_221, -589.],
            [0., 0., 35.],
            [1., 0., 0.],
            [0., 0., 1.],
        )?;
        for tick in 471..=505 {
            let state = race.advance(f64::from(tick * 16), &[])?;
            assert!(state.position[2] < -585., "{:?}", state.position);
        }
        assert!(race.last.velocity[2] <= 0., "{:?}", race.last.velocity);

        // The actual reset surface is between the two approach lanes,
        // farther along the hairpin. Its authored contact must still recover.
        write_pose(
            &mut race,
            [198., 95.018_044, -646.],
            [0.; 3],
            [-1., 0., 0.],
            [0., 0., -1.],
        )?;
        let mut reset = false;
        for tick in 506..=635 {
            reset |= race.advance(f64::from(tick * 16), &[])?.reset_kart_action;
        }
        assert!(reset, "the original reset surface did not trigger recovery");
        assert!((race.last.position[2] + 646.).abs() > 10.);
        race.end();
        Ok(())
    }

    #[test]
    fn minimap_uses_primary_paint_even_when_rank_color_differs() {
        let paint = ActorPaint {
            primary: 0xffe82706,
            rank: 0xff960f12,
            highlight: 0,
        };
        assert_eq!(player_minimap_tint(Some(paint)), Some(0xe82706));
        assert_eq!(player_minimap_tint(None), None);
    }

    #[test]
    fn settlement_uses_the_saved_pb_and_record_flag() {
        let predicted = FinishFrame {
            finish_at_ms: Some(500.),
            record_at_ms: Some(3500.),
            results: Some(RaceResults {
                finish_ms: 3000.,
                whole_race_best_ms: 3000.,
            }),
            ..Default::default()
        };
        let mut frame = predicted;
        let obs = FrameObservation {
            best_lap_ms: 1000.,
            ..Default::default()
        };
        apply_settlement(&mut frame, &obs, Some((false, Some(2500))));
        assert_eq!(frame.results.unwrap().whole_race_best_ms, 2500.);
        assert_eq!(frame.record_at_ms, None);
        apply_settlement(&mut frame, &obs, Some((false, None)));
        assert_eq!(frame.results.unwrap().whole_race_best_ms, 0.);
        apply_settlement(&mut frame, &obs, Some((true, Some(3000))));
        assert_eq!(frame.record_at_ms, Some(3500.));
    }

    #[test]
    fn projected_results_display_the_shortest_lap_and_keep_dnf_without_time() {
        use openkart_race_engine::race_frame_presentation::NormalRaceFrame;
        use openkart_race_hud::{finish::FinishNodes, HudStyle};

        let mut obs = FrameObservation::default();
        let running = crate::RolloutFrame {
            phase: 2,
            lap: 2,
            elapsed_ms: 51_328.,
            best_lap_ms: 43_652.,
            ..Default::default()
        };
        obs.project(&running, 100, false);
        let live = obs.hud_input(NormalRaceFrame::driver_hud(&running).unwrap(), 2);
        assert_eq!(live.best_lap_ms, 43_652.);
        assert!(live.results.is_none());

        let finished = crate::RolloutFrame {
            phase: 4,
            lap: 3,
            elapsed_ms: 84_982.,
            finish_ms: Some(84_982.),
            best_lap_ms: 41_330.,
            ..running
        };
        obs.project(&finished, 200, true);
        let mut finish = NormalRaceFrame::driver_hud(&finished)
            .unwrap()
            .finish
            .unwrap();
        apply_settlement(&mut finish, &obs, None);
        assert_eq!(finish.results.unwrap().finish_ms, 84_982.);
        assert_eq!(finish.results.unwrap().whole_race_best_ms, 41_330.);
        assert_eq!(finish.record_at_ms, None);
        let patches = finish.patches(
            FinishNodes {
                best: [Some(1), Some(2), Some(3)],
                ..Default::default()
            },
            HudStyle::Modern,
        );
        assert_eq!(
            patches
                .iter()
                .map(|patch| patch.value.as_str())
                .collect::<Vec<_>>(),
            openkart_race_hud::format_race_time(41_330.)
        );

        let dnf = crate::RolloutFrame {
            phase: 4,
            ..running
        };
        obs.project(&dnf, 200, true);
        let mut finish = NormalRaceFrame::driver_hud(&dnf).unwrap().finish.unwrap();
        apply_settlement(&mut finish, &obs, None);
        assert!(finish.results.is_none());
    }
}

impl WorldScene {
    pub(crate) fn update_story(
        &mut self,
        renderer: &mut BevyRenderer,
        fleet: Option<u32>,
        mission: &mut crate::story::Mission,
        now: u32,
        obs: &FrameObservation,
    ) -> Result<(), String> {
        self.insets.begin(renderer, obs, self.primary_slot);
        if let Some(id) = fleet {
            renderer
                .map_story_fleet_result(
                    self.view,
                    id,
                    now,
                    std::mem::take(&mut mission.rider_results),
                )
                .map_err(msg)?;
            if self.video.stress_mirror && mission.items.is_none() {
                self.insets
                    .observe_fleet(renderer, id, mission.actors.len())
                    .map_err(msg)?;
            }
        }
        self.story_drivers.clone_from(&mission.hud_drivers);
        self.hud.update_story(mission, now);
        let Some(items) = mission.items.as_mut() else {
            return Ok(());
        };
        self.present_items(
            renderer,
            &mut items.bank.media,
            now,
            obs,
            mission.report.passed.is_none(),
        )?;
        if mission.report.passed.is_some() {
            self.item_screens.reset();
            self.outlines
                .apply(renderer, self.view, true)
                .map_err(msg)?;
        }
        Ok(())
    }

    pub(crate) fn update_items(
        &mut self,
        renderer: &mut BevyRenderer,
        items: &mut crate::item_media::ItemMedia,
        now: u32,
        obs: &FrameObservation,
    ) -> Result<(), String> {
        self.present_items(renderer, items, now, obs, self.receipt.is_none())
    }

    fn present_items(
        &mut self,
        renderer: &mut BevyRenderer,
        items: &mut crate::item_media::ItemMedia,
        now: u32,
        obs: &FrameObservation,
        racing: bool,
    ) -> Result<(), String> {
        self.insets.begin(renderer, obs, self.primary_slot);
        let clock = obs.time_ms as u32;
        self.scanned = items
            .driver_slot()
            .and_then(|slot| items.view.scanned(slot))
            .unwrap_or_default();
        self.reticle.update(items, now);
        self.item_screens.observe(items, obs);
        self.insets.observe(items, clock);
        for rider in &mut self.flying_riders {
            rider.hits.clear();
            rider
                .hits
                .extend(items.view.active.iter().filter_map(|row| {
                    super::race_pet::flying_hit(row, rider.slot).then_some(row.cast)
                }));
            renderer
                .observe_driver_flying_hits(
                    self.view,
                    rider.actor,
                    obs.revision.generation,
                    obs.time_ms,
                    &rider.hits,
                )
                .map_err(msg)?;
        }
        // Use the participant's visibility input so the body, linked props,
        // shadow and booster mounts disappear together. The local driver and
        // replay ghosts are never members of the item opponent list.
        for rival in &mut self.item_rivals {
            let hidden = items.hides_vehicle(rival.slot);
            if rival.hidden != hidden {
                let arg = rival.actor * 2 + u32::from(!hidden);
                renderer
                    .map_command(self.view, 4, 0., f64::from(arg))
                    .map_err(msg)?;
                rival.hidden = hidden;
            }
        }
        self.outlines.begin_placements();
        let mut placements = Vec::with_capacity(self.story_models.len());
        for pool in &mut self.story_models {
            let mut used = 0;
            for key_index in 0..pool.keys.len() {
                for i in 0..items.instances(&pool.keys[key_index]) {
                    let key = &pool.keys[key_index];
                    let Some((parent, start)) = items.placement(key, i, now) else {
                        // Stationary objects have sparse indices. Per-cast
                        // placements are dense and end on the first miss.
                        if matches!(key.as_str(), "cube" | "target") {
                            continue;
                        }
                        break;
                    };
                    if used == pool.scenes.len() {
                        pool.add(renderer, self.view)?;
                    }
                    let (scene, slot) = &mut pool.scenes[used];
                    *slot = key_index;
                    self.outlines
                        .placement(*scene, &pool.keys[key_index], items.view.now, start);
                    placements.push(openkart_simulation::race_driver::ScenePlacement {
                        scene: *scene,
                        parent,
                        visible: true,
                        restart_at: start.map(|t| clock.saturating_sub(now.saturating_sub(t))),
                    });
                    used += 1;
                }
            }
            for &(scene, _) in &pool.scenes[used..] {
                placements.push(openkart_simulation::race_driver::ScenePlacement {
                    scene,
                    parent: openkart_rules::item_presentation::identity_mat4(),
                    visible: false,
                    restart_at: None,
                });
            }
        }
        let actors = std::iter::once((self.primary_slot, self.driver_actor))
            .chain(self.item_rivals.iter().map(|r| (r.slot, r.actor)));
        self.outlines
            .stage(&items.view, actors.clone(), self.projection.as_deref());
        for (slot, actor) in actors {
            if let Some(state) = items.take_balloon(slot) {
                self.pending_balloons.push((actor, state));
            }
            for motion in items.take_released(slot) {
                renderer
                    .map_actor_control(self.view, actor, 0, 7, motion)
                    .map_err(msg)?;
            }
            // A skipped frame can contain an old release and a new hold.
            // Apply the current grid slot's pose last, regardless of camera or lock.
            let aiming = racing
                && (slot != self.primary_slot || !obs.finished)
                && items.view.aim(slot).is_some();
            if aiming || self.item_aims[slot] {
                renderer
                    .map_actor_control(self.view, actor, 0, 6, u32::from(aiming))
                    .map_err(msg)?;
                self.item_aims[slot] = aiming;
            }
        }
        renderer
            .map_story_placements(self.view, &placements)
            .map_err(msg)
    }
    #[cfg(test)]
    pub(crate) fn item_driver_motion(
        &self,
        renderer: &mut BevyRenderer,
        slot: usize,
    ) -> Result<u32, String> {
        let actor = if slot == self.primary_slot {
            self.driver_actor
        } else {
            self.item_rivals
                .iter()
                .find(|r| r.slot == slot)
                .ok_or("Missing item driver")?
                .actor
        };
        Ok(renderer.map_actor_state(self.view, actor, 5).map_err(msg)?[0] as u32)
    }

    #[cfg(test)]
    pub(crate) fn pet_nodes(
        &self,
        renderer: &mut BevyRenderer,
    ) -> Result<Vec<(usize, Vec<f64>)>, String> {
        std::iter::once((self.primary_slot, self.driver_actor))
            .chain(self.item_rivals.iter().map(|r| (r.slot, r.actor)))
            .map(|(slot, actor)| {
                let pose = renderer
                    .map_actor_state(self.view, actor, 13)
                    .map_err(msg)?;
                Ok((slot, pose))
            })
            .collect()
    }

    pub(crate) fn take_pet_cues(&self) -> Result<Vec<u32>, RuntimeError> {
        self.pet
            .as_ref()
            .map_or_else(|| Ok(Vec::new()), super::race_pet::OrdinaryPet::take_cues)
    }

    /// Display one accepted sample without advancing physics in this view.
    pub(crate) fn project_drivers(
        &mut self,
        renderer: &mut BevyRenderer,
        frames: &[crate::RolloutFrame],
        step: u32,
        receipt: Option<&[Option<u8>]>,
        dnf: [bool; 8],
    ) -> Result<(), String> {
        if receipt.is_some_and(|r| r.len() != frames.len()) || frames.len() != self.live_count + 1 {
            return Err("Invalid projected driver count".into());
        }
        self.map_projection(renderer, frames, step, receipt.is_some())?;
        if let Some(ranks) = receipt {
            self.set_receipt(ranks)?;
        }
        let projection = self.projection.get_or_insert_with(Vec::new);
        projection.clear();
        projection.extend_from_slice(frames);
        self.projected_dnf = dnf;
        Ok(())
    }

    fn map_projection(
        &self,
        renderer: &mut BevyRenderer,
        frames: &[crate::RolloutFrame],
        step: u32,
        settled: bool,
    ) -> Result<(), String> {
        renderer
            .map_race_projection(
                self.view,
                frames,
                step,
                self.hud.room.observer.as_ref().map(|o| o.view(settled)),
            )
            .map_err(msg)
    }

    /// Switch the camera on the same sample as the HUD and listener, even
    /// between packets. Never poll the feed or replay its cues a second time.
    pub(crate) fn reproject_observer(
        &self,
        renderer: &mut BevyRenderer,
        step: u32,
    ) -> Result<(), String> {
        if let Some(frames) = &self.projection {
            self.map_projection(renderer, frames, step, self.receipt.is_some())?;
        }
        Ok(())
    }

    pub(crate) fn projected_driver(&self, row: usize) -> Option<&crate::RolloutFrame> {
        self.projection.as_ref()?.get(row)
    }

    pub(crate) fn set_rank_teams(&mut self, teams: [u8; 8]) {
        self.rank_teams = teams;
    }

    pub(crate) fn toggle_rider_names(&mut self) {
        self.hud.toggle_rider_names();
    }

    /// Accept the race owner's grid order. Recordings are outside that order.
    pub(crate) fn set_receipt(&mut self, ranks: &[Option<u8>]) -> Result<(), String> {
        if ranks.len() != self.live_count + 1 || ranks.len() > 8 {
            return Err("Mismatched receipt and starting grid".into());
        }
        let mut slots = [None; 8];
        slots[..ranks.len()].copy_from_slice(ranks);
        self.receipt = Some(slots);
        Ok(())
    }

    pub(crate) fn reset_race_presentation(
        &mut self,
        renderer: &mut BevyRenderer,
    ) -> Result<(), String> {
        renderer.map_command(self.view, 0, 0., 0.).map_err(msg)?;
        self.insets.dispose(renderer);
        if let Some((split, _)) = &mut self.split {
            split.reset();
        }
        self.story_drivers.fill(Default::default());
        self.hud.story_failure_age_ms = None;
        self.reticle.reset();
        self.item_aims.fill(false);
        self.item_screens.reset();
        self.projection = None;
        self.projected_dnf = [false; 8];
        if let Some(podium) = &mut self.podium {
            podium.dispose(renderer);
        }
        self.hud.room = crate::desktop::room::Results {
            native_pages: self.hud.room.native_pages,
            live_names: self.hud.room.live_names,
            native_crossing: self.hud.room.native_crossing,
            observer: self.hud.room.observer.as_ref().map(|_| Default::default()),
            ..Default::default()
        };
        self.rank_teams = [0; 8];
        self.receipt = None;
        self.outlines
            .apply(renderer, self.view, true)
            .map_err(msg)?;
        self.pending_balloons.clear();
        for rider in &mut self.flying_riders {
            rider.hits.clear();
        }
        if !self.story_models.is_empty() {
            self.pending_balloons.push((self.driver_actor, 0));
        }
        for rival in &mut self.item_rivals {
            rival.hidden = false;
            self.pending_balloons.push((rival.actor, 0));
        }
        renderer
            .start_race_decorations(self.view, true)
            .map_err(msg)?;
        for ghost in &mut self.ghost {
            ghost.progress.reset(renderer)?;
        }
        Ok(())
    }

    pub(crate) fn notice_backdrop(&self, size: [u32; 2]) -> Option<u32> {
        (self.size == size).then_some(self.target)
    }

    pub(crate) fn pause_hit(
        &self,
        renderer: &mut BevyRenderer,
        position: [f64; 2],
    ) -> Result<Option<openkart_race_hud::presentation::PauseIntent>, String> {
        if let Some((_, hud)) = &self.split {
            return Ok(hud.hit(self.size, position));
        }
        self.hud.pause_hit(renderer, position)
    }

    pub(crate) fn set_pause_interaction(
        &mut self,
        hover: Option<openkart_race_hud::presentation::PauseIntent>,
        pressed: Option<openkart_race_hud::presentation::PauseIntent>,
        focus: Option<openkart_race_hud::presentation::PauseIntent>,
    ) {
        if let Some((_, hud)) = &mut self.split {
            hud.focus = pressed.or(hover).or(focus);
            return;
        }
        self.hud.set_pause_interaction(hover, pressed, focus);
    }

    pub(crate) fn next_pause_focus(
        &self,
        current: Option<openkart_race_hud::presentation::PauseIntent>,
        direction: i8,
    ) -> Option<openkart_race_hud::presentation::PauseIntent> {
        if self.split.is_some() {
            return openkart_race_hud::presentation::next_pause_focus(
                &crate::desktop::hud::MENU,
                current,
                direction,
            );
        }
        self.hud.next_pause_focus(current, direction)
    }

    pub(crate) fn load(
        renderer: &mut BevyRenderer,
        client: &mut Client<'_>,
        visuals: &VisualAssets,
        boot: &BootstrappedRace,
        video: VideoSettings,
        diagnostics: bool,
        ghost: Option<GhostPlayback>,
        (driver_names, primary_slot, room_mode, observer): (
            &[String],
            usize,
            Option<crate::RaceMode>,
            bool,
        ),
        peers: &[crate::session::feed::PeerVisual],
        story: Option<&crate::story::Mission>,
        field_items: Option<&crate::item_media::ItemMedia>,
        directories: &[String],
    ) -> Result<Self, String> {
        let live_count = driver_names.len().checked_sub(1).ok_or("Missing driver")?;
        if primary_slot > live_count {
            return Err("Invalid primary driver slot".into());
        }
        if diagnostics {
            for asset in [&visuals.track, &visuals.kart, &visuals.character] {
                eprintln!("asset {} SHA-256 {}", asset.path, asset.hash);
            }
        }
        let track_root = parent(&visuals.track.path)?;
        let kart_root = parent(&visuals.kart.path)?;
        let character_root = visuals.character_root.as_str();

        let settings = studio::scene_settings_or_default(&visuals.track.graph);
        let RaceWorldLook {
            camera_far,
            clear_color,
            fog,
        } = RaceWorldLook::from_scene(&settings);

        let kart = ResourceAsset::from_shared_graph(visuals.kart.graph.clone(), visuals.kart.len)
            .map_err(msg)?;
        let character = ResourceAsset::from_shared_graph(
            visuals.character.graph.clone(),
            visuals.character.len,
        )
        .map_err(msg)?;

        let size = renderer.surface_size();
        let mut pending = PendingView::new(renderer, size)?;
        pending.dummy_plane = frame::DummyPlane::load(
            pending.renderer,
            client,
            settings.dummy_plane_texture.as_deref(),
        )?;
        let view = pending.view;
        let renderer = &mut *pending.renderer;
        renderer
            .map_create(view, boot.session, false)
            .map_err(msg)?;
        renderer.map_gpu_skin(view, true).map_err(msg)?;
        renderer.map_world_depth16(view).map_err(msg)?;
        renderer.map_specialize_shaders(view, true).map_err(msg)?;

        if let Some(fog) = fog {
            renderer.map_fog(view, &fog).map_err(msg)?;
        }

        let mut uploader = TextureUploader {
            client,
            renderer,
            view,
            resident: HashMap::new(),
            plate_loaded: false,
            plate: None,
        };
        let (toon, _) = uploader.required(
            &["etc_/toon.png".into(), "etc/toon.png".into()],
            TextureSampler::clamp_linear(),
        )?;
        uploader
            .renderer
            .map_race_toon(view, toon, settings.toon_texture_level.unwrap_or_default())
            .map_err(msg)?;

        let mut missing = BTreeSet::new();
        uploader.skydome(track_root, directories, &mut missing)?;
        let mut track_bindings =
            uploader.scene_bindings(&boot.track_variant, directories, &mut missing)?;
        if uploader.client.is_p2626() {
            let missing_ads = missing
                .iter()
                .filter(|name| {
                    name.rsplit(['/', '\\'])
                        .next()
                        .is_some_and(|stem| stem.starts_with("ad_"))
                })
                .collect::<Vec<_>>();
            if !missing_ads.is_empty() {
                return Err(format!(
                    "P2626 missing authored advertisement textures {missing_ads:?}"
                ));
            }
        }
        let texture_words = track_bindings.len();
        track_bindings.extend([-3.0, f64::from(boot.track_scene)]);
        uploader
            .renderer
            .map_raw_source(
                view,
                &boot.track_variant,
                &CLIENT_TO_WORLD_TRACK,
                &track_bindings,
            )
            .map_err(|err| format!("{}: {err}", visuals.track.path))?;

        for item in &boot.map_items {
            for model in item
                .models
                .iter()
                .map(|(_, model)| model)
                .chain(item.affect.iter().map(|(model, _)| model))
            {
                let result = (|| {
                    let roots = [parent(&model.path)?.to_owned(), "item/common".to_owned()];
                    let mut bindings =
                        uploader.scene_bindings(&model.asset, &roots, &mut missing)?;
                    bindings.extend([-3., f64::from(model.scene)]);
                    uploader
                        .renderer
                        .map_raw_source(view, &model.asset, &CLIENT_TO_WORLD_TRACK, &bindings)
                        .map_err(msg)
                })();
                if let Err(error) = result {
                    eprintln!("map item visual {} degraded: {error}", model.path);
                }
            }
        }

        let mut story_models = Vec::new();
        let item_media = story
            .and_then(|m| m.items.as_ref().map(|i| &i.bank.media))
            .or(field_items);
        if let Some(items) = item_media {
            let reticle = pending.reticle.get_or_insert_default();
            reticle.load(uploader.renderer, uploader.client);
            let item_screens = pending.item_screens.get_or_insert_default();
            item_screens.load(uploader.renderer, uploader.client, boot.session, items);
            let mut paths = std::collections::BTreeMap::new();
            for (key, path) in &items.models {
                // A shared model can have different cloud opacity or coin artwork.
                let alpha = items.texture_alpha(key).map(f32::to_bits);
                paths
                    .entry((path, alpha, items.lucci_amount(key), items.red_water(key)))
                    .or_insert_with(Vec::new)
                    .push(key.clone());
            }
            for ((path, alpha, lucci, red), keys) in paths {
                let result = (|| -> Result<(), String> {
                    let file = uploader
                        .client
                        .find_exact(path)?
                        .ok_or("story visual missing")?;
                    let asset = ResourceAsset::new("track", &file.bytes).map_err(msg)?;
                    let mut roots = vec![parent(path)?.to_owned(), "item/common".to_owned()];
                    if path.contains("Rocket/") {
                        roots.push("item/rocket".to_owned());
                    }
                    if path.starts_with("item/bossPrison/") {
                        roots.push("item/waterFly".to_owned());
                    }
                    let bindings = uploader.item_bindings(
                        &asset,
                        &roots,
                        &mut missing,
                        lucci,
                        red.then_some(&items.water_textures),
                    )?;
                    // All course markers can be present at once. Item
                    // animations need one warm instance per distinct asset.
                    let count = keys
                        .iter()
                        .filter(|key| matches!(key.as_str(), "cube" | "target"))
                        .map(|key| items.instances(key))
                        .sum::<usize>()
                        .max(1);
                    let mut pool = ItemScenes {
                        alpha: alpha.map(f32::from_bits),
                        asset,
                        bindings,
                        keys,
                        scenes: Vec::with_capacity(count),
                    };
                    for _ in 0..count {
                        pool.add(uploader.renderer, view)?;
                    }
                    story_models.push(pool);
                    Ok(())
                })();
                if let Err(e) = result {
                    return Err(format!("item visual {path}: {e}"));
                }
            }
        }
        let mut track_event_plan =
            RaceTrackEventPlan::from_admission(&boot.admitted_events).map_err(msg)?;
        let mut event_templates = Vec::new();
        let mut missing_models = BTreeSet::new();
        let mut missing_textures = BTreeSet::new();
        for path in track_event_plan.paths() {
            let Some(file) = uploader.client.find_exact(path)? else {
                missing_models.insert(path.clone());
                continue;
            };
            let asset = ResourceAsset::new("track", &file.bytes)
                .map_err(|error| format!("{path}: {error}"))?;
            let bindings = uploader.scene_bindings(
                &asset,
                &[TRACK_EVENT_TEXTURE_ROOT.into()],
                &mut missing_textures,
            )?;
            event_templates.push((asset, bindings));
        }
        if !missing_textures.is_empty() {
            return Err(format!(
                "Missing track event template textures {missing_textures:?}"
            ));
        }
        track_event_plan.omit_missing_templates(&missing_models);
        let event_effects = (0..boot.admitted_events.len())
            .map(|index| track_event_plan.has_effect(index))
            .collect();
        let track_event_bank = uploader
            .renderer
            .map_race_event_templates(
                view,
                track_event_plan,
                &event_templates
                    .iter()
                    .map(|(asset, textures)| TrackEventTemplate { asset, textures })
                    .collect::<Vec<_>>(),
            )
            .map_err(msg)?;

        let layers = CharacterLayers::read(
            uploader.client,
            character_root,
            visuals.disable_character_root,
        )?;
        let DriverAppearance {
            textures: [kart_tex, suit_tex, face_tex],
            clips,
            motions,
            options,
            paths,
        } = uploader.driver_appearance(
            kart_root,
            layers,
            visuals.kart_paint,
            visuals.character_paint,
            visuals.plate_path.as_deref(),
            visuals.decal_path.as_deref(),
            visuals.rider_costume.as_ref(),
            visuals.driver_options(&boot.driver_options),
            &boot.vehicle_presentation,
        )?;
        let (kart_path, suit_path, face_path, clip_paths) = paths;
        let linked_actor_assets = uploader.linked_assets(boot.linked_character.as_ref())?;
        let clip_refs: Vec<&ResourceAsset> = clips.iter().collect();
        let linked_clip_refs: Vec<&ResourceAsset> = linked_actor_assets
            .as_ref()
            .map(|assets| assets.clips.iter().collect())
            .unwrap_or_default();
        let linked_actor = linked_actor_assets
            .as_ref()
            .map(|a| a.binding(&linked_clip_refs));
        let shared_kart = uploader.client.shared_kart_folder(
            kart_root,
            boot.vehicle_presentation["addModelFolder"].as_str(),
        )?;
        let effects = vehicle_effects(
            &kart,
            kart_root,
            shared_kart.as_deref(),
            &boot.vehicle_presentation,
            boot.driving_grade,
            boot.single_rear_wheel,
            boot.skid_mark.as_deref(),
        )?;

        if diagnostics {
            eprintln!(
                "capture vehicle equipment skid={:?} exhaust={:?} tail={:?} coating={:?}",
                boot.skid_mark,
                boot.vehicle_presentation["partsBoosterEffect12"].as_str(),
                boot.vehicle_presentation["tailLampColorSource"].as_str(),
                boot.coating,
            );
        }
        let (surfaces, boosters, kart_clips) = uploader.race_vehicle_resources(
            &effects,
            shared_kart.as_deref(),
            &mut missing,
            false,
        )?;
        let driving = DrivingFxPlan::from_model(
            &kart,
            &boot.vehicle_presentation,
            boot.driving_grade,
            boot.road_dust.clone(),
            live_count,
        )?;
        let driving_assets = uploader.load_driving_fx(&driving, &mut missing)?;
        let pets = SeatPets::new(
            &boot.pet,
            &boot.flying_pet,
            boot.driver_options.hide_character,
        );
        let pet = uploader.ordinary_pet(&pets)?;
        // Resolve the pack setting once for the whole view, even when only a peer has a pet.
        let has_flying_pet =
            pets.flying.is_some() || peers.iter().any(|p| SeatPets::peer(p).flying.is_some());
        let show_flying = has_flying_pet && super::race_pet::flying_pet_visible(uploader.client)?;
        let flying = uploader.flying_pet(&pets, show_flying)?;
        let mut player_options = options.clone();
        if let Some(index) = boot.coating {
            let (width, height, rgba) =
                super::cosmetics::read_coating_texture(uploader.client, index)?;
            let mounts = std::array::from_fn(|i| {
                boot.vehicle_presentation["attachments"][i + 8]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned()
            });
            player_options.coating = Some(
                uploader
                    .renderer
                    .map_driver_coating(view, index, [width, height], &rgba, mounts)
                    .map_err(msg)?,
            );
        }
        let opening =
            boot.opening_particle
                .as_ref()
                .map(|path| super::cosmetics::RiderDecoration {
                    balloon_motion: None,
                    slot: openkart_race_engine::DriverDecorationSlot::OpeningParticle,
                    paths: vec![path.to_owned()],
                });
        let launch = super::cosmetics::RiderDecoration {
            balloon_motion: None,
            slot: openkart_race_engine::DriverDecorationSlot::FlyingPetLaunch,
            paths: vec!["flyingPet_/common/firedFx.1s".into()],
        };
        let alive = super::cosmetics::RiderDecoration {
            balloon_motion: None,
            slot: openkart_race_engine::DriverDecorationSlot::FlyingPetAlive,
            paths: vec!["flyingPet_/common/aliveFx.1s".into()],
        };
        let flight_effects = [alive, launch];
        let mut custom = Vec::new();
        for peer in peers {
            let v = &peer.assets;
            let kart =
                ResourceAsset::from_shared_graph(v.kart.graph.clone(), v.kart.len).map_err(msg)?;
            let character =
                ResourceAsset::from_shared_graph(v.character.graph.clone(), v.character.len)
                    .map_err(msg)?;
            let root = parent(&v.kart.path)?;
            let display = &peer.display;
            let options = v.driver_options(&display.options);
            let presentation = &display.presentation;
            let linked = uploader.linked_assets(display.linked.as_ref())?;
            let shared = uploader
                .client
                .shared_kart_folder(root, presentation["addModelFolder"].as_str())?;
            let animation = vehicle_effects(
                &kart,
                root,
                shared.as_deref(),
                presentation,
                display.driving_grade,
                display.single_rear_wheel,
                None,
            )?
            .animation;

            let kart_clips = read_kart_clips(uploader.client, &animation.paths, shared.as_deref())?
                .into_iter()
                .map(|(_, c)| c)
                .collect();
            let layers = CharacterLayers::read(
                uploader.client,
                &v.character_root,
                v.disable_character_root,
            )?;
            let appearance = uploader.driver_appearance(
                root,
                layers,
                v.kart_paint,
                v.character_paint,
                v.plate_path.as_deref(),
                v.decal_path.as_deref(),
                v.rider_costume.as_ref(),
                options,
                presentation,
            )?;
            let pets = SeatPets::peer(peer);
            let pet = uploader.ordinary_pet(&pets)?;
            let flying = uploader.flying_pet(&pets, show_flying)?;
            let decorations = uploader.driver_decorations(
                v.decorations
                    .iter()
                    .chain(flight_effects.iter().filter(|_| flying.is_some())),
                v.kart_paint,
                &mut missing,
            )?;
            custom.push(RoomActor {
                linked,
                animation,
                kart_clips,
                kart,
                character,
                appearance,
                pet,
                flying,
                decorations,
            });
        }
        let decorations = uploader.driver_decorations(
            visuals
                .decorations
                .iter()
                .chain(flight_effects.iter().filter(|_| flying.is_some()))
                .chain(opening.iter()),
            visuals.kart_paint,
            &mut missing,
        )?;
        // In a shared outfit every rider still needs independent
        // follower motion and effect sockets. Opening particles stay local.
        let peer_decorations = &decorations[..decorations.len() - usize::from(opening.is_some())];
        let peer_equipment = (custom.is_empty() && live_count > 0 && room_mode.is_some())
            .then_some((live_count, &options, peer_decorations));
        let peer_clips: Vec<Vec<_>> = custom
            .iter()
            .map(|p| p.linked.iter().flat_map(|a| a.clips.iter()).collect())
            .collect();
        let mount_grid =
            |uploader: &mut TextureUploader<'_, '_>,
             scripted: &[openkart_race_engine::GridOpponent<'_>]| {
                let mounted = uploader
                    .renderer
                    .map_equipped_race_grid(
                        view,
                        &kart,
                        &character,
                        &clip_refs,
                        &motions,
                        [toon, kart_tex, suit_tex, face_tex],
                        &player_options,
                        Some((&effects.animation, &kart_clips)),
                        pet.as_ref().map(OrdinaryPetAssets::models).as_ref(),
                        flying.as_ref().map(FlyingPetAssets::models).as_ref(),
                        linked_actor.as_ref(),
                        &decorations,
                        peer_equipment,
                        &custom
                            .iter()
                            .zip(&peer_clips)
                            .map(|(p, c)| p.binding(toon, c))
                            .collect::<Vec<_>>(),
                        scripted,
                    )
                    .map_err(msg)?;

                uploader
                    .renderer
                    .start_race_decorations(view, false)
                    .map_err(msg)?;
                uploader
                    .renderer
                    .map_race_event_bank(track_event_bank, mounted.2)
                    .map_err(msg)?;

                Ok::<_, String>(mounted)
            };
        let driver_name = &driver_names[primary_slot];
        let mut actor_names = Vec::new();
        let mut actor_colors = Vec::new();
        let mut world_ghost = Vec::new();
        let mut item_rivals = Vec::new();
        let mut driving_mounts;
        let (driver_actor, nodes, driving_root, equipped_peers);
        if live_count > 0 || story.is_some_and(|m| !m.actors.is_empty()) || ghost.is_some() {
            use crate::discovery::{AssetKind, PaintTable};
            let paints = PaintTable::load(uploader.client);
            if let Some(mission) = story.filter(|m| !m.actors.is_empty()) {
                let locales = crate::discovery::region_order(
                    uploader.client.region(),
                    uploader.client.region_override().is_some(),
                );
                let names = crate::discovery::load_item_names(uploader.client, &locales);
                let title = |id: u32| {
                    names
                        .get(&("1".to_owned(), id.to_string()))
                        .map(String::as_str)
                        .filter(|s| !s.is_empty())
                };
                for (i, actor) in mission.actors.iter().enumerate() {
                    let id = actor["equipment"]["character"]
                        .as_u64()
                        .and_then(|v| u32::try_from(v).ok());
                    let name = actor["name"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .or_else(|| id.and_then(title))
                        .or_else(|| id.and_then(|n| paints.actor_name(AssetKind::Character, n)));
                    actor_names.push(
                        name.map(str::to_owned)
                            .unwrap_or_else(|| format!("P{}", i + 2)),
                    );
                }
            }

            let load_driver = |uploader: &mut TextureUploader<'_, '_>,
                               player: &Value,
                               recorded: Option<&super::ghost::RecordMetadata>,
                               story_uniform: Option<u16>,
                               npc: Option<(usize, NpcAppearance)>| {
                let equipment = super::ghost::ReplayEquipment::new(player, recorded, story_uniform);
                let recorded = equipment.recorded;
                let item = |field: &str| equipment.item(field).map(u32::from);
                let kart_name = item("kart")
                    .and_then(|id| paints.actor_name(AssetKind::Kart, id))
                    .or_else(|| {
                        recorded
                            .map(|meta| meta.kart.as_str())
                            .filter(|name| !name.is_empty())
                    });
                let character_name = item("character")
                    .and_then(|id| paints.actor_name(AssetKind::Character, id))
                    .or_else(|| {
                        recorded
                            .map(|meta| meta.character.as_str())
                            .filter(|name| !name.is_empty())
                    });
                let kart_paint = item("kartPaint")
                    .and_then(|id| paints.by_color_id(id))
                    .or_else(|| kart_name.and_then(|name| paints.paint(AssetKind::Kart, name)));
                let character_paint = item("characterColor")
                    .and_then(|id| paints.by_color_id(id))
                    .or_else(|| {
                        character_name.and_then(|name| paints.paint(AssetKind::Character, name))
                    });
                let mut required_layers = false;
                let appearance = (|| {
                    let ghost_kart = kart_name
                        .map(|name| uploader.client.read_kart(name))
                        .transpose()?;
                    let ghost_character = character_name
                        .map(|name| uploader.client.read_character(name))
                        .transpose()?;
                    let ghost_kart_root = ghost_kart
                        .as_ref()
                        .map(|(path, _)| parent(path))
                        .transpose()?
                        .unwrap_or(kart_root);
                    let ghost_character_root = ghost_character
                        .as_ref()
                        .map(|(path, _)| parent(path))
                        .transpose()?
                        .unwrap_or(character_root);
                    let ghost_kart = ghost_kart
                        .as_ref()
                        .map(|(_, bytes)| ResourceAsset::new("model", bytes))
                        .transpose()
                        .map_err(msg)?;
                    let mut driver_options = if ghost_kart.is_some() {
                        super::bootstrap::ghost_driver(
                            uploader.client,
                            ghost_kart_root,
                            boot.modern_layout,
                        )?
                        .0
                    } else {
                        boot.driver_options.clone()
                    };
                    if npc.is_some_and(|(_, npc)| npc.mini) {
                        // The rider mount is local to the seat and outside the animated rig.
                        driver_options.character_scale = f64::from(0.1_f32);
                    }
                    driver_options.disable_character_root = if ghost_character.is_some() {
                        uploader
                            .client
                            .disable_character_root(equipment.character_id())
                    } else {
                        visuals.disable_character_root
                    };
                    // An unreadable directory list or layered rider must not be
                    // mistaken for an unavailable optional outfit or replay skin.
                    let layers = CharacterLayers::read(
                        uploader.client,
                        ghost_character_root,
                        driver_options.disable_character_root,
                    );
                    required_layers = layers
                        .as_ref()
                        .map_or(true, |layers| layers.inherits(ghost_character_root));
                    let layers = layers?;
                    let kart_texture = uploader.prepare_kart_texture(
                        ghost_kart_root,
                        kart_paint.or(visuals.kart_paint),
                        None,
                        None,
                        &Value::Null,
                    )?;
                    let paint = character_paint.or(visuals.character_paint);
                    let base = ghost_character
                        .as_ref()
                        .map(|(_, bytes)| ResourceAsset::new("model", bytes))
                        .transpose()
                        .map_err(msg)?;
                    let mut resolve = |uniform: Option<u16>| {
                        let (costume, replacement) = match uniform {
                            Some(id) => opponent_uniform(
                                uploader.client,
                                id,
                                npc.is_some(),
                                character_name
                                    .zip(ghost_character.as_ref().map(|(path, _)| path.as_str())),
                            )?,
                            None => (None, None),
                        };
                        let rider = uploader.prepare_rider(
                            &layers,
                            paint,
                            costume.as_ref(),
                            driver_options.character_animation_type,
                        )?;
                        Ok::<_, UniformError>((replacement, rider))
                    };
                    let (replacement, rider) = match npc {
                        Some((index, npc)) => resolve_npc_uniform(index, npc, resolve)?,
                        None => resolve(story_uniform.filter(|&id| id != 0))?,
                    };
                    Ok::<_, String>(PreparedDriver {
                        kart: ghost_kart,
                        character: replacement.or(base),
                        kart_texture,
                        rider,
                        layers,
                        paint,
                        options: driver_options,
                    })
                })();
                (appearance, kart_paint, required_layers)
            };
            // Resolve every NPC through the same path before the first actor seals raw sources.
            let (models, decorated) = prepare_story_drivers(story, |index, player, npc| {
                let (driver, paint, _) =
                    load_driver(&mut uploader, player, None, None, Some((index, npc)));
                let driver = driver?.upload(&mut uploader)?;
                let balloon = npc
                    .balloon
                    .map(|id| super::cosmetics::story_balloon(uploader.client, id))
                    .transpose()?;
                let decorations =
                    uploader.driver_decorations(balloon.iter(), paint, &mut missing)?;
                actor_colors.push(paint.map(|p| p.rank));
                Ok((driver, decorations))
            })?;
            let batch = if decorated { &models[..] } else { &[] };
            let scripted = batch
                .iter()
                .map(|(driver, decorations)| {
                    let actor = &driver.actor;
                    let [body, suit, face] = actor.textures;
                    openkart_race_engine::GridOpponent {
                        animation: None,
                        linked: None,
                        kart: driver.kart.as_ref().unwrap_or(&kart),
                        character: driver.character.as_ref().unwrap_or(&character),
                        clips: &actor.clips,
                        motions: &actor.motions,
                        textures: [toon, body, suit, face],
                        options: &actor.options,
                        pets: None,
                        flying: None,
                        decorations,
                    }
                })
                .collect::<Vec<_>>();
            let mut grid;
            (driver_actor, nodes, driving_root, grid) = mount_grid(&mut uploader, &scripted)?;
            let scripted_actors = if decorated {
                std::mem::take(&mut grid)
            } else {
                Vec::new()
            };
            equipped_peers = grid;
            driving_mounts = vec![(driver_actor, driving_root)];
            let mount_driver =
                |uploader: &mut TextureUploader<'_, '_>, driver: &LoadedDriver, opaque: bool| {
                    let LoadedDriver {
                        kart: ghost_kart,
                        character: ghost_character,
                        actor,
                    } = driver;
                    let refs: Vec<_> = actor.clips.iter().collect();
                    let [body, suit, face] = actor.textures;
                    let renderer = &mut *uploader.renderer;
                    let mount = if opaque {
                        BevyRenderer::map_driver_actor
                    } else {
                        BevyRenderer::map_ghost_driver_actor
                    };
                    mount(
                        renderer,
                        view,
                        ghost_kart.as_ref().unwrap_or(&kart),
                        ghost_character.as_ref().unwrap_or(&character),
                        &refs,
                        &actor.motions,
                        [toon, body, suit, face],
                        &actor.options,
                    )
                    .map_err(msg)
                };
            let mut bindings = Vec::new();
            let mut drivers = Vec::with_capacity(live_count);
            // FieldFeed moves the focus to the front, retaining the relative
            // order of all other grid slots. Item targets keep their grid IDs.
            for slot in (0..=live_count).filter(|&slot| slot != primary_slot) {
                let (actor, root) = match equipped_peers.get(drivers.len()) {
                    Some(peer) => (peer.actor, peer.root),
                    // Local split-screen clones the same kart topology. The
                    // placement index belongs to the new actor's skeleton.
                    None => {
                        let (driver, _, _) =
                            load_driver(&mut uploader, &Value::Null, None, None, None);
                        let driver = driver?.upload(&mut uploader)?;
                        (mount_driver(&mut uploader, &driver, true)?, driving_root)
                    }
                };
                driving_mounts.push((actor, root));
                drivers.push(actor);
                item_rivals.push(ItemRival {
                    slot,
                    actor,
                    hidden: false,
                });
            }
            for (i, (driver, _)) in models.iter().enumerate() {
                let actor = if decorated {
                    scripted_actors
                        .get(i)
                        .ok_or("Missing scripted driver")?
                        .actor
                } else {
                    mount_driver(&mut uploader, driver, true)?
                };
                bindings.extend([actor, 0x80000000 | (i as u32 + 1), 0]);
                item_rivals.push(ItemRival {
                    slot: i + 1,
                    actor,
                    hidden: false,
                });
            }
            if let Some(playback) = ghost {
                let metadata = playback.recorded_metadata();
                for (index, (words, player)) in playback.drivers().enumerate() {
                    let recorded = metadata.as_ref().filter(|_| index == 0);
                    let story_uniform = playback.story_opponent_uniform().filter(|_| index == 0);
                    let (appearance, paint, required_layers) =
                        load_driver(&mut uploader, player, recorded, story_uniform, None);
                    let tint = paint.map(|p| p.rank);
                    let ghost_actor =
                        install_ghost(index, appearance, required_layers, |prepared| {
                            if let Some(driver) = prepared {
                                let driver = driver.upload(&mut uploader)?;
                                mount_driver(&mut uploader, &driver, false)
                            } else {
                                uploader
                                    .renderer
                                    .map_ghost_driver_actor(
                                        view,
                                        &kart,
                                        &character,
                                        &clip_refs,
                                        &motions,
                                        [toon, kart_tex, suit_tex, face_tex],
                                        &options,
                                    )
                                    .map_err(msg)
                            }
                        })?;
                    let progress = ReplayProgress::new(
                        uploader.renderer,
                        boot.session,
                        &boot.section_surfaces,
                        words,
                        &playback,
                    )?;
                    bindings.extend([ghost_actor, progress.owner, 2]);
                    let name = super::ghost::player_name(player)
                        .unwrap_or_else(|| format!("Ghost {}", index + 1));
                    world_ghost.push(WorldGhost {
                        progress,
                        name,
                        tint,
                    });
                }
            }
            uploader
                .renderer
                .map_race_participants(view, boot.race, &drivers, &bindings)
                .map_err(msg)?;
        } else {
            (driver_actor, nodes, driving_root, equipped_peers) = mount_grid(&mut uploader, &[])?;
            driving_mounts = vec![(driver_actor, driving_root)];
        }

        uploader.client.release_item_tables();

        effects
            .bind(uploader.renderer, view, &surfaces, &boosters, 0, |object| {
                nodes.get(&object).copied()
            })
            .map_err(msg)?;
        uploader
            .renderer
            .map_local_driving_fx(
                view,
                &kart,
                &driving,
                &driving_assets,
                &driving_mounts,
                |object| nodes.get(&object).copied(),
                boot.charger_ms,
                0,
            )
            .map_err(msg)?;

        let config = race_track_config(track_root, uploader.client.is_p2626(), |path| {
            uploader.client.track_config_bytes(path)
        })?;
        let model = visuals.track.path.rsplit('/').next().unwrap();
        let cameras = RaceCameraPlan::from_track(
            &boot.track_variant,
            model,
            config
                .as_ref()
                .filter(|c| c.camera_source)
                .map(|c| &c.document),
            &boot.section_surfaces,
        )
        .map_err(msg)?;
        let cameras = if observer {
            cameras.with_observer_spot(boot.observer_spot)
        } else {
            cameras
        };
        let ready = uploader
            .client
            .find(READY_CAMERA_PATH)?
            .ok_or_else(|| format!("Missing authored camera {READY_CAMERA_PATH}"))?;
        let ready = ResourceAsset::new("scene", &ready).map_err(msg)?;
        uploader
            .renderer
            .map_authored_race_cameras(
                view,
                &cameras,
                &ready,
                boot.track_scene,
                |object| boot.track_object_nodes.get(&object).copied(),
                Some(camera_far),
                Some(boot.race),
            )
            .map_err(msg)?;
        let environment = RaceEnvironmentPlan::from_track(
            &boot.track_variant,
            model,
            config.as_ref().map(|c| &c.document),
            visuals.track.absence_authoritative,
            &boot.section_surfaces,
        )?;
        let mut environment_textures = Vec::new();
        for image in environment.images() {
            let path = image.path(boot.modern_layout);
            let file = uploader
                .client
                .find_exact(path)?
                .ok_or_else(|| format!("Missing race environment texture {path}"))?;
            uploader
                .client
                .validate_environment_source(image, boot.modern_layout, &file)
                .map_err(|err| format!("{path}: {err}"))?;
            let (layout, pixels) = image
                .decode_for_layout(boot.modern_layout, &file.bytes)
                .map_err(|err| format!("{path}: {err}"))?;
            environment_textures.push(
                uploader
                    .renderer
                    .map_texture(view, &layout, &pixels)
                    .map_err(msg)?,
            );
        }
        uploader
            .renderer
            .map_race_environment(view, &environment, &environment_textures, 0, false)
            .map_err(msg)?;
        if diagnostics {
            eprintln!(
                "race environment {}",
                serde_json::to_string(&environment).map_err(|err| err.to_string())?
            );
        }

        let blur_plan = if video.boost_blur {
            BoostBlurPlan::from_presentation(&boot.vehicle_presentation, boot.normal_booster_ms)?
        } else {
            None
        };
        let has_blur = if let Some(blur) = blur_plan {
            let masks = blur
                .layers
                .iter()
                .map(|layer| {
                    uploader
                        .required(&[layer.path.into()], TextureSampler::clamp_linear())
                        .map(|(slot, _)| slot)
                })
                .collect::<Result<Vec<_>, _>>()?;
            uploader
                .renderer
                .map_blur(view, &masks, &blur.binding(true))
                .map_err(msg)?;
            true
        } else {
            false
        };

        if diagnostics {
            eprintln!(
                "actor textures {kart_path}, {suit_path}, {face_path}, clips {}",
                clip_paths.join(", ")
            );
            eprintln!(
                "scene textures {} uploaded, {} unresolved {:?}",
                uploader.resident.len(),
                missing.len(),
                missing
            );
        }

        let mut kart_items_by_seat = vec![boot.kart_item_id; driver_names.len()];
        for (i, peer) in peers.iter().enumerate() {
            kart_items_by_seat[crate::desktop::room::grid_slot(primary_slot, i + 1)] = peer.kart;
        }
        let mut hud = HudRenderer::load(
            renderer,
            client,
            boot.session,
            track_root,
            boot.modern_layout,
            super::hud::VehicleDashboard {
                observer,
                room_mode,
                primary_slot,
                kart_items_by_seat: &kart_items_by_seat,
                item_mode: item_media.is_some(),
                animal_icon: item_media.and_then(|media| media.animal_icon),
                story,
                has_live_peers: live_count > 0,
                driver_name,
                rank_colors: &std::iter::once(visuals.kart_paint.map(|p| p.rank))
                    .chain(world_ghost.iter().map(|ghost| ghost.tint))
                    .chain(actor_colors)
                    .chain((0..live_count).map(|i| {
                        peers
                            .get(i)
                            .map_or(visuals, |p| &p.assets)
                            .kart_paint
                            .map(|p| p.rank)
                    }))
                    .collect::<Vec<_>>(),
                opening_tunes: &boot.opening_tunes,
                path: boot.tachometer.as_deref(),
                nine_faces: boot.dashboard_faces,
                manual_dual_boost: boot.manual_dual_boost,
                item_slot: boot.vehicle_presentation["itemSlotName"]
                    .as_str()
                    .unwrap_or_default(),
                boost_gauge: boot.vehicle_presentation["boostGaugeName"]
                    .as_str()
                    .unwrap_or_default(),
            },
            boot.minimap
                .filter(|_| !story.is_some_and(|m| m.hide_minimap)),
            player_minimap_tint(visuals.kart_paint),
            diagnostics,
            &world_ghost
                .iter()
                .map(|ghost| ghost.name.clone())
                .chain(actor_names)
                .chain(
                    driver_names
                        .iter()
                        .enumerate()
                        .filter_map(|(slot, name)| (slot != primary_slot).then(|| name.clone())),
                )
                .collect::<Vec<_>>(),
        )?;
        hud.set_ghost_markers(
            world_ghost
                .iter()
                .map(|ghost| (ghost.progress.owner, ghost.tint))
                .collect(),
        );
        if hud.has_classic_rider() {
            match renderer.create_classic_rider_portrait(
                boot.session,
                view,
                &character,
                &clip_refs,
                &motions,
                [toon, suit_tex, face_tex],
                &options,
            ) {
                Ok(portrait) => hud.bind_classic_rider(portrait),
                Err(err) => {
                    hud.dispose(renderer);
                    return Err(msg(err));
                }
            }
        }

        let mut flying_riders = Vec::new();
        let mut bind_flying = |actor, slot, equipped| {
            if equipped {
                flying_riders.push(FlyingRider {
                    actor,
                    slot,
                    hits: Vec::new(),
                });
            }
        };
        bind_flying(driver_actor, primary_slot, flying.is_some());
        for (i, rider) in item_rivals.iter().take(equipped_peers.len()).enumerate() {
            // Shared outfits reuse the primary models, never its hit history.
            let equipped = custom
                .get(i)
                .map_or(flying.is_some(), |v| v.flying.is_some());
            bind_flying(rider.actor, rider.slot, equipped);
        }
        let peer_pets = custom
            .iter_mut()
            .filter_map(|v| v.pet.take().map(|p| p.presentation))
            .collect::<Vec<_>>();
        hud.room.observer = observer.then(Default::default);
        let podium = if hud.room.native_pages || hud.room.live_names {
            // The race scene handle is specific to that view. The result view
            // uses the same immutable graph and bindings with its own clock.
            track_bindings.truncate(texture_words);
            let mut riders = vec![podium::Rider {
                linked: linked_actor_assets,
                kart,
                character,
                clips,
                motions,
                textures: [toon, kart_tex, suit_tex, face_tex],
                options,
            }];
            riders.extend(custom.into_iter().map(|peer| {
                let DriverAppearance {
                    textures: [body, suit, face],
                    clips,
                    motions,
                    options,
                    ..
                } = peer.appearance;
                podium::Rider {
                    linked: peer.linked,
                    kart: peer.kart,
                    character: peer.character,
                    clips,
                    motions,
                    textures: [toon, body, suit, face],
                    options,
                }
            }));
            Some(podium::Podium {
                track: boot.track_variant.retain().map_err(msg)?,
                bindings: track_bindings,
                track_root: track_root.into(),
                directories: directories.to_vec(),
                grid: boot.podium_grid,
                riders,
                kart_items_by_seat,
                focus: primary_slot,
                team: matches!(
                    room_mode,
                    Some(crate::RaceMode::SpeedTeam | crate::RaceMode::ItemTeam)
                ),
                view: None,
                inputs: Vec::new(),
            })
        } else {
            None
        };
        let mut pet = pet.map(|pet| pet.presentation);
        if let Some(pet) = &mut pet {
            for ground in equipped_peers.into_iter().filter_map(|v| v.ground) {
                pet.add_peer(ground).map_err(msg)?;
            }
        }
        let split = if live_count == 1 && room_mode.is_none() && story.is_none() {
            let mut hud =
                crate::desktop::hud::Hud::from_lines(boot.grid_lines.clone()).map_err(msg)?;
            let result = hud.upload(renderer, None, &mut || Ok(())).and_then(|()| {
                frame::SplitScreen::new(renderer, boot.session, size, &mut || Ok(()))
            });
            match result {
                Ok(split) => Some((split, hud)),
                Err(e) => {
                    hud.dispose(renderer);
                    return Err(msg(e));
                }
            }
        } else {
            None
        };
        let dummy_plane = pending.dummy_plane;
        let (target, reticle, item_screens) = pending.commit_race();
        Ok(Self {
            dummy_plane,
            podium,
            split,
            #[cfg(any(test, feature = "capture-fixtures"))]
            offscreen: false,
            session: boot.session,
            race: boot.race,
            view,
            story_models,
            item_rivals,
            item_aims: Default::default(),
            outlines: Default::default(),
            pending_balloons: Vec::new(),
            driver_actor,
            target,
            size,
            clear_color,
            video,
            crt_overlay: None,
            has_blur,
            rain_sound: environment.rain,
            rain_volume: environment.rain_volume,
            rain_on_start: environment.rain_on_start,
            event_effects,
            diagnostics,
            frame_evidence: None,
            live_count,
            story_drivers: story.map(|m| m.hud_drivers.clone()).unwrap_or_default(),
            primary_slot,
            scanned: vec![],
            insets: Default::default(),
            reticle,
            item_screens,
            projection: None,
            projected_dnf: [false; 8],
            rank_teams: [0; 8],
            receipt: None,
            ghost: world_ghost,
            has_opening_particle: opening.is_some(),
            pet,
            peer_pets,
            flying_riders,
            hud,
        })
    }

    pub(crate) fn resize(
        &mut self,
        renderer: &mut BevyRenderer,
        size: [u32; 2],
    ) -> Result<(), RuntimeError> {
        if size == self.size || size.contains(&0) {
            return Ok(());
        }
        renderer.resize(size[0], size[1])?;
        let next = renderer.port_image(size[0], size[1], &[1001, 1001, 1006, 1006], &[], true)?;
        let _ = renderer.port_remove(2, self.target);
        if let Some(overlay) = self.crt_overlay.take() {
            let _ = renderer.port_remove(2, overlay);
        }
        self.insets.resize(renderer);
        self.target = next;
        self.size = size;
        Ok(())
    }

    pub(crate) fn draw(
        &mut self,
        renderer: &mut BevyRenderer,
        client: &mut Client<'_>,
        obs: &FrameObservation,
        render_remainder_ms: f64,
        total_laps: u32,
        metrics: ViewportMetrics,
        (new_record, best_ms): (bool, Option<u32>),
    ) -> Result<Option<openkart_race_hud::finish::FinishFrame>, RuntimeError> {
        #[cfg(feature = "perf-timing")]
        let _timing = crate::perf_timing::Span::start("draw");
        let result = self.draw_frame(
            renderer,
            client,
            obs,
            render_remainder_ms,
            total_laps,
            metrics,
            (new_record, best_ms),
        );
        if result.is_err() {
            self.hud.abort_frame(renderer);
        }
        result
    }

    pub(crate) fn frame_capabilities(&self) -> FrameCapabilities {
        let packed = self.split.is_none() && self.hud.frame_white_image().is_some();
        FrameCapabilities {
            boost_blur: self.has_blur && self.split.is_none(),
            race_hud: packed,
            action_windows: packed,
            packed_pause_menu: self.split.is_none() && self.hud.has_pause_menu(),
            warp_bars: packed,
            finish_bars: packed,
            native_ui: self.split.is_some() || packed,
            ..Default::default()
        }
    }

    fn draw_frame(
        &mut self,
        renderer: &mut BevyRenderer,
        client: &mut Client<'_>,
        obs: &FrameObservation,
        render_remainder_ms: f64,
        total_laps: u32,
        metrics: ViewportMetrics,
        (new_record, best_ms): (bool, Option<u32>),
    ) -> Result<Option<openkart_race_hud::finish::FinishFrame>, RuntimeError> {
        let white_image = self
            .hud
            .frame_white_image()
            .filter(|_| self.split.is_none());
        let surface = frame::RaceSurface {
            dummy_plane: self.dummy_plane,
            crt: frame::crt(renderer, self.video, self.size, &mut self.crt_overlay)?,
            session: self.session,
            race: self.race,
            view: self.view,
            target: self.target,
            size: self.size,
            video: self.video,
            clear_color: self.clear_color,
            #[cfg(not(any(test, feature = "capture-fixtures")))]
            flags: 0,
            #[cfg(any(test, feature = "capture-fixtures"))]
            flags: if self.offscreen { 4 } else { 0 },
        };
        let mut frame = surface.plan(
            renderer,
            obs,
            self.frame_capabilities(),
            self.hud.story_failure_age_ms,
            self.projection.is_none().then_some((new_record, best_ms)),
        )?;
        let pet_clock = frame.pet_clock(obs.revision.generation, obs.countdown_step);
        for pet in self.pet.iter_mut().chain(&mut self.peer_pets) {
            pet.prepare(pet_clock)?;
        }
        for rider in &self.flying_riders {
            renderer.update_driver_flying_pet(
                self.view,
                rider.actor,
                pet_clock,
                frame.world_time_ms(0.) as u32,
                &rider.hits,
            )?;
        }
        if self.has_opening_particle {
            renderer.update_opening_particles(
                self.view,
                obs.revision.generation,
                obs.time_ms as u32,
                obs.countdown_start_ms
                    .is_some_and(|start| obs.time_ms >= start + 2000.),
            )?;
        }
        // Animation follows the displayed pose. HUD timing and settlement stay authoritative.
        let time_ms =
            if let Some((_, time)) = self.projection.as_ref().and_then(|f| f.first()?.pose_clock) {
                frame.world_time_ms(0.) + (time - obs.time_ms)
            } else {
                frame.world_time_ms(render_remainder_ms)
            };
        // Advance only presentation after the last authoritative frame.
        let time_ms = time_ms + self.hud.room.age_ms;
        self.outlines.apply(
            renderer,
            self.view,
            (obs.finished && self.projection.is_none()) || self.receipt.is_some(),
        )?;
        // Balloon rebirth uses the actor's displayed animation clock too.
        for (actor, state) in self.pending_balloons.drain(..) {
            renderer.map_balloon_item(self.view, actor, state, time_ms)?;
        }
        let outline_aa = frame::RaceSurface::outline_aa(&frame);
        let mut progress = super::hud::ParticipantProgress::new(
            self.primary_slot,
            self.ghost.len() + self.live_count,
        );
        progress.scanned.clone_from(&self.scanned);
        progress.slot_lock = self.item_screens.slot_lock;
        progress.dnf = self.projected_dnf;
        progress.teams = self.rank_teams;
        let local;
        let drivers: &[crate::RolloutFrame] = if self.live_count == 0 {
            &[]
        } else if let Some(projected) = &self.projection {
            projected
        } else {
            local = renderer.race_driver_frames(self.session, self.race)?;
            &local
        };
        let peers = drivers.get(1..).unwrap_or_default();
        let elapsed_ms = replay_elapsed_ms(obs.elapsed_ms, peers);
        for ghost in &mut self.ghost {
            ghost
                .progress
                .sample(renderer, elapsed_ms, total_laps, &mut progress)?;
        }
        for &driver in &self.story_drivers {
            progress.story_driver(driver);
        }
        let observer = self.hud.room.observer.is_some();
        // Item rivals and peer frames both retain grid order without the focus.
        progress.drivers(drivers, |index| {
            let hidden = self.item_rivals.get(index).is_some_and(|r| r.hidden);
            // Observers have the field map even when the model is concealed.
            hidden && !observer
        });
        if let Some(slot) = self.hud.room.observed_seat() {
            progress.observe(slot, drivers);
        }
        if let (Some((split, hud)), [_, peer]) = (&mut self.split, drivers) {
            use crate::desktop::hud::Standing;
            let standing = self
                .receipt
                .map_or(Standing::Pending, |r| Standing::Local(r[..2].to_vec()));
            split.draw_pair(
                renderer, &surface, &frame, obs, peer, time_ms, 4096., hud, total_laps, &standing,
                drivers,
            )?;
            return Ok(frame.hud.finish);
        }
        progress.receipt = self.receipt;
        if self.hud.room.native_pages && self.hud.room.page().is_some() {
            let mounted = match &mut self.podium {
                Some(podium) => podium.prepare(renderer, client, &surface, &mut self.hud.room)?,
                None => None,
            };
            let view = if let Some(view) = mounted {
                view
            } else {
                // A failed mount already released its partial view. Keep the
                // race camera behind both pages without retrying each frame.
                self.podium = None;
                surface.prepare(renderer, &frame, obs, time_ms, 0., false)?;
                surface.view
            };
            // Only the result stage and the existing NativeUI tree are
            // visible here. Race bars, mirrors and item effects stay behind.
            frame.passes.retain(|p| {
                matches!(
                    p,
                    FramePass::Clear
                        | FramePass::World { .. }
                        | FramePass::Antialiasing { .. }
                        | FramePass::ClearHudDepth
                        | FramePass::NativeUi { .. }
                        | FramePass::Present
                )
            });
            let stage = frame::RaceSurface {
                view,
                dummy_plane: None,
                ..surface
            };
            stage.submit(
                renderer,
                &frame,
                time_ms,
                white_image,
                |renderer, pass, commands, floats, _, semantics| {
                    if matches!(pass, FramePass::NativeUi { .. }) {
                        self.hud.prepare(
                            renderer,
                            client,
                            obs,
                            &frame,
                            ActionWindows::Hidden,
                            time_ms,
                            metrics,
                            total_laps,
                            &progress,
                        )?;
                        self.hud.emit_tree(self.target, commands, floats, semantics);
                    }
                    Ok(())
                },
            )?;
            return Ok(frame.hud.finish);
        }
        let live_names = self.hud.room.live_names
            && self.podium.is_some()
            && self.projection.is_some()
            && self.receipt.is_none();
        let aim = surface
            .prepare(
                renderer,
                &frame,
                obs,
                time_ms,
                0.,
                self.reticle.active() || live_names,
            )?
            .map_or_else(Default::default, |camera| {
                if let Some(podium) = self.podium.as_ref().filter(|_| live_names) {
                    for (row, driver) in drivers.iter().enumerate() {
                        let hidden = if row == 0 {
                            driver.rider.is_some_and(|r| !r.visible)
                        } else {
                            self.item_rivals[row - 1].hidden
                        };
                        if let Some(slot) = progress.live_name_slot(row, hidden, observer) {
                            progress.rider_name_positions[slot] = podium::live_label(
                                &camera,
                                driver.position,
                                podium.rider(row).linked.is_some(),
                            );
                        }
                    }
                }
                self.reticle
                    .project(obs, camera, self.size, metrics.scale_factor)
            });
        let drivers = self.inset_drivers(obs, peers);
        self.prepare_insets(
            renderer,
            client,
            obs,
            drivers,
            frame.hud.screen_visible && !frame.hud.pause_menu_visible && !frame.hud.timing.paused,
            time_ms,
        )?;
        let mut hud_prepared = false;
        let commands = surface.submit(
            renderer,
            &frame,
            time_ms,
            white_image,
            |renderer, pass, commands, floats, bytes, semantics| {
                match pass {
                    FramePass::Hud { actions, .. } => {
                        if frame.hud.screen_visible
                            && !frame.hud.pause_menu_visible
                            && !frame.hud.timing.paused
                            && !obs.finished
                            && self.receipt.is_none()
                        {
                            self.item_screens.emit(
                                renderer,
                                self.target,
                                self.size,
                                commands,
                                bytes,
                            )?;
                        }
                        self.hud.prepare(
                            renderer, client, obs, &frame, actions, time_ms, metrics, total_laps,
                            &progress,
                        )?;
                        self.hud.prepare_classic_rider(
                            renderer,
                            (self.view, self.driver_actor),
                            obs.revision.generation,
                            time_ms,
                            frame.hud,
                            outline_aa,
                        )?;
                        self.hud
                            .emit_overlays(self.target, &frame.hud_layers, commands)?;
                        hud_prepared = true;
                    }
                    FramePass::NativeUi { .. } => {
                        if !hud_prepared {
                            self.hud.prepare(
                                renderer,
                                client,
                                obs,
                                &frame,
                                ActionWindows::Hidden,
                                time_ms,
                                metrics,
                                total_laps,
                                &progress,
                            )?;
                        }
                        // The rear-view panel animates up across the last
                        // roster rows. Keep HUD text readable throughout.
                        self.insets.emit(commands, self.size);
                        self.hud.emit_tree(self.target, commands, floats, semantics);
                        if frame.hud.screen_visible
                            && !frame.hud.pause_menu_visible
                            && !frame.hud.timing.paused
                            && !obs.finished
                            && self.receipt.is_none()
                        {
                            self.item_screens
                                .emit_pickup(&self.hud, self.target, commands, bytes);
                            self.item_screens.emit_opening(
                                renderer,
                                &self.hud,
                                self.target,
                                obs.slot_count,
                                commands,
                                floats,
                                semantics,
                            )?;
                        }
                        for sprite in aim.iter().flatten() {
                            sprite.append(self.target, commands, bytes);
                        }
                        self.hud.emit_room_overlay(
                            renderer,
                            self.target,
                            self.size,
                            commands,
                            bytes,
                        )?;
                    }
                    FramePass::Present => {}
                    _ => return Err("Normal-race pass has no desktop encoder".into()),
                }
                Ok(())
            },
        )?;
        if self.diagnostics {
            // Validate the actual target for each sampled racing frame, even
            // when the fixture only saves the final frame as a PNG.
            #[cfg(feature = "capture-fixtures")]
            if self.offscreen && obs.phase == 2 {
                let (size, pixels) = renderer.read_presented_rgba(self.target)?;
                if size != self.size || pixels.chunks_exact(4).all(|p| p[..3] == pixels[..3]) {
                    return Err("Invalid or uniform offscreen race frame".into());
                }
            }
            self.frame_evidence = Some(serde_json::json!({
                "plan": frame,
                "worldTimeMs": time_ms,
                "insetWorldPasses":self.insets.passes,
                "insets":self.insets.evidence(),
                "incomingRocket":aim[0].is_some(),
                "pauseControls": if frame.hud.pause_menu_visible { self.hud.pause_geometry(renderer)? } else { serde_json::Value::Null },
                "view": self.view,
                "target": self.target,
                "classicRider": self.hud.classic_rider_evidence(renderer)?,
                "portRows": commands.chunks_exact(40).map(|row| &row[..4]).collect::<Vec<_>>(),
            }));
        }
        Ok(frame.hud.finish)
    }

    #[cfg(feature = "capture-fixtures")]
    pub(crate) fn rider_motion(&self, renderer: &mut BevyRenderer) -> Result<(u32, u32), String> {
        if self.diagnostics {
            let poses = renderer
                .map_actor_state(self.view, self.driver_actor, 13)
                .map_err(msg)?;
            if !poses.is_empty() {
                eprintln!("pet poses {poses:?}");
            }
        }
        if self.hud.story_failure_age_ms.is_some() {
            for rival in &self.item_rivals {
                let state = renderer
                    .map_actor_state(self.view, rival.actor, 5)
                    .map_err(msg)?;
                if let [motion, _, face, ..] = state.as_slice() {
                    eprintln!(
                        "capture opponent slot={} motion={motion} face={face}",
                        rival.slot
                    );
                }
            }
        }
        let state = renderer
            .map_actor_state(self.view, self.driver_actor, 5)
            .map_err(msg)?;
        let [motion, _, face, ..] = state.as_slice() else {
            return Err("Expected a rider motion snapshot".into());
        };
        Ok((*motion as u32, *face as u32))
    }

    /// Diagnostic fingerprint of the retained bone pose, skin palettes and
    /// controller states already published for the local rider.
    pub(crate) fn course_audio_plan(
        &self,
        admitted: &[serde_json::Value],
        placements: &[serde_json::Value],
    ) -> Result<
        (
            u32,
            openkart_race_engine::race_course_audio::RaceCourseAudioPlan,
        ),
        String,
    > {
        let plan =
            openkart_race_engine::race_course_audio::RaceCourseAudioPlan::from_admission_with_effects(
                admitted,
                self.rain_sound,
                |index| self.event_effects[index],
            )
            .and_then(|plan| plan.with_placements(placements, self.rain_volume, self.rain_on_start))
            .map_err(msg)?;
        Ok((self.view, plan))
    }

    pub(crate) fn race_vehicle_evidence(&self, renderer: &BevyRenderer) -> Result<String, String> {
        let raw = renderer.race_vehicle_evidence(self.view).map_err(msg)?;
        let Some(frame) = &self.frame_evidence else {
            return Ok(raw);
        };
        let mut evidence: serde_json::Value =
            serde_json::from_str(&raw).map_err(|err| err.to_string())?;
        evidence["framePresentation"] = frame.clone();
        if let Some(rows) = evidence["items"].as_array_mut() {
            for row in rows {
                if let Some(key) = self.story_models.iter().find_map(|pool| {
                    pool.scenes
                        .iter()
                        .find(|(scene, _)| row["scene"] == *scene)
                        .map(|(_, idx)| &pool.keys[*idx])
                }) {
                    row["item"] = serde_json::json!(key);
                }
            }
        }
        Ok(evidence.to_string())
    }

    pub(crate) fn save_png(
        &self,
        renderer: &mut BevyRenderer,
        path: &Path,
    ) -> Result<(), RuntimeError> {
        renderer.save_presented_png(self.target, path)
    }

    pub(crate) fn dispose(&mut self, renderer: &mut BevyRenderer) {
        if let Some((split, mut hud)) = self.split.take() {
            split.dispose(renderer);
            hud.dispose(renderer);
        }
        for ghost in self.ghost.drain(..) {
            ghost.progress.dispose(renderer);
        }
        let white_image = self.hud.frame_white_image();
        let tree = self.hud.tree_id();
        let pet_count = |renderer: &mut BevyRenderer| {
            renderer.ecs_store_stats().ok().and_then(|stats| {
                serde_json::from_str::<serde_json::Value>(&stats).ok()?["pets"].as_u64()
            })
        };
        let pets_before = self.diagnostics.then(|| pet_count(renderer)).flatten();
        self.pet.take();
        self.peer_pets.clear();
        let portrait = self.hud.classic_rider_view();
        if let Some(podium) = &mut self.podium {
            podium.dispose(renderer);
        }
        self.hud.dispose(renderer);
        self.insets.dispose(renderer);
        self.reticle.dispose(renderer);
        self.item_screens.dispose(renderer);
        let owners = self
            .diagnostics
            .then(|| renderer.view_owned_race_resources(self.view));
        let _ = renderer.remove_view(self.view);
        let _ = renderer.port_remove(2, self.target);
        let plane = self.dummy_plane.take().map(|plane| plane.image());
        if let Some(image) = plane {
            let _ = renderer.port_remove(2, image);
        }
        let crt_overlay = self.crt_overlay.take();
        if let Some(image) = crt_overlay {
            let _ = renderer.port_remove(2, image);
        }
        if let Some(before) = pets_before.filter(|&count| count > 0) {
            eprintln!(
                "capture resident pet release before={before} after={:?}",
                pet_count(renderer)
            );
        }
        if let Some(Ok((scenes, effects))) = owners {
            if let Some(view) = portrait {
                let verified = renderer
                    .view_release_verified(view, &[], &[])
                    .unwrap_or(false);
                eprintln!("capture classic rider release view={view} verified={verified}");
            }
            let released = renderer
                .view_release_verified(self.view, &scenes, &effects)
                .unwrap_or(false);
            eprintln!(
                "capture race vehicle release owners={} verified={released}",
                scenes.len()
            );
            let mut images = vec![self.target, white_image.unwrap_or(self.target)];
            images.extend(plane);
            if let Some(image) = crt_overlay {
                images.push(image);
            }
            let images_released = renderer.port_images_released(&images).unwrap_or(false);
            eprintln!(
                "capture normal race frame release view={} images={images:?} verified={}",
                self.view,
                released && images_released
            );
            if let Some(tree) = tree {
                eprintln!(
                    "capture pause HUD tree={tree} released={}",
                    renderer.ui_tree_geometry(tree).is_err()
                );
            }
        }
    }
}

struct TextureUploader<'a, 'b> {
    client: &'a mut Client<'b>,
    renderer: &'a mut BevyRenderer,
    view: u32,
    resident: HashMap<(String, TextureSampler), u32>,
    plate_loaded: bool,
    plate: Option<([u32; 2], Vec<u8>)>,
}

impl TextureUploader<'_, '_> {
    fn ordinary_pet(&mut self, pets: &SeatPets<'_>) -> Result<Option<OrdinaryPetAssets>, String> {
        pets.ordinary
            .map(|pet| {
                OrdinaryPetAssets::prepare(self.client, pet, &mut |layout, pixels| {
                    self.renderer
                        .map_texture(self.view, layout, pixels)
                        .map_err(msg)
                })
            })
            .transpose()
    }

    fn flying_pet(
        &mut self,
        pets: &SeatPets<'_>,
        show: bool,
    ) -> Result<Option<FlyingPetAssets>, String> {
        pets.flying
            .filter(|_| show)
            .map(|pet| {
                FlyingPetAssets::prepare(self.client, pet, &mut |layout, pixels| {
                    self.renderer
                        .map_texture(self.view, layout, pixels)
                        .map_err(msg)
                })
            })
            .transpose()
    }

    fn load_driving_fx(
        &mut self,
        plan: &DrivingFxPlan,
        missing: &mut BTreeSet<String>,
    ) -> Result<DrivingFxAssets, String> {
        let mut assets = DrivingFxAssets::default();
        let mut spark = None;
        let mut cloud = None;
        for texture in &plan.textures {
            let Some(slot) = self.driving_texture(texture, missing)? else {
                continue;
            };
            let count = if texture.effect == SurfaceEffect::TailLamp {
                plan.tail_nodes.len()
            } else {
                1
            };
            let mut draws = self
                .renderer
                .map_race_vehicle_surfaces(self.view, &vec![(texture.effect, slot); count])
                .map_err(msg)?;
            match texture.effect {
                SurfaceEffect::ZetAir => assets.wind = draws.pop(),
                SurfaceEffect::Exhaust => assets.exhaust = draws.pop(),
                SurfaceEffect::CrashSpark => spark = draws.pop(),
                SurfaceEffect::CrashCloud => cloud = draws.pop(),
                SurfaceEffect::TailLamp => assets.tails = draws,
                _ => return Err("Unexpected vehicle effect texture".into()),
            }
        }
        assets.collision = spark.zip(cloud).map(|(spark, cloud)| [spark, cloud]);
        if let Some(path) = &plan.lamp_xml {
            if let Some(bytes) = self.client.find(path)? {
                for lamp in plan.lamp_textures(&bytes).map_err(msg)? {
                    if let Some(slot) = self.driving_texture(&lamp.texture, missing)? {
                        let draw = self
                            .renderer
                            .map_race_vehicle_surfaces(self.view, &[(lamp.texture.effect, slot)])
                            .map_err(msg)?[0];
                        assets.lamps.push((lamp, draw));
                    }
                }
            } else {
                missing.insert(path.clone());
            }
        }
        for request in &plan.scenes {
            if !assets.wants_scene(request.kind) {
                continue;
            }
            let Some(bytes) = self.client.find(&request.path)? else {
                missing.insert(request.path.clone());
                continue;
            };
            let asset = ResourceAsset::new("scene", &bytes)
                .map_err(|err| format!("{}: {err}", request.path))?;
            let textures = self.scene_bindings(&asset, &request.texture_directories(), missing)?;
            // Share the parsed model and uploaded textures, but give each
            // driver a separate mutable scene before installing the actors.
            for _ in 0..request.instances {
                let scene = self
                    .renderer
                    .map_driving_scene(self.view, request, &asset, &textures)
                    .map_err(|err| format!("{}: {err}", request.path))?;
                assets.scenes.push(scene);
            }
        }
        Ok(assets)
    }

    fn driving_texture(
        &mut self,
        texture: &SurfaceTexture,
        missing: &mut BTreeSet<String>,
    ) -> Result<Option<u32>, String> {
        let Some((path, bytes)) = self.client.find_first(&texture.paths)? else {
            missing.extend(texture.paths.iter().cloned());
            return Ok(None);
        };
        let (layout, rgba) = texture
            .decode(&bytes)
            .map_err(|err| format!("{path}: {err}"))?;
        self.renderer
            .map_texture(self.view, &layout, &rgba)
            .map(Some)
            .map_err(msg)
    }

    fn driver_decorations<'a>(
        &mut self,
        decorations: impl Iterator<Item = &'a super::cosmetics::RiderDecoration>,
        paint: Option<ActorPaint>,
        missing: &mut BTreeSet<String>,
    ) -> Result<Vec<DriverDecoration>, String> {
        decorations
            .map(|decoration| {
                let scenes = decoration
                    .paths
                    .iter()
                    .map(|path| {
                        let bytes = self
                            .client
                            .find(path)?
                            .ok_or_else(|| format!("missing decoration {path}"))?;
                        let mut asset = ResourceAsset::new("scene", &bytes).map_err(msg)?;
                        if decoration.slot == openkart_race_engine::DriverDecorationSlot::Aura {
                            let manifest: serde_json::Value =
                                serde_json::from_str(&asset.scene_requirements().map_err(msg)?)
                                    .map_err(|error| error.to_string())?;
                            let root = manifest["rootObject"]
                                .as_u64()
                                .ok_or("authored aura has no root")?;
                            asset = asset.scene_variant(&serde_json::json!({
                                "roots": [root], "auraDepth": true,
                                "invisible": [], "matrixOnly": [], "alpha": [], "z": [], "poses": [],
                            }).to_string()).map_err(msg)?;
                        }
                        let textures = self.scene_bindings(
                            &asset,
                            &[parent(path)?.to_owned()],
                            missing,
                        )?;
                        Ok(DriverDecorationScene { asset, textures })
                    })
                    .collect::<Result<Vec<_>, String>>()?;
                let wire_color = paint.map_or(0xff1379db, |paint| paint.primary);
                Ok(DriverDecoration {
                    balloon_motion: decoration.balloon_motion,
                    slot: decoration.slot,
                    scenes,
                    wire_color,
                })
            })
            .collect()
    }

    fn race_vehicle_resources(
        &mut self,
        plan: &RaceVehiclePlan,
        shared_kart: Option<&str>,
        missing: &mut BTreeSet<String>,
        replay: bool,
    ) -> Result<(Vec<EffectDraw>, Vec<BoosterSource>, Vec<ResourceAsset>), String> {
        let mut textures = Vec::new();
        for texture in plan.surfaces() {
            let (_, layout, rgba) = read_vehicle_texture(self.client, texture)?;
            let slot = self
                .renderer
                .map_texture(self.view, &layout, &rgba)
                .map_err(msg)?;
            textures.push((texture.effect, slot));
        }
        let surfaces = self
            .renderer
            .map_race_vehicle_surfaces(self.view, &textures)
            .map_err(msg)?;
        let mut boosters = Vec::new();
        let mut scenes = HashMap::new();
        for request in plan
            .boosters
            .iter()
            .filter(|_| replay || plan.drift.is_some())
        {
            for path in &request.paths {
                if !scenes.contains_key(path) {
                    let loaded = if let Some(bytes) = self.client.find(path)? {
                        let asset = ResourceAsset::new("scene", &bytes).map_err(msg)?;
                        let variant = request
                            .scene_variant(&asset)
                            .map_err(|err| format!("{path}: {err}"))?;
                        let bindings = self.scene_bindings(
                            &variant,
                            &request.texture_directories(path),
                            missing,
                        )?;
                        Some((variant, bindings))
                    } else {
                        None
                    };
                    scenes.insert(path.clone(), loaded);
                }
                if let Some((asset, bindings)) = &scenes[path] {
                    let source = self
                        .renderer
                        .map_race_vehicle_booster(self.view, request, path, asset, bindings)
                        .map_err(|err| format!("{path}: {err}"))?;
                    boosters.push(source);
                    break;
                }
            }
        }
        let clips = read_kart_clips(self.client, &plan.animation.paths, shared_kart)?
            .into_iter()
            .map(|(_, clip)| clip)
            .collect();
        Ok((surfaces, boosters, clips))
    }

    fn upload_rgba(
        &mut self,
        size: [u32; 2],
        rgba: &[u8],
        sampler: TextureSampler,
    ) -> Result<u32, String> {
        let layout = pack_rgba_texture(size, rgba, sampler);
        self.renderer
            .map_texture(self.view, &layout, rgba)
            .map_err(msg)
    }

    fn scene_bindings(
        &mut self,
        asset: &ResourceAsset,
        directories: &[String],
        missing: &mut BTreeSet<String>,
    ) -> Result<Vec<f64>, String> {
        self.item_bindings(asset, directories, missing, None, None)
    }

    fn item_bindings(
        &mut self,
        asset: &ResourceAsset,
        directories: &[String],
        missing: &mut BTreeSet<String>,
        lucci: Option<u16>,
        red_textures: Option<&BTreeSet<String>>,
    ) -> Result<Vec<f64>, String> {
        let raw = asset.scene_requirements().map_err(msg)?;
        let requirements: SceneManifest = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
        // Only the mesh under LUCCI+ carries the amount. The shared coin
        // scene has a different default value and unrelated coin textures.
        let reward = if let Some(amount) = lucci {
            let scene: Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
            let nodes = scene["nodes"]
                .as_array()
                .ok_or("missing coin scene nodes")?;
            let label = nodes
                .iter()
                .find(|n| n["name"] == "LUCCI+")
                .ok_or("missing LUCCI+ node")?;
            let mesh = nodes
                .iter()
                .find(|n| n["parent"] == label["node"])
                .and_then(|n| n["node"].as_u64())
                .ok_or("missing LUCCI+ mesh")?;
            // Early UFO scenes carry their reward next to the model.
            let amounts = |root: &str| {
                [self.client.region(), "zz"]
                    .map(|region| format!("{root}/plus{amount}@{region}.png"))
            };
            let mut candidates = Vec::from(amounts("item/lucci"));
            if let Some(root @ ("item/ufo" | "item/areaUfo")) =
                directories.first().map(String::as_str)
            {
                candidates.extend(amounts(root));
            }
            Some((mesh, candidates))
        } else {
            None
        };
        let mut bindings = Vec::new();
        let mut resolved: HashMap<(String, TextureSampler), Option<u32>> = HashMap::new();
        for binding in requirements.textures {
            let sampler = binding.sampler();
            if let Some((_, paths)) = reward
                .as_ref()
                .filter(|(node, _)| *node == u64::from(binding.node))
            {
                let (slot, _) = self.required(paths, sampler)?;
                bindings.extend([f64::from(binding.node), f64::from(slot)]);
                continue;
            }
            let Some(name) = binding.name.filter(|name| !name.is_empty()) else {
                continue;
            };
            let key = (name.clone(), sampler);
            let slot = if let Some(slot) = resolved.get(&key) {
                *slot
            } else {
                let allow_explicit = directories != [TRACK_EVENT_TEXTURE_ROOT]
                    || name
                        .replace('\\', "/")
                        .rsplit_once('/')
                        .is_some_and(|(dir, _)| dir.eq_ignore_ascii_case(TRACK_EVENT_TEXTURE_ROOT));
                let candidates = scene_texture_candidates(&name, directories, allow_explicit);
                let slot = if red_textures.is_some_and(|set| set.contains(&name)) {
                    if let Some((path, bytes)) = self.client.find_first(&candidates)? {
                        let (size, mut rgba) = decode_image(&path, &bytes)?;
                        repaint_water(&mut rgba);
                        Some(self.upload_rgba(size, &rgba, sampler)?)
                    } else {
                        None
                    }
                } else {
                    self.first(&candidates, sampler)?.map(|(slot, _)| slot)
                };
                if slot.is_none() {
                    missing.insert(name);
                }
                resolved.insert(key, slot);
                slot
            };
            if let Some(slot) = slot {
                bindings.push(f64::from(binding.node));
                bindings.push(f64::from(slot));
            }
        }
        Ok(bindings)
    }

    fn layered_actor(
        &mut self,
        mask: &str,
        detail: &[String],
        alternate: Option<&str>,
        paint: Option<ActorPaint>,
    ) -> Result<(u32, String), String> {
        self.layered_actor_with_plate(mask, detail, alternate, paint, None, None)
    }

    fn layered_actor_with_plate(
        &mut self,
        mask: &str,
        detail: &[String],
        alternate: Option<&str>,
        paint: Option<ActorPaint>,
        fixed_plate: Option<&([u32; 2], Vec<u8>)>,
        secondary: Option<[u32; 2]>,
    ) -> Result<(u32, String), String> {
        self.prepare_layered_actor(mask, detail, alternate, paint, fixed_plate, secondary)?
            .upload(self)
    }

    fn prepare_layered_actor(
        &mut self,
        mask: &str,
        detail: &[String],
        alternate: Option<&str>,
        paint: Option<ActorPaint>,
        fixed_plate: Option<&([u32; 2], Vec<u8>)>,
        secondary: Option<[u32; 2]>,
    ) -> Result<PreparedTexture, String> {
        if !self.plate_loaded {
            self.plate_loaded = true;
            self.plate = load_common_plate(self.client);
        }
        let (size, rgba, path) = compose_layered_actor(
            self.client,
            mask,
            detail,
            alternate,
            paint,
            fixed_plate.or(self.plate.as_ref()),
            secondary,
        )?;
        let sampler = TextureSampler::repeat_linear();
        let layout = pack_rgba_texture(size, &rgba, sampler);
        Ok(PreparedTexture::Pixels {
            path,
            sampler,
            layout,
            rgba,
        })
    }

    fn required(
        &mut self,
        candidates: &[String],
        sampler: TextureSampler,
    ) -> Result<(u32, String), String> {
        self.first(candidates, sampler)?
            .ok_or_else(|| format!("Missing texture {}", candidates.join(" or ")))
    }

    fn first(
        &mut self,
        candidates: &[String],
        sampler: TextureSampler,
    ) -> Result<Option<(u32, String)>, String> {
        self.prepare_first(candidates, sampler)?
            .map(|t| t.upload(self))
            .transpose()
    }

    fn prepare_first(
        &mut self,
        candidates: &[String],
        sampler: TextureSampler,
    ) -> Result<Option<PreparedTexture>, String> {
        for path in candidates {
            if let Some(id) = self.resident.get(&(path.to_ascii_lowercase(), sampler)) {
                return Ok(Some(PreparedTexture::Resident(*id, path.clone())));
            }
        }
        let Some((path, bytes)) = self.client.find_first(candidates)? else {
            return Ok(None);
        };
        let decoded = decode_texture(&path, &bytes).map_err(|err| format!("{path}: {err}"))?;
        let (layout, payload) = pack_texture(&decoded, sampler);
        Ok(Some(PreparedTexture::Pixels {
            path,
            sampler,
            layout,
            rgba: payload,
        }))
    }
}

pub(crate) fn track_texture_directories(
    client: &mut Client<'_>,
    track_root: &str,
    track_id: &str,
    diagnostics: bool,
) -> Result<Vec<String>, String> {
    let theme = track_id
        .split('_')
        .next()
        .unwrap_or_default()
        .trim_end_matches(|ch: char| ch.is_ascii_digit());
    let mut metadata_issues = Vec::new();
    let metadata = load_track_metadata(client, track_id, &mut metadata_issues);
    if diagnostics {
        for issue in metadata_issues {
            eprintln!("capture track texture metadata: {issue}");
        }
    }
    let mut directories = vec![track_root.to_owned()];
    let texture_themes = metadata.tex_theme.as_deref().unwrap_or_default();
    // The course's additional texture themes are ordered fallbacks between
    // the primary theme and the common bank.
    for name in std::iter::once(theme)
        .chain(
            texture_themes
                .split('|')
                .filter(|name| MUSIC_THEMES.contains(name)),
        )
        .chain(std::iter::once("common"))
    {
        let directory = format!("theme_/{name}/texture");
        if !directories.contains(&directory) {
            directories.extend([directory, format!("theme/{name}/texture")]);
        }
    }
    let ads = advertisement_directories(client, theme)?;
    if diagnostics && client.is_p2626() {
        eprintln!("capture P2626 advertisement directories {ads:?}");
    }
    directories.extend(ads);
    Ok(directories)
}

fn advertisement_directories(client: &mut Client<'_>, theme: &str) -> Result<Vec<String>, String> {
    if client.legacy_time_attack().is_some() {
        let mut document = |path: &str| {
            let file = client
                .find_exact(path)?
                .filter(|file| file.authoritative)
                .ok_or_else(|| format!("Missing or unverified {path}"))?;
            crate::assets::read_pack_document(&file.bytes)
        };
        let general = document("zeta_/cn/ppl/ppl.bml")?;
        let common = document("etc/ppl.bml")?;
        return openkart_resources::track_config::legacy_advertisement_directories(
            &general, &common, theme,
        );
    }
    // Modern CN layouts can split campaign and theme bindings across two
    // documents. Use the pair only if both have verified ownership.
    if client.pack_region() == "cn" && client.modern_layout()? && !client.is_p2626() {
        let general = client
            .find_exact(P3563_ADVERTISEMENT_GENERAL)?
            .filter(|file| file.authoritative);
        let common = client
            .find_exact(P3563_ADVERTISEMENT_COMMON)?
            .filter(|file| file.authoritative);
        if let (Some(general), Some(common)) = (general, common) {
            let general = openkart_resources::binary_xml(&mut openkart_resources::Reader::new(
                &general.bytes,
                1_000_000,
            ))?;
            let common = openkart_resources::text_archive_xml(&common.bytes)?;
            return p3563_advertisement_directories(&general, &common, theme);
        }
    }
    if client.is_p2626() {
        let common = client
            .find_exact(P2626_ADVERTISEMENT_COMMON)?
            .ok_or_else(|| format!("Missing {P2626_ADVERTISEMENT_COMMON}"))?;
        if common.source_name != crate::assets::P2626_RACE_PART || common.source_kind != "rho5" {
            return Err(format!("Unverified {P2626_ADVERTISEMENT_COMMON}"));
        }
        let common = openkart_resources::text_archive_xml(&common.bytes)?;
        let source = client
            .find_exact(P2626_ADVERTISEMENT_CONFIG)?
            .ok_or_else(|| format!("Missing {P2626_ADVERTISEMENT_CONFIG}"))?;
        if !source.authoritative {
            return Err(format!("Unverified {P2626_ADVERTISEMENT_CONFIG}"));
        }
        let config = openkart_resources::text_archive_xml(&source.bytes)?;
        return p2626_advertisement_directories(&config, &common, theme);
    }
    let base = "zeta_/cn/ppl";
    let paths = [format!("{base}/ppl.bml"), format!("{base}/ppl.xml")];
    let Some((path, bytes)) = client.find_first(&paths)? else {
        return Ok(vec![]);
    };
    let config = if path.ends_with(".bml") {
        openkart_resources::binary_xml(&mut openkart_resources::Reader::new(&bytes, 1_000_000))?
    } else {
        openkart_resources::text_xml_root(&bytes, false)?
    };
    let attribute = |node: &serde_json::Value, name: &str| {
        node["attributes"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|attr| attr["name"] == name)
            .and_then(|attr| attr["value"].as_str())
            .map(str::to_owned)
    };
    let mut folders = Vec::new();
    for group in config["children"].as_array().into_iter().flatten() {
        if attribute(group, "groupName").as_deref() != Some("ingame") {
            continue;
        }
        let entries = group["children"].as_array().map_or(&[][..], Vec::as_slice);
        for item in entries {
            if let Some(folder) = attribute(item, "folderName") {
                let safe = !folder.is_empty()
                    && folder
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'));
                if safe && (folder == "default" || entries.len() == 1) {
                    // Older packs keep the alternate theme table in the same
                    // document as the campaigns. An invalid optional mapping
                    // must not hide a usable primary texture directory.
                    match advertisement_theme_directories(&config, &folder, theme) {
                        Ok(paths) => folders.extend(paths),
                        Err(_) => folders.push(format!("{base}/ingame/{folder}/{theme}")),
                    }
                }
            }
        }
    }
    Ok(folders)
}

pub(super) fn read_kart_clips(
    client: &mut Client<'_>,
    paths: &[[String; 2]],
    shared_kart: Option<&str>,
) -> Result<Vec<(String, ResourceAsset)>, String> {
    let mut clips = Vec::new();
    for [own, common] in paths {
        let mut paths = vec![own.clone()];
        if let Some((shared, (_, file))) = shared_kart.zip(own.rsplit_once('/')) {
            paths.push(format!("{shared}/{file}"));
        }
        paths.push(common.clone());
        let Some((path, bytes)) = client.find_first(&paths)? else {
            break;
        };
        let clip =
            ResourceAsset::new("kartAnimation", &bytes).map_err(|err| format!("{path}: {err}"))?;
        clips.push((path, clip));
    }
    Ok(clips)
}

pub(super) fn vehicle_effects(
    kart: &ResourceAsset,
    kart_root: &str,
    shared: Option<&str>,
    presentation: &serde_json::Value,
    grade: u16,
    single_rear_wheel: bool,
    skid_mark: Option<&str>,
) -> Result<RaceVehiclePlan, String> {
    let mut plan = RaceVehiclePlan::from_model(
        kart,
        kart_root,
        presentation,
        RaceVehicleOptions {
            grade,
            single_rear_wheel,
            skid_mark,
            ..Default::default()
        },
    )?;
    // A shared model may own the contact shadow as well as the body layers.
    // Keep the selected kart's texture first when it supplies an override.
    if let Some(shadow) = &mut plan.shadow {
        if let Some(shared) = shared {
            shadow.texture.paths.push(format!("{shared}/shadow.png"));
        }
    }
    Ok(plan)
}

pub(super) fn read_vehicle_texture(
    client: &mut Client<'_>,
    texture: &SurfaceTexture,
) -> Result<(String, [u32; 13], Vec<u8>), String> {
    let (path, bytes) = if texture.require_unique_source {
        let (path, bytes) = texture.resolve(|path| {
            client
                .find_exact(path)
                .map(|source| source.map(|file| file.bytes))
        })?;
        (path.to_owned(), bytes)
    } else {
        client
            .find_first(&texture.paths)?
            .ok_or_else(|| format!("Missing race texture {}", texture.paths.join(" or ")))?
    };
    let (layout, rgba) = texture
        .decode(&bytes)
        .map_err(|err| format!("{path}: {err}"))?;
    Ok((path, layout, rgba))
}

struct RaceTrackConfig {
    document: Value,
    camera_source: bool,
}

// Weather on the mixed CN layout uses a composite course folder. Keep the
// camera bound to the same two files beside the actual model as before.
fn race_track_config(
    track_root: &str,
    p2626: bool,
    mut read: impl FnMut(&str) -> Result<Option<Vec<u8>>, String>,
) -> Result<Option<RaceTrackConfig>, String> {
    let mut config = None;
    let mut probe = |root: &str, extension: &str| -> Result<(), String> {
        let path = format!("{root}/track.{extension}");
        if let Some(bytes) = read(&path)? {
            if config.is_some() {
                return Err(format!("{track_root}: authored track config is ambiguous"));
            }
            config = Some(RaceTrackConfig {
                document: super::bootstrap::parse_xml_bytes(&path, &bytes)?,
                camera_source: root == track_root && matches!(extension, "bml" | "xml"),
            });
        }
        Ok(())
    };
    if p2626 {
        let (root, id) = track_root.split_once('/').ok_or("invalid track root")?;
        if !matches!(root, "track_" | "track") {
            return Err(format!("unexpected track root {track_root}"));
        }
        let id = crate::assets::token(id)?;
        let roots = [format!("track_/{id}"), format!("track/{id}")];
        for extension in ["bml", "Eml", "kml", "xml"] {
            for root in &roots {
                probe(root, extension)?;
            }
        }
    } else {
        for extension in ["bml", "xml"] {
            probe(track_root, extension)?;
        }
    }
    Ok(config)
}

fn parent(path: &str) -> Result<&str, String> {
    path.rsplit_once('/')
        .map(|(parent, _)| parent)
        .ok_or_else(|| format!("Pack resource has no parent: {path}"))
}

fn msg(err: RuntimeError) -> String {
    err.to_string()
}

#[cfg(test)]
mod display_filter_tests {
    use super::*;

    fn pixel(pixels: &[u8], width: usize, x: usize, y: usize) -> &[u8] {
        let offset = (y * width + x) * 4;
        &pixels[offset..offset + 4]
    }

    #[test]
    fn crt_overlay_preserves_pixel_pitch_after_resize() {
        use openkart_race_hud::display_filter::DisplayFilter;
        for (width, height) in [(120, 60), (210, 151)] {
            let crt = crt_overlay_pixels(DisplayFilter::Crt, width, height);
            let heavy = crt_overlay_pixels(DisplayFilter::CrtHeavy, width, height);
            for pixels in [&crt, &heavy] {
                let x = width / 2;
                let y = height / 2;
                assert_eq!(
                    pixel(pixels, width, x, y),
                    pixel(pixels, width, x + 3, y + 4)
                );
                assert_ne!(pixel(pixels, width, x, y), pixel(pixels, width, x + 1, y));
                assert_ne!(pixel(pixels, width, x, y), pixel(pixels, width, x, y + 2));
            }
            assert!(pixel(&heavy, width, 0, 0)[0] < pixel(&crt, width, 0, 0)[0]);
        }
    }
}
