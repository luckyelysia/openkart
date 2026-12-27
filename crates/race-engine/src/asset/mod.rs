pub(crate) mod core_scene;
#[cfg_attr(
    not(feature = "desktop"),
    expect(dead_code, reason = "CPU morphs share geometry with GPU mesh uploads")
)]
pub(crate) mod geometry;
pub(crate) mod resources;
