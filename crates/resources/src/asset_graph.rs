pub use crate::object_parser::model::{
    CharacterSequenceRef, KartSequenceRef, ModelAlpha, ModelAnimationRef, ModelControllerClock,
    ModelDepth, ModelPropertyRef, ModelPrs, ModelScalarController,
};
pub use crate::object_parser::placement::BlackPlane;
pub use crate::object_parser::placement::PlacementTransform;
pub use crate::object_parser::track_auxiliary::{
    AnimationReference, TrackController, TrackControllerClock,
};
pub use crate::object_parser::track_auxiliary::{TrackMaterial, TrackRenderProperty, TrackTexture};
mod material_key;
use crate::{
    object_parser::{
        model::ModelRecord,
        nodes::{ModelNode, TrackNode},
        placement::TrackPlacement,
        track::TrackContainer,
        track_auxiliary::{AnimationTiming, TrackRecord},
    },
    parse_decimal_number, AssetField, ResourceFloat,
};
pub use material_key::MaterialKey;
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Index;
use std::sync::{Arc, OnceLock};

#[derive(Clone, Default)]
pub struct ObjectTable {
    entries: BTreeMap<u16, StoredObject>,
}

#[derive(Clone)]
enum StoredObject {
    Projected(Value),
    Model(Arc<SceneObject<ModelNode>>),
    ModelRecord(Arc<SceneObject<ModelRecord>>),
    Track(Arc<SceneObject<TrackNode>>),
    TrackRecord(Arc<SceneObject<TrackRecord>>),
    Placement(Arc<SceneObject<TrackPlacement>>),
    Course(Arc<SceneObject<TrackContainer>>),
}

/// Borrow the stored parser result or an explicitly edited projected row.
#[derive(Clone, Copy)]
pub(crate) enum ObjectRef<'a> {
    Projected(&'a Value),
    Model(&'a ModelNode),
    ModelRecord(&'a ModelRecord),
    Track(&'a TrackNode),
    TrackRecord(&'a TrackRecord),
    Placement(&'a TrackPlacement),
    Course(&'a TrackContainer),
}

#[derive(Clone, Copy)]
pub struct TrackRecordRef<'a>(&'a TrackRecord);

impl TrackRecordRef<'_> {
    pub fn render_property(self) -> Option<TrackRenderProperty> {
        self.0.render_property()
    }
}

#[derive(Clone, Copy)]
pub struct CourseRef<'a>(&'a TrackContainer);

impl<'a> CourseRef<'a> {
    pub fn scene_id(self) -> u16 {
        self.0.scene.id
    }

    pub fn placement_ids(self) -> impl Iterator<Item = u16> + 'a {
        self.0.objects.iter().map(|occurrence| occurrence.id)
    }
}

pub enum CoursePlacementRef<'a> {
    BlackPlane(&'a BlackPlane),
    Other,
    Edited(&'a Value),
}

/// A scene node in the Object47 schema table. Derived graphs return this
/// view only when the selected identity has no projected override.
#[derive(Clone, Copy)]
pub struct TrackNodeRef<'a>(&'a TrackNode);

impl<'a> TrackNodeRef<'a> {
    pub fn class(self) -> &'static str {
        self.0.class_name()
    }
    pub fn name(self) -> &'a str {
        &self.0.core.name
    }
    pub fn children(self) -> impl Iterator<Item = u16> + 'a {
        self.0.core.children.iter().map(|child| child.id)
    }
    pub fn slot(self, index: usize) -> Option<u16> {
        self.0
            .core
            .slots
            .get(index)
            .copied()
            .flatten()
            .map(|row| row.id)
    }
    pub fn culling(self) -> (u8, u32) {
        (self.0.core.bounds_override, self.0.core.traversal_mode)
    }
    pub fn enabled(self) -> bool {
        self.0.core.enabled != 0
    }
    pub fn transform(self) -> ModelTransform {
        ModelTransform::from_node(&self.0.core)
    }
    pub fn bounds(self) -> [[f64; 3]; 2] {
        let bounds = &self.0.core.bounds0;
        [bounds.min, bounds.max].map(ModelTransform::words)
    }
    pub fn geometry_field(self) -> Option<u16> {
        self.0.geometry_field()
    }
    pub fn orientation_mode(self) -> Option<u32> {
        self.0.orientation_mode()
    }
    pub fn sort_depth(self) -> Option<ResourceFloat> {
        self.0.sort_depth()
    }
    pub fn camera(self) -> CameraOptics {
        CameraOptics::from_track_node(self.0)
    }
}

/// Authored model topology borrowed from the decoded model node.
#[derive(Clone, Copy)]
pub struct ModelNodeRef<'a>(&'a ModelNode);

#[derive(Clone, Copy)]
pub struct ModelTransform {
    pub basis: [[f64; 3]; 3],
    pub translation: [f64; 3],
    pub scale: [f64; 3],
}

impl ModelTransform {
    fn words(row: [ResourceFloat; 3]) -> [f64; 3] {
        row.map(|word| f32::from_bits(word.0) as f64)
    }

    fn from_node(node: &crate::object_parser::nodes::Node) -> Self {
        Self {
            basis: node.basis.map(Self::words),
            translation: Self::words(node.position),
            scale: Self::words(node.scale),
        }
    }
}

