//! Authority digests for collision, route and driver tables, in admission order.
use sha2::{Digest, Sha256};

fn digest(tables: &[&[f64]]) -> [u8; 32] {
    let mut hash = Sha256::new();
    for table in tables {
        hash.update((table.len() as u64).to_le_bytes());
        for n in *table {
            hash.update(n.to_le_bytes());
        }
    }
    hash.finalize().into()
}

pub(super) fn authority(
    collision: [&[f64]; 4],
    route: [&[f64]; 5],
    kart: &[f64; 512],
    flags: &[f64; 36],
    packet: &[f64],
    scene: Option<&[u8]>,
) -> [[u8; 32]; 3] {
    let [sections, frames, gates, edges, route_settings] = route;
    let mut tables = [
        digest(&collision),
        digest(&[sections, frames, gates, edges, route_settings, &kart[9..18]]),
        // Spawn position is a function of grid slot. Skip the pose
        // and include the footprint, suspension and driving packet.
        digest(&[&kart[18..], flags, packet]),
    ];
    if let Some(scene) = scene {
        tables[0] = Sha256::new()
            .chain_update(tables[0])
            .chain_update(scene)
            .finalize()
            .into();
    }
    tables
}

#[test]
fn authority_preserves_table_boundaries_pose_slices_and_scene_order() {
    let tables = authority(
        [&[1.], &[], &[2., -0.], &[-1.]],
        [&[3.], &[4.], &[5.], &[6.], &[7.]],
        &std::array::from_fn(|i| i as f64),
        &[8.; 36],
        &[9., 10.],
        Some(b"scene"),
    );
    // Independent little-endian length and word encoding of the three groups.
    assert_eq!(
        tables.map(|bytes| format!("{:x}", sha2::digest::Output::<Sha256>::from(bytes))),
        [
            "f156d6cd9ceb5431a0b802c531a95f0176cac0c835ded6968451fc0b30d2b8dc",
            "8b1c8618b8afa378bf00e9892473d78370f3410837b09c4b96dbc5f6030794ff",
            "c4cf6648287bfc38874dbad6019725f64297514f8fed29c64ed8ac1f1b4b9e16",
        ]
    );
}
