#[cfg_attr(
    not(feature = "desktop"),
    expect(dead_code, reason = "Only the renderer draws lamps and tails")
)]
pub(crate) mod lamp_fx;
#[cfg(feature = "desktop")]
pub(crate) mod materials;
#[cfg(feature = "desktop")]
pub(crate) mod panel_camera;
#[cfg(feature = "desktop")]
pub(crate) mod panel_scene;
#[cfg(feature = "desktop")]
pub(crate) mod panel_viewport;
#[cfg_attr(
    not(feature = "desktop"),
    expect(dead_code, reason = "Headless sessions clear UI state without drawing")
)]
pub(crate) mod rules;
#[cfg_attr(
    not(feature = "desktop"),
    expect(dead_code, reason = "Only the renderer resolves driver outlines")
)]
pub(crate) mod state;