impl<'a> ModelNodeRef<'a> {
    pub fn class(self) -> &'static str {
        self.0.core.class()
    }
    pub fn name(self) -> &'a str {
        &self.0.core.name
    }
    pub fn enabled(self) -> bool {
        self.0.core.enabled != 0
    }
    pub fn culling(self) -> (u8, u32) {
        (self.0.core.bounds_override, self.0.core.traversal_mode)
    }
    pub fn bounds(self) -> [[f64; 3]; 2] {
        let bounds = &self.0.core.bounds0;
        [bounds.min, bounds.max].map(ModelTransform::words)
    }
    pub fn child_count(self) -> usize {
        self.0.core.children.len()
    }
    pub fn child(self, index: usize) -> Option<u16> {
        self.0.core.children.get(index).map(|child| child.id)
    }
    pub fn children(self) -> impl Iterator<Item = u16> + 'a {
        self.0.core.children.iter().map(|child| child.id)
    }
    pub fn slot(self, index: usize) -> Option<u16> {
        self.0
            .core
            .slots
            .get(index)
            .copied()
            .flatten()
            .map(|slot| slot.id)
    }
    pub fn sort_depth(self) -> Option<ResourceFloat> {
        use crate::object_parser::nodes::ModelShape;
        match self.0.extra {
            ModelShape::Kart { sort_depth, .. }
            | ModelShape::Skinned { sort_depth, .. }
            | ModelShape::Rigid(sort_depth, _)
            | ModelShape::Triangles(sort_depth, _)
            | ModelShape::Pet(sort_depth) => Some(sort_depth),
            _ => None,
        }
    }
    pub fn geometry_field(self) -> Option<u16> {
        use crate::object_parser::nodes::ModelShape;
        match self.0.extra {
            ModelShape::Rigid(_, field)
            | ModelShape::Triangles(_, field)
            | ModelShape::Skinned {
                geometry: field, ..
            } => Some(field.id()),
            _ => None,
        }
    }
    pub fn transform(self) -> ModelTransform {
        ModelTransform::from_node(&self.0.core)
    }
}

struct SceneObject<T> {
    node: T,
    projection: OnceLock<Value>,
}

impl<T> SceneObject<T> {
    fn new(node: T) -> Arc<Self> {
        Arc::new(Self {
            node,
            projection: OnceLock::new(),
        })
    }
}

impl StoredObject {
    fn borrow(&self) -> ObjectRef<'_> {
        match self {
            Self::Projected(value) => ObjectRef::Projected(value),
            Self::Model(node) => ObjectRef::Model(&node.node),
            Self::ModelRecord(record) => ObjectRef::ModelRecord(&record.node),
            Self::Track(node) => ObjectRef::Track(&node.node),
            Self::TrackRecord(record) => ObjectRef::TrackRecord(&record.node),
            Self::Placement(placement) => ObjectRef::Placement(&placement.node),
            Self::Course(course) => ObjectRef::Course(&course.node),
        }
    }

    fn projection(&self) -> &Value {
        match self {
            Self::Projected(value) => value,
            Self::Model(scene) => scene.projection.get_or_init(|| scene.node.projection()),
            Self::ModelRecord(scene) => scene.projection.get_or_init(|| scene.node.projection()),
            Self::Track(scene) => scene.projection.get_or_init(|| scene.node.projection()),
            Self::TrackRecord(scene) => scene.projection.get_or_init(|| scene.node.projection()),
            Self::Placement(placement) => placement
                .projection
                .get_or_init(|| placement.node.projection()),
            Self::Course(course) => course.projection.get_or_init(|| course.node.projection()),
        }
    }

    fn cached_projection(&self) -> Option<&Value> {
        match self {
            Self::Projected(value) => Some(value),
            Self::Model(scene) => scene.projection.get(),
            Self::ModelRecord(scene) => scene.projection.get(),
            Self::Track(scene) => scene.projection.get(),
            Self::TrackRecord(scene) => scene.projection.get(),
            Self::Placement(placement) => placement.projection.get(),
            Self::Course(course) => course.projection.get(),
        }
    }
}

impl From<BTreeMap<u16, Value>> for ObjectTable {
    fn from(entries: BTreeMap<u16, Value>) -> Self {
        let mut out = Self::default();
        out.extend(entries);
        out
    }
}

impl Extend<(u16, Value)> for ObjectTable {
    fn extend<I: IntoIterator<Item = (u16, Value)>>(&mut self, rows: I) {
        self.entries.extend(
            rows.into_iter()
                .map(|(id, value)| (id, StoredObject::Projected(value))),
        );
    }
}

impl Index<&u16> for ObjectTable {
    type Output = Value;

    fn index(&self, id: &u16) -> &Value {
        self.entries[id].projection()
    }
}

impl ObjectTable {
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn contains_key(&self, id: &u16) -> bool {
        self.entries.contains_key(id)
    }

    pub fn insert(&mut self, id: u16, value: Value) {
        self.entries.insert(id, StoredObject::Projected(value));
    }

