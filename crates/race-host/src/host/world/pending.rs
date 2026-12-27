//! The renderer survives failed scene entry. Keep independent HUD resources
//! alongside the view until the last fallible upload has succeeded.
use super::{frame, msg, reticle::Reticle, BevyRenderer};
use crate::host::hud::ItemScreens;

pub(super) trait Release {
    type Reticle: Default;
    type Screens: Default;

    fn dispose_reticle(&mut self, reticle: &mut Self::Reticle);
    fn dispose_screens(&mut self, screens: &mut Self::Screens);
    fn release_image(&mut self, image: u32);
    fn release_view(&mut self, view: u32);
}

impl Release for BevyRenderer {
    type Reticle = Reticle;
    type Screens = ItemScreens;

    fn dispose_reticle(&mut self, reticle: &mut Reticle) {
        reticle.dispose(self);
    }
    fn dispose_screens(&mut self, screens: &mut ItemScreens) {
        screens.dispose(self);
    }
    fn release_image(&mut self, image: u32) {
        let _ = self.port_remove(2, image);
    }
    fn release_view(&mut self, view: u32) {
        let _ = self.remove_view(view);
    }
}

pub(super) struct PendingView<'a, R: Release = BevyRenderer> {
    pub(super) renderer: &'a mut R,
    pub(super) target: u32,
    pub(super) view: u32,
    pub(super) dummy_plane: Option<frame::DummyPlane>,
    pub(super) reticle: Option<R::Reticle>,
    pub(super) item_screens: Option<R::Screens>,
    committed: bool,
}

impl<'a> PendingView<'a> {
    pub(super) fn new(renderer: &'a mut BevyRenderer, size: [u32; 2]) -> Result<Self, String> {
        let target = renderer
            .port_image(size[0], size[1], &[1001, 1001, 1006, 1006], &[], true)
            .map_err(msg)?;
        let view = renderer
            .create_view()
            .inspect_err(|_| renderer.release_image(target))
            .map_err(msg)?;
        Ok(Self::from_handles(renderer, target, view))
    }
}

impl<'a, R: Release> PendingView<'a, R> {
    fn from_handles(renderer: &'a mut R, target: u32, view: u32) -> Self {
        Self {
            renderer,
            target,
            view,
            dummy_plane: None,
            reticle: None,
            item_screens: None,
            committed: false,
        }
    }

    pub(super) fn commit(mut self) -> u32 {
        self.committed = true;
        self.target
    }

    pub(super) fn commit_race(mut self) -> (u32, R::Reticle, R::Screens) {
        let reticle = self.reticle.take().unwrap_or_default();
        let screens = self.item_screens.take().unwrap_or_default();
        (self.commit(), reticle, screens)
    }
}

impl<R: Release> Drop for PendingView<'_, R> {
    fn drop(&mut self) {
        if let Some(screens) = &mut self.item_screens {
            self.renderer.dispose_screens(screens);
        }
        if let Some(reticle) = &mut self.reticle {
            self.renderer.dispose_reticle(reticle);
        }
        if !self.committed {
            if let Some(plane) = self.dummy_plane {
                self.renderer.release_image(plane.image());
            }
            self.renderer.release_view(self.view);
            self.renderer.release_image(self.target);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Count(Vec<&'static str>);

    impl Release for Count {
        type Reticle = &'static str;
        type Screens = &'static str;

        fn dispose_reticle(&mut self, reticle: &mut Self::Reticle) {
            self.0.push(*reticle);
        }
        fn dispose_screens(&mut self, screens: &mut Self::Screens) {
            self.0.push(*screens);
        }
        fn release_image(&mut self, image: u32) {
            self.0.push(match image {
                1 => "target",
                3 => "plane",
                _ => panic!("unexpected image {image}"),
            });
        }
        fn release_view(&mut self, view: u32) {
            assert_eq!(view, 2);
            self.0.push("view");
        }
    }

    #[test]
    fn each_owner_is_released_once_on_abort_or_after_transfer() {
        let mut count = Count::default();
        let abort_order = ["screens", "reticle", "plane", "view", "target"];
        for owners in 0..=2 {
            let mut pending = PendingView::from_handles(&mut count, 1, 2);
            pending.dummy_plane = Some(frame::DummyPlane::AfterDepthClear(3));
            if owners >= 1 {
                pending.reticle = Some("reticle");
            }
            if owners == 2 {
                pending.item_screens = Some("screens");
            }
            drop(pending);
            assert_eq!(count.0, abort_order[2 - owners..]);
            count.0.clear();
        }

        let mut pending = PendingView::from_handles(&mut count, 1, 2);
        pending.dummy_plane = Some(frame::DummyPlane::AfterDepthClear(3));
        pending.reticle = Some("reticle");
        pending.item_screens = Some("screens");
        let view = pending.view;
        let plane = pending.dummy_plane.unwrap();
        let (target, mut reticle, mut screens) = pending.commit_race();
        assert!(count.0.is_empty());
        count.dispose_reticle(&mut reticle);
        count.dispose_screens(&mut screens);
        count.release_view(view);
        count.release_image(target);
        count.release_image(plane.image());
        assert_eq!(count.0, ["reticle", "screens", "view", "target", "plane"]);
    }
}