    pub(crate) fn object_ref(&self, id: u16) -> Option<ObjectRef<'_>> {
        self.entries.get(&id).map(StoredObject::borrow)
    }

    pub fn get(&self, id: &u16) -> Option<&Value> {
        self.entries.get(id).map(StoredObject::projection)
    }

    pub fn get_mut(&mut self, id: &u16) -> Option<&mut Value> {
        let stored = self.entries.get_mut(id)?;
        if !matches!(stored, StoredObject::Projected(_)) {
            *stored = StoredObject::Projected(stored.projection().clone());
        }
        match stored {
            StoredObject::Projected(value) => Some(value),
            _ => unreachable!("editable scene object projection"),
        }
    }

    fn iter(&self) -> impl Iterator<Item = (&u16, &Value)> {
        self.entries
            .iter()
            .map(|(id, entry)| (id, entry.projection()))
    }

    pub(crate) fn insert_model_node(&mut self, id: u16, node: ModelNode) {
        self.entries
            .insert(id, StoredObject::Model(SceneObject::new(node)));
    }

    pub(crate) fn insert_model_record(&mut self, id: u16, record: ModelRecord) {
        self.entries
            .insert(id, StoredObject::ModelRecord(SceneObject::new(record)));
    }

    pub(crate) fn model_node(&self, id: u16) -> Option<&ModelNode> {
        match self.object_ref(id)? {
            ObjectRef::Model(node) => Some(node),
            _ => None,
        }
    }

    pub(crate) fn model_record(&self, id: u16) -> Option<&ModelRecord> {
        match self.object_ref(id)? {
            ObjectRef::ModelRecord(record) => Some(record),
            _ => None,
        }
    }

    pub(crate) fn insert_track_node(&mut self, id: u16, node: TrackNode) {
        self.entries
            .insert(id, StoredObject::Track(SceneObject::new(node)));
    }

    pub(crate) fn insert_track_record(&mut self, id: u16, record: TrackRecord) {
        self.entries
            .insert(id, StoredObject::TrackRecord(SceneObject::new(record)));
    }

    pub(crate) fn insert_track_container(&mut self, id: u16, container: TrackContainer) {
        self.entries
            .insert(id, StoredObject::Course(SceneObject::new(container)));
    }

    #[cfg(test)]
    pub(crate) fn track_container_projection_cached(&self, id: u16) -> bool {
        match self.entries.get(&id) {
            Some(StoredObject::Course(course)) => course.projection.get().is_some(),
            _ => panic!("expected a parsed TrackContainer"),
        }
    }

    pub(crate) fn insert_track_placement(&mut self, id: u16, placement: TrackPlacement) {
        self.entries
            .insert(id, StoredObject::Placement(SceneObject::new(placement)));
    }

    #[cfg(test)]
    pub(crate) fn track_node_projection_cached(&self, id: u16) -> bool {
        match &self.entries[&id] {
            StoredObject::Track(scene) => scene.projection.get().is_some(),
            _ => panic!("expected a parsed track node"),
        }
    }

    #[cfg(test)]
    pub(crate) fn track_placement_projection_cached(&self, id: u16) -> bool {
        match &self.entries[&id] {
            StoredObject::Placement(placement) => placement.projection.get().is_some(),
            _ => panic!("expected a parsed track placement"),
        }
    }

    #[cfg(test)]
    pub(crate) fn track_record_projection_cached(&self, id: u16) -> bool {
        match &self.entries[&id] {
            StoredObject::TrackRecord(record) => record.projection.get().is_some(),
            _ => panic!("expected a parsed track record"),
        }
    }

    pub(crate) fn is_track_node(&self, id: u16) -> bool {
        matches!(self.entries.get(&id), Some(StoredObject::Track(_)))
    }
}

/// Arena preserves shared Object47/Typed27 identity without expanding references.
/// A compatibility projection is explicitly separate from native GPU consumption.
#[derive(Clone)]
pub struct AssetGraph {
    pub root: Value,
    pub objects: ObjectTable,
    pub fields: BTreeMap<u16, AssetField>,
    pub road_records: BTreeMap<u16, Arc<crate::RoadRecords>>,
    pub base: Option<Arc<AssetGraph>>,
}

impl serde::Serialize for AssetGraph {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        #[derive(serde::Serialize)]
        struct View<'a> {
            root: &'a Value,
            objects: BTreeMap<u16, &'a Value>,
            fields: BTreeMap<u16, &'a AssetField>,
        }
        View {
            root: &self.root,
            objects: self.objects_view(),
            fields: self.fields_view(),
        }
        .serialize(serializer)
    }
}

impl AssetGraph {
    /// Instances share canonical mesh/key/field payloads; only edited Object47
    /// nodes are copied. Deriving an instance again keeps a single base level.
    pub fn derived(base: &Arc<Self>) -> Self {
        if base.base.is_some() {
            return base.as_ref().clone();
        }
        Self {
            root: base.root.clone(),
            objects: ObjectTable::default(),
            fields: BTreeMap::new(),
            road_records: BTreeMap::new(),
            base: Some(base.clone()),
        }
    }
    pub fn objects_view(&self) -> BTreeMap<u16, &Value> {
        let mut rows = self
            .base
            .as_ref()
            .map(|base| base.objects_view())
            .unwrap_or_default();
        rows.extend(self.objects.iter().map(|(&id, value)| {
            (
                id,
                self.road_records
                    .get(&id)
                    .map_or(value, |road| road.compatibility(value)),
            )
        }));
        rows
    }
    /// Reverse identity lookup for explicitly edited object links and their
    /// already-projected neighbors. This never initializes a native row.
    pub fn cached_object_projections(&self) -> BTreeMap<u16, &Value> {
        let mut rows = self
            .base
            .as_ref()
            .map(|base| base.cached_object_projections())
            .unwrap_or_default();
        for (&id, object) in &self.objects.entries {
            if let Some(value) = object.cached_projection() {
                rows.insert(id, value);
            } else {
                rows.remove(&id);
            }
        }
        rows
    }

    pub fn object_ids(&self) -> BTreeSet<u16> {
        let mut ids = self
            .base
            .as_ref()
            .map(|base| base.object_ids())
            .unwrap_or_default();
        ids.extend(self.objects.entries.keys().copied());
        ids
    }
    pub fn fields_view(&self) -> BTreeMap<u16, &AssetField> {
        let mut rows = self
            .base
            .as_ref()
            .map(|base| base.fields_view())
            .unwrap_or_default();
        rows.extend(self.fields.iter().map(|(id, value)| (*id, value)));
        rows
    }
    pub fn object_mut(&mut self, id: u16) -> Option<&mut Value> {
        if !self.objects.contains_key(&id) {
            let value = self.base.as_ref()?.object(id)?.clone();
            self.objects.insert(id, value);
        }
        let object = self.objects.get_mut(&id)?;
        if let Some(road) = self.road_records.remove(&id) {
            *object = road.compatibility(object).clone();
        }
        Some(object)
    }
    /// Presence checks leave the parsed object and its lazy projection cache alone.
    pub fn contains_object(&self, id: u16) -> bool {
        self.object_ref(id).is_some()
    }

    pub fn edited_object(&self, id: u16) -> Option<&Value> {
        match self.object_ref(id)? {
            ObjectRef::Projected(value) => Some(value),
            _ => None,
        }
    }

    pub fn authored_movable_pose(&self, id: u16) -> Option<(u16, PlacementTransform)> {
        use crate::object_parser::placement::TrackObjectKind;
        let placement = self.track_placement(id)?;
        if placement.kind == TrackObjectKind::Movable {
            Some((placement.object()?, placement.transform()?))
        } else {
            None
        }
    }

    pub fn model_node_view(&self, id: u16) -> Option<ModelNodeRef<'_>> {
        match self.object_ref(id)? {
            ObjectRef::Model(node) => Some(ModelNodeRef(node)),
            _ => None,
        }
    }

    pub fn model_property(&self, id: u16) -> Result<ModelPropertyRef<'_>, &'static str> {
        Ok(
            match self
                .object_ref(id)
                .ok_or("Asset graph object reference is dangling")?
            {
                ObjectRef::ModelRecord(record) => record.render_property(),
                ObjectRef::Projected(value) => ModelPropertyRef::Edited(value),
                _ => ModelPropertyRef::Other,
            },
        )
    }

    pub fn model_animation(&self, id: u16) -> Option<ModelAnimationRef<'_>> {
        Some(match self.object_ref(id)? {
            ObjectRef::ModelRecord(record) => record.animation(),
            ObjectRef::Projected(value) => ModelAnimationRef::Edited(value),
            _ => ModelAnimationRef::Other,
        })
    }

    pub fn root_course(&self) -> Option<CourseRef<'_>> {
        self.track_container(self.root_id()?).map(CourseRef)
    }

    pub fn track_node_view(&self, id: u16) -> Option<TrackNodeRef<'_>> {
        self.track_node(id).map(TrackNodeRef)
    }

    pub fn track_controller(&self, id: u16) -> Option<TrackController> {
        self.track_record(id)?.controller()
    }

    pub fn contains_track_record(&self, id: u16) -> bool {
        self.track_record(id).is_some()
    }

    /// Borrow the authored property without filling its projection cache.
    pub fn track_record_view(&self, id: u16) -> Option<TrackRecordRef<'_>> {
        self.track_record(id).map(TrackRecordRef)
    }

    /// Scan the authored link rows used by the scene duration query without
    /// expanding Object47 or Typed27 wrappers.
    pub fn scene_duration_links(
        &self,
        id: u16,
        links: &mut Vec<AnimationReference>,
    ) -> Option<u32> {
        use AnimationReference::{Field, Object};
        match self.object_ref(id)? {
            ObjectRef::Course(course) => {
                links.push(Object(course.scene.id));
                links.extend(course.objects.iter().map(|object| Object(object.id)));
            }
            ObjectRef::Placement(placement) => {
                links.extend(placement.object().map(Object));
                links.extend(placement.property.map(|field| Field(field.id)));
            }
            ObjectRef::Track(node) => {
                links.extend(node.core.property.map(|field| Field(field.id())));
                if let Some(camera) = node.camera() {
                    links.extend(
                        [
                            camera.far_clip_controller,
                            camera.field_of_view_controller,
                            camera.near_clip_controller,
                        ]
                        .into_iter()
                        .flatten()
                        .map(|controller| Object(controller.id)),
                    );
                }
                links.extend(node.core.children.iter().map(|object| Object(object.id)));
                if node.vertex_field().is_none() {
                    links.extend(node.geometry_field().map(Field));
                }
                links.extend(
                    node.core
                        .slots
                        .iter()
                        .flatten()
                        .map(|object| Object(object.id)),
                );
                links.extend(node.vertex_field().map(Field));
            }
            ObjectRef::TrackRecord(record) => {
                use crate::object_parser::track_auxiliary::TrackAdmissionReference;
                record
                    .admission_references(|reference| {
                        match reference {
                            TrackAdmissionReference::Local(_) => {}
                            TrackAdmissionReference::Field(id) => links.push(Field(id)),
                            TrackAdmissionReference::ObjectValue { id, .. }
                            | TrackAdmissionReference::ObjectOccurrence { id, .. } => {
                                links.push(Object(id))
                            }
                        }
                        Ok(())
                    })
                    .expect("authored link collection is infallible");
                return Some(record.stop_time_word().unwrap_or(0));
            }
            _ => return None,
        }
        Some(0)
    }

    pub fn course_placement(&self, id: u16) -> Option<CoursePlacementRef<'_>> {
        match self.object_ref(id)? {
            ObjectRef::Placement(row) => Some(
                row.black_plane()
                    .map_or(CoursePlacementRef::Other, CoursePlacementRef::BlackPlane),
            ),
            ObjectRef::Projected(row) => Some(CoursePlacementRef::Edited(row)),
            _ => Some(CoursePlacementRef::Other),
        }
    }

    pub(crate) fn object_ref(&self, id: u16) -> Option<ObjectRef<'_>> {
        self.objects
            .object_ref(id)
            .or_else(|| self.base.as_ref()?.object_ref(id))
    }

    pub fn object(&self, id: u16) -> Option<&Value> {
        if let Some(value) = self.objects.get(&id) {
            Some(
                self.road_records
                    .get(&id)
                    .map_or(value, |road| road.compatibility(value)),
            )
        } else {
            self.base.as_ref()?.object(id)
        }
    }

    pub(crate) fn track_node(&self, id: u16) -> Option<&TrackNode> {
        match self.object_ref(id)? {
            ObjectRef::Track(row) => Some(row),
            _ => None,
        }
    }

    pub(crate) fn track_record(&self, id: u16) -> Option<&TrackRecord> {
        match self.object_ref(id)? {
            ObjectRef::TrackRecord(row) => Some(row),
            _ => None,
        }
    }

    pub(crate) fn track_material_slot(&self, node: &TrackNode) -> Result<bool, &'static str> {
        let Some(slot) = node.core.slots[6] else {
            return Ok(false);
        };
        if let Some(record) = self.track_record(slot.id) {
            return Ok(matches!(
                record.render_property(),
                Some(TrackRenderProperty::Material(_))
            ));
        }
        match self.object_ref(slot.id) {
            Some(ObjectRef::Projected(property)) => Ok(property["kind"] == "material"),
            Some(_) => Ok(false),
            None => Err("Asset graph object reference is dangling"),
        }
    }

    /// Edit the material identity in this graph, retaining its typed
    /// fields and all aliases. Projected slots are handled by the caller.
    pub fn try_set_track_material_emissive(&mut self, node: u16, emissive: u32) -> bool {
        let Some(slot) = self.track_node(node).and_then(|node| node.core.slots[6]) else {
            return false;
        };
        if self.road_records(slot.id).is_some() {
            return false;
        }
        let Some(material) = self
            .track_record(slot.id)
            .and_then(|record| record.with_material_emissive(emissive))
        else {
            return false;
        };
        self.objects.insert_track_record(slot.id, material);
        true
    }

    pub(crate) fn authored_texture_name(
        &self,
        texture: &TrackTexture,
    ) -> Result<Option<&str>, &'static str> {
        texture.name_field.map_or(Ok(None), |id| {
            self.typed_field(id)
                .map(AssetField::authored_text)
                .ok_or("Asset graph field reference is dangling")
        })
    }

    pub fn root_id(&self) -> Option<u16> {
        let root = &self.root["root"];
        root.get("$object")
            .or_else(|| root.get("$objectValue"))?
            .as_u64()
            .and_then(|id| u16::try_from(id).ok())
    }

    pub(crate) fn track_container(&self, id: u16) -> Option<&TrackContainer> {
        match self.object_ref(id)? {
            ObjectRef::Course(row) => Some(row),
            _ => None,
        }
    }

    pub(crate) fn track_placement(&self, id: u16) -> Option<&TrackPlacement> {
        match self.object_ref(id)? {
            ObjectRef::Placement(row) => Some(row),
            _ => None,
        }
    }

    pub(crate) fn road(&self, id: u16) -> Option<(&Value, &crate::RoadRecords)> {
        if self.objects.contains_key(&id) {
            let road = self.road_records.get(&id)?;
            Some((self.objects.get(&id)?, road))
        } else {
            self.base.as_ref()?.road(id)
        }
    }
    pub fn road_records(&self, id: u16) -> Option<&crate::RoadRecords> {
        if self.objects.contains_key(&id) {
            self.road_records.get(&id).map(Arc::as_ref)
        } else {
            self.base.as_ref()?.road_records(id)
        }
    }

    pub(crate) fn road_for_ref(&self, reference: &Value) -> Option<(&Value, &crate::RoadRecords)> {
        let id = u16::try_from(reference["$objectValue"].as_u64()?).ok()?;
        self.road(id)
    }
    pub fn field(&self, id: u16) -> Option<&Value> {
        self.typed_field(id).map(AssetField::compatibility_value)
    }
    pub fn typed_field(&self, id: u16) -> Option<&AssetField> {
        self.fields
            .get(&id)
            .or_else(|| self.base.as_ref().and_then(|base| base.typed_field(id)))
    }
    pub fn geometry_field(&self, occurrence: &Value) -> Option<&AssetField> {
        let id = occurrence
            .get("$field")
            .or_else(|| occurrence.get("$fieldValue"))?
            .as_u64()?;
        self.typed_field(u16::try_from(id).ok()?)
    }
    pub fn resolve<'a>(&'a self, value: &'a Value) -> Result<&'a Value, &'static str> {
        let reference = |id: &Value| {
            id.as_u64()
                .and_then(|id| u16::try_from(id).ok())
                .ok_or("Asset graph reference ID is outside u16")
        };
        if let Some(id) = value.get("$object").or_else(|| value.get("$objectValue")) {
            return self
                .object(reference(id)?)
                .ok_or("Asset graph object reference is dangling");
        }
        if let Some(id) = value.get("$field").or_else(|| value.get("$fieldValue")) {
            return self
                .field(reference(id)?)
                .ok_or("Asset graph field reference is dangling");
        }
        Ok(value)
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TextureSampler {
    min_filter: Option<u8>,
    mag_filter: Option<u8>,
    mip_filter: Option<u8>,
    address_u: Option<u8>,
    address_v: Option<u8>,
}

pub(crate) fn parsed_texture_sampler(
    graph: &AssetGraph,
    node: &TrackNode,
) -> Option<Option<TextureSampler>> {
    let Some(slot) = node.core.slots[7] else {
        return Some(None);
    };
    let TrackRenderProperty::Texture(texture) = graph.track_record(slot.id)?.render_property()?
    else {
        return None;
    };
    Some(Some(TextureSampler {
        min_filter: u8::try_from(texture.min_filter).ok(),
        mag_filter: u8::try_from(texture.mag_filter).ok(),
        mip_filter: u8::try_from(texture.mip_filter).ok(),
        address_u: u8::try_from(texture.address_u).ok(),
        address_v: u8::try_from(texture.address_v).ok(),
    }))
}

pub(crate) fn authored_texture_sampler(
    graph: &AssetGraph,
    node: &Value,
) -> Result<Option<TextureSampler>, &'static str> {
    let texture = graph.resolve(&node["slots"][7])?;
    if texture.is_null() {
        return Ok(None);
    }
    let field = |name: &str| {
        texture[name]
            .as_u64()
            .and_then(|value| u8::try_from(value).ok())
    };
    Ok(Some(TextureSampler {
        min_filter: field("minFilter"),
        mag_filter: field("magFilter"),
        mip_filter: field("mipFilter"),
        address_u: field("addressU"),
        address_v: field("addressV"),
    }))
}

#[derive(Serialize)]
pub(crate) struct AuthoredTextureName<'a> {
    object: u16,
    name: &'a str,
}

pub(crate) fn authored_texture_names(
    graph: &AssetGraph,
) -> crate::Result<Vec<AuthoredTextureName<'_>>> {
    let root = &graph.root["root"];
    // Parsed roots use value references. Keep arbitrary projected roots on
    // the path that validates their reference encoding.
    if root.get("$object").is_none() {
        if let Some(id) = graph.root_id() {
            let scene = graph
                .track_container(id)
                .map_or(id, |course| course.scene.id);
            if let Some(names) = parsed_texture_names(graph, scene)? {
                return Ok(names);
            }
        }
    }
    let container = graph.resolve(root)?;
    let mut pending = vec![if container["kind"] == "track" {
        &container["scene"]
    } else {
        root
    }];
    let mut names = Vec::new();
    while let Some(reference) = pending.pop() {
        let node = graph.resolve(reference)?;
        for slot in node["slots"].as_array().into_iter().flatten() {
            let slot = graph.resolve(slot)?;
            if slot["kind"] != "texture" {
                continue;
            }
            let object = reference["$objectValue"]
                .as_u64()
                .and_then(|id| u16::try_from(id).ok())
                .ok_or("Missing authored texture node identity")?;
            if let Some(name) = graph.resolve(&slot["name"])?.as_str() {
                names.push(AuthoredTextureName { object, name });
            }
            break;
        }
        pending.extend(node["children"].as_array().into_iter().flatten().rev());
    }
    Ok(names)
}

fn parsed_texture_names(
    graph: &AssetGraph,
    root: u16,
) -> crate::Result<Option<Vec<AuthoredTextureName<'_>>>> {
    let mut pending = vec![root];
    let mut names = Vec::new();
    while let Some(id) = pending.pop() {
        let Some(node) = graph.track_node(id) else {
            return Ok(None);
        };
        for slot in node.core.slots.iter().flatten() {
            let Some(property) = graph.track_record(slot.id) else {
                return Ok(None);
            };
            if let Some(TrackRenderProperty::Texture(texture)) = property.render_property() {
                if let Some(name) = graph.authored_texture_name(&texture)? {
                    names.push(AuthoredTextureName { object: id, name });
                }
                break;
            }
        }
        pending.extend(node.core.children.iter().rev().map(|child| child.id));
    }
    Ok(Some(names))
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneSettings {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub camera_far: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fog: Option<SceneFog>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub toon_texture_level: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dummy_plane_texture: Option<String>,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CameraOptics {
    projection_mode: Option<u64>,
    field_of_view_degrees: Option<CameraNumber>,
    near_clip: Option<CameraNumber>,
    far_clip: Option<CameraNumber>,
    animated_optics: bool,
}

#[derive(Serialize)]
#[serde(untagged)]
pub(crate) enum CameraNumber {
    Number(f64),
    IeeeWord {
        #[serde(rename = "$float32")]
        bits: u32,
    },
}

impl CameraNumber {
    fn from_word(word: ResourceFloat) -> Self {
        let number = f32::from_bits(word.0) as f64;
        if number.is_finite() {
            Self::Number(number)
        } else {
            Self::IeeeWord { bits: word.0 }
        }
    }

    fn from_resource(value: &Value) -> Option<Self> {
        if let Some(number) = value.as_f64() {
            return Some(Self::Number(number));
        }
        let bits = u32::try_from(value["$float32"].as_u64()?).ok()?;
        Some(Self::IeeeWord { bits })
    }
}

pub(crate) fn track_node_pose(node: &TrackNode) -> [CameraNumber; 15] {
    let [right, up, forward] = node.core.basis;
    let vectors = [right, up, forward, node.core.position, node.core.scale];
    std::array::from_fn(|i| CameraNumber::from_word(vectors[i / 3][i % 3]))
}

pub(crate) fn scene_node_pose(node: &Value) -> crate::Result<Option<[CameraNumber; 15]>> {
    if node["kind"] != "node" {
        return Ok(None);
    }
    let mut words = Vec::with_capacity(15);
    let mut append = |vector: &Value| -> crate::Result<()> {
        for i in 0..3 {
            words
                .push(CameraNumber::from_resource(&vector[i]).ok_or("Invalid authored node pose")?);
        }
        Ok(())
    };
    for i in 0..3 {
        append(&node["transform"][i])?;
    }
    append(&node["position"])?;
    append(&node["scale"])?;
    Ok(Some(
        words.try_into().map_err(|_| "Invalid authored node pose")?,
    ))
}

impl CameraOptics {
    /// Static orthographic lens as [horizontal field of view, near, far].
    /// Reject unsupported or animated optics before attaching a panel camera.
    pub fn orthographic_lens(&self) -> Option<[f64; 3]> {
        let Self {
            projection_mode: Some(1),
            field_of_view_degrees: Some(CameraNumber::Number(fov)),
            near_clip: Some(CameraNumber::Number(near)),
            far_clip: Some(CameraNumber::Number(far)),
            animated_optics: false,
        } = self
        else {
            return None;
        };
        (*fov > 0. && *fov < 180. && *near > 0. && *far > *near).then_some([*fov, *near, *far])
    }

    pub(crate) fn from_track_node(node: &TrackNode) -> Self {
        let Some(camera) = node.camera() else {
            return Self::default();
        };
        Self {
            projection_mode: Some(u64::from(camera.projection_mode)),
            field_of_view_degrees: Some(CameraNumber::from_word(camera.field_of_view_degrees)),
            near_clip: Some(CameraNumber::from_word(camera.near_clip)),
            far_clip: Some(CameraNumber::from_word(camera.far_clip)),
            animated_optics: camera.field_of_view_controller.is_some()
                || camera.near_clip_controller.is_some()
                || camera.far_clip_controller.is_some(),
        }
    }

    pub fn from_node(node: &Value) -> Self {
        let camera = &node["camera"];
        Self {
            projection_mode: camera["projectionMode"].as_u64(),
            field_of_view_degrees: CameraNumber::from_resource(&camera["fieldOfViewDegrees"]),
            near_clip: CameraNumber::from_resource(&camera["nearClip"]),
            far_clip: CameraNumber::from_resource(&camera["farClip"]),
            animated_optics: [
                "fieldOfViewController",
                "nearClipController",
                "farClipController",
            ]
            .iter()
            .any(|key| !camera[*key].is_null()),
        }
    }
}

#[derive(Serialize)]
pub struct SceneFog {
    pub mode: f64,
    pub r: f64,
    pub g: f64,
    pub b: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub density: Option<f64>,
}

fn last_scalar_key<Row: Copy>(
    mut keys: impl DoubleEndedIterator<Item = Row>,
    kind: u32,
    word: impl Fn(Row, usize) -> Option<u32>,
    width: impl Fn(Row) -> usize,
) -> Option<u32> {
    let mut last = keys.next_back()?;
    let scalar = |record, offset| word(record, offset).map(f32::from_bits);
    for previous in keys.rev() {
        if scalar(previous, 4) != scalar(last, 4)
            || (kind == 0
                && (scalar(previous, 12) != Some(0.)
                    || scalar(last, 8) != Some(0.)
                    || width(last) < 16))
        {
            break;
        }
        last = previous;
    }
    word(last, 0)
}

fn track_controller_duration(graph: &AssetGraph, timing: AnimationTiming) -> Option<f64> {
    let from_word = |word: ResourceFloat| f64::from(f32::from_bits(word.0));
    match timing {
        AnimationTiming::Prs { frequency, stop } => {
            let frequency = from_word(frequency);
            Some(if frequency > 0. && stop > 0 {
                f64::from(stop) / frequency
            } else {
                0.
            })
        }
        AnimationTiming::Scalar { frequency, keys } => {
            let frequency = from_word(frequency);
            if frequency.partial_cmp(&0.) != Some(std::cmp::Ordering::Greater) {
                return Some(0.);
            }
            let AssetField::Keys(keys) = graph.typed_field(keys)? else {
                return None;
            };
            let Some(kind) = keys.scene_kind().filter(|kind| matches!(kind, 0 | 1 | 3)) else {
                return Some(0.);
            };
            let Some(rows) = keys.fixed_records() else {
                return Some(0.);
            };
            if rows.clone().next().is_some_and(|row| row.len() < 8) {
                return Some(0.);
            }
            let word = |row: &[u8], offset: usize| {
                Some(u32::from_le_bytes(
                    row.get(offset..offset + 4)?.try_into().ok()?,
                ))
            };
            Some(
                last_scalar_key(rows, kind, word, <[u8]>::len)
                    .map_or(0., |last| f64::from(last) / frequency),
            )
        }
    }
}

/// Follow the Object47 and Typed27 identities while every reachable
/// record is native. An overlay restarts through the compatibility traversal
/// to preserve its arbitrary values and first reference error.
pub(crate) fn parsed_part_animation_duration(graph: &AssetGraph, root: u16) -> Option<f64> {
    use AnimationReference::{Field, Object};
    let mut pending = vec![Object(root)];
    let mut objects = std::collections::HashSet::new();
    let mut fields = std::collections::HashSet::new();
    let mut duration = 0_f64;
    while let Some(reference) = pending.pop() {
        match reference {
            Object(id) if objects.insert(id) => {
                if let Some(node) = graph.track_node(id) {
                    pending.extend(node.core.linked_objects().map(|row| Object(row.id)));
                    pending.extend(node.core.property.map(|field| Field(field.id())));
                    pending.extend(node.geometry_field().map(Field));
                    if let Some(camera) = node.camera() {
                        pending.extend(
                            [
                                camera.field_of_view_controller,
                                camera.near_clip_controller,
                                camera.far_clip_controller,
                            ]
                            .into_iter()
                            .flatten()
                            .map(|row| Object(row.id)),
                        );
                    }
                } else {
                    let property = graph.track_record(id)?;
                    if let Some(timing) = property.animation_timing() {
                        duration = duration.max(track_controller_duration(graph, timing)?);
                    }
                    property.animation_references(&mut pending);
                }
            }
            Field(id) if fields.insert(id) => match graph.typed_field(id)? {
                AssetField::Vertex(mesh) => pending.extend(mesh.property_id().map(Object)),
                AssetField::Morph(morph) => pending.extend(morph.animation_key_fields().map(Field)),
                AssetField::Data(_) => return None,
                AssetField::Rigid(_)
                | AssetField::Skin(_)
                | AssetField::Xml(_)
                | AssetField::Keys(_)
                | AssetField::Text(_) => {}
            },
            _ => {}
        }
    }
    Some(duration)
}

pub(crate) fn part_animation_duration(graph: &AssetGraph, root: &Value) -> crate::Result<f64> {
    fn word(record: &[Value], offset: usize) -> Option<u32> {
        let bytes = record.get(offset..offset + 4)?;
        let mut word = [0; 4];
        for (byte, value) in word.iter_mut().zip(bytes) {
            *byte = u8::try_from(value.as_u64()?).ok()?;
        }
        Some(u32::from_le_bytes(word))
    }

    fn scalar_last_key(graph: &AssetGraph, node: &Value) -> crate::Result<Option<u32>> {
        let keys = graph.resolve(&node["keys"])?;
        let Some(ty) = keys["type"].as_u64().filter(|ty| [0, 1, 3].contains(ty)) else {
            return Ok(None);
        };
        let Some(records) = graph.resolve(&keys["records"])?.as_array() else {
            return Ok(None);
        };
        let records = records
            .iter()
            .map(|record| {
                Ok(graph.resolve(record)?["$bytes"]
                    .as_array()
                    .map(Vec::as_slice))
            })
            .collect::<crate::Result<Vec<_>>>()?;
        if !records
            .iter()
            .all(|record| record.is_some_and(|bytes| bytes.len() >= 8))
        {
            return Ok(None);
        }
        Ok(last_scalar_key(
            records.into_iter().map(|row| row.unwrap()),
            ty as u32,
            word,
            <[Value]>::len,
        ))
    }

    fn visit(
        graph: &AssetGraph,
        value: &Value,
        seen: &mut std::collections::HashSet<*const Value>,
    ) -> crate::Result<f64> {
        let node = graph.resolve(value)?;
        if node.get("$bytes").is_some()
            || (!node.is_object() && !node.is_array())
            || !seen.insert(node)
        {
            return Ok(0.);
        }
        let mut duration = 0_f64;
        let kind = node["kind"].as_str();
        if matches!(kind, Some("prs" | "float-controller")) {
            let base = graph.resolve(&node["base"])?;
            if let Some(frequency) =
                crate::resource_number(&base["frequency"]).filter(|frequency| *frequency > 0.)
            {
                if kind == Some("prs") {
                    if let Some(stop) =
                        crate::resource_number(&base["stopTimeWord"]).filter(|stop| *stop > 0.)
                    {
                        duration = stop / frequency;
                    }
                } else if let Some(last) = scalar_last_key(graph, node)? {
                    duration = f64::from(last) / frequency;
                }
            }
        }
        match node {
            Value::Object(fields) => {
                for child in fields.values() {
                    duration = duration.max(visit(graph, child, seen)?);
                }
            }
            Value::Array(entries) => {
                for child in entries {
                    duration = duration.max(visit(graph, child, seen)?);
                }
            }
            _ => {}
        }
        Ok(duration)
    }
    visit(graph, root, &mut std::collections::HashSet::new())
}

pub fn scene_settings(graph: &AssetGraph) -> Result<SceneSettings, &'static str> {
    if let Some(course) = graph.root_id().and_then(|id| graph.track_container(id)) {
        for occurrence in &course.objects {
            if let Some(object) = graph.track_placement(occurrence.id) {
                if object.name.split('\0').next() != Some("track") {
                    continue;
                }
                let Some(reference) = object.property else {
                    return Ok(SceneSettings::default());
                };
                let property = graph
                    .typed_field(reference.id)
                    .ok_or("Asset graph field reference is dangling")?;
                return Ok(match property {
                    AssetField::Xml(xml) => {
                        let child =
                            |name: &str| xml.source.children.iter().find(|node| node.name == name);
                        read_scene_settings(
                            |name, attr| {
                                child(name)?
                                    .attributes
                                    .iter()
                                    .find(|row| row.name == attr)
                                    .map(|row| row.value.as_str())
                            },
                            child("DummyPlane").is_some(),
                        )
                    }
                    _ => projected_scene_settings(property.compatibility_value()),
                });
            }
            let object = graph
                .object(occurrence.id)
                .ok_or("Asset graph object reference is dangling")?;
            if object["name"]
                .as_str()
                .and_then(|name| name.split('\0').next())
                == Some("track")
            {
                return graph
                    .resolve(&object["property"])
                    .map(projected_scene_settings);
            }
        }
        return Ok(SceneSettings::default());
    }
    let root = graph.resolve(&graph.root["root"])?;
    let Some(objects) = root["trackObjects"].as_array() else {
        return Ok(SceneSettings::default());
    };
    let mut track = None;
    for object in objects {
        let object = graph.resolve(object)?;
        if object["name"]
            .as_str()
            .and_then(|name| name.split('\0').next())
            == Some("track")
        {
            track = Some(object);
            break;
        }
    }
    let Some(track) = track else {
        return Ok(SceneSettings::default());
    };
    graph
        .resolve(&track["property"])
        .map(projected_scene_settings)
}

fn projected_scene_settings(property: &Value) -> SceneSettings {
    let child = |name: &str| {
        property["children"]
            .as_array()?
            .iter()
            .find(|node| node["name"] == name)
    };
    read_scene_settings(
        |name, attr| {
            child(name)?["attributes"]
                .as_array()?
                .iter()
                .find(|row| row["name"] == attr)?["value"]
                .as_str()
        },
        child("DummyPlane").is_some(),
    )
}

fn read_scene_settings<'a>(
    attr: impl Fn(&str, &str) -> Option<&'a str>,
    has_plane: bool,
) -> SceneSettings {
    let number = |child, key| {
        attr(child, key)
            .and_then(parse_decimal_number)
            .filter(|n| n.is_finite())
    };
    let toon_texture_level = attr("toon", "textureLevel").and_then(|v| v.trim().parse().ok());
    // Only default full-screen planes use the complete texture.
    let dummy_plane_texture = (has_plane
        && attr("DummyPlane", "size").is_none()
        && attr("DummyPlane", "uvRect").is_none())
    .then(|| {
        attr("DummyPlane", "texture")
            .unwrap_or("dummyPlane")
            .to_owned()
    });
    let camera_far = number("camera", "far").filter(|n| *n > 0.);
    let fog = (|| {
        let read = |key| number("fog", key);
        Some(SceneFog {
            mode: read("mode")?,
            r: read("r")?,
            g: read("g")?,
            b: read("b")?,
            start: read("start"),
            end: read("end"),
            density: read("density"),
        })
    })();
    SceneSettings {
        camera_far,
        fog,
        toon_texture_level,
        dummy_plane_texture,
    }
}

#[cfg(test)]
mod tests;
