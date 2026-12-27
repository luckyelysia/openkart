use super::constraints::AnchorEdge;
use super::geometry::{encode_layouts, layout_revision, screen_rect};
use super::{
    clamp, entity, layout_class, min, require, Arrangement, Layout, LayoutClass, Node, NodeMotion,
    Projection, Rect, Result, Tree,
};
use bevy_ecs::world::World;
use std::collections::{BTreeMap, BTreeSet};

type LayoutPlanes = [Vec<(Vec<(f64, usize)>, Layout)>; 3];

struct ResolvedWindow {
    rect: Rect,
    screen: Rect,
    enabled: bool,
}

struct WindowGeometry {
    rect: Rect,
    clip: Option<Rect>,
    projection: Option<Projection>,
    animated_motion: bool,
}

struct ChildLayout {
    rect: Rect,
    client: Rect,
    children: Vec<u32>,
    arranged: Vec<u32>,
    arrangement: Option<Arrangement>,
}

fn hover_label_position(
    owner: Rect,
    label: Rect,
    offset: &[f64],
    text_length: usize,
    leg: f64,
    width: f64,
) -> (f64, f64) {
    if offset[0] != 0. || offset[1] != 0. {
        return (
            clamp(owner.x + offset[0], 0., width - label.w),
            owner.y + offset[1],
        );
    }
    let centered = (owner.w - label.w) * 0.5;
    let dx = if label.w > owner.w {
        if text_length < 5 {
            centered
        } else {
            owner.w * -0.25
        }
    } else {
        owner.w * 0.5
    };
    let x = if owner.x + dx + label.w > width {
        owner.x + centered
    } else {
        owner.x + dx
    };
    let x = if x < 0. { owner.x } else { x };
    // TooltipInterfaceLayer always subtracts the measured height and leg from
    // the owner's y coordinate.
    (x.trunc(), owner.y - (label.h + leg))
}

impl Tree {
    pub fn relayout(&mut self) -> Result<()> {
        self.slots.apply(&mut self.nodes);
        let before = encode_layouts(&self.layouts);
        let mut choices = std::mem::take(&mut self.choices);
        let result = (|| {
            choices.refresh(self)?;
            self.layout_pass()?;
            if choices.layout(self)? {
                self.layout_pass()?;
            }
            Ok::<_, String>(())
        })();
        self.choices = choices;
        result?;
        self.refresh_tooltip_regions();
        self.revision = layout_revision(self.revision, &before, &self.layouts)?;
        self.geometry_dirty = false;
        Ok(())
    }

    fn refresh_tooltip_regions(&mut self) {
        let labels: BTreeSet<_> = self
            .layouts
            .iter()
            .filter_map(|layout| {
                let node = &self.nodes[&layout.node];
                node.is("nativeRelativeHoverLabel")
                    .then_some(node.presentation.hover_state_source)
            })
            .collect();
        self.tooltip_regions = self
            .layouts
            .iter()
            .rev()
            .filter(|layout| labels.contains(&layout.node))
            .map(|layout| (layout.node, super::geometry::screen_rect(layout)))
            .collect();
    }

    pub(crate) fn tooltip_at(&self, x: f64, y: f64) -> u32 {
        self.tooltip_regions
            .iter()
            .find(|(_, rect)| rect.contains(x, y))
            .map_or(0, |(node, _)| *node)
    }

    pub(super) fn layout_pass(&mut self) -> Result<()> {
        (self.layouts, self.arrangements) = self.compute_layout()?;
        Ok(())
    }

    pub(super) fn compute_layout(&self) -> Result<(Vec<Layout>, BTreeMap<u32, Arrangement>)> {
        let mut planes: LayoutPlanes = Default::default();
        let mut resolved = BTreeMap::new();
        let mut arrangements = BTreeMap::new();
        let mut path = vec![(0., 0)];
        self.walk(
            self.root,
            self.coordinate_space.rect(),
            None,
            None,
            0,
            None,
            0.,
            None,
            None,
            None,
            false,
            true,
            &mut path,
            &mut planes,
            &mut resolved,
            &mut arrangements,
            0,
        )?;
        for plane in &mut planes {
            plane.sort_by(|(left, _), (right, _)| {
                for ((lb, li), (rb, ri)) in left.iter().zip(right.iter()) {
                    let cmp = lb.total_cmp(rb).then_with(|| li.cmp(ri));
                    if cmp.is_ne() {
                        return cmp;
                    }
                }
                left.len().cmp(&right.len())
            });
        }
        Ok((
            planes
                .into_iter()
                .flat_map(|plane| plane.into_iter().map(|(_, layout)| layout))
                .collect(),
            arrangements,
        ))
    }

    pub(super) fn menu_child(&self, id: u32) -> Option<u32> {
        let button = self.nodes.get(&id)?;
        if button.kind != "MenuButton" || !button.is("nativeMenuTrigger") {
            return None;
        }
        let name = button.a("menuName")?;
        button
            .children
            .iter()
            .copied()
            .find(|child| self.nodes[child].a("name") == Some(name))
    }

    pub(super) fn apply_motion_offsets(&mut self, offsets: Vec<(u32, NodeMotion)>) -> Result<()> {
        let previous: Vec<_> = offsets
            .into_iter()
            .map(|(id, motion)| (id, self.nodes.get_mut(&id).unwrap().motion.replace(motion)))
            .collect();
        if let Err(error) = self.recompute_layout() {
            for (id, motion) in previous {
                self.nodes.get_mut(&id).unwrap().motion = motion;
            }
            return Err(error);
        }
        Ok(())
    }

    // Choices and slots mutate node state during layout. Only the pure
    // layout pass can be rolled back by restoring the touched rows alone.
    pub(super) fn can_recompute_layout(&self) -> bool {
        !self.geometry_dirty
            && self.choices.is_empty()
            && self.slots.0.is_empty()
            && self.slots.1.is_empty()
    }

    pub(super) fn recompute_layout(&mut self) -> Result<()> {
        let (layouts, arrangements) = self.compute_layout()?;
        let revision = layout_revision(self.revision, &encode_layouts(&self.layouts), &layouts)?;
        (self.layouts, self.arrangements, self.revision) = (layouts, arrangements, revision);
        self.refresh_tooltip_regions();
        self.paint_dirty = true;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn walk(
        &self,
        id: u32,
        parent: Rect,
        assigned: Option<Rect>,
        clip: Option<Rect>,
        inherited: usize,
        p: Option<Projection>,
        mut horizontal: f64,
        mut control_window: Option<u32>,
        mut fade_window: Option<u32>,
        mut tooltip_source: Option<u32>,
        animated_motion: bool,
        parent_enabled: bool,
        path: &mut Vec<(f64, usize)>,
        planes: &mut LayoutPlanes,
        resolved: &mut BTreeMap<u32, ResolvedWindow>,
        arrangements: &mut BTreeMap<u32, Arrangement>,
        depth: usize,
    ) -> Result<()> {
        if depth > 128 {
            return Err("UI layout depth".into());
        }
        let n = &self.nodes[&id];
        if n.hidden() {
            return Ok(());
        }
        let enabled = parent_enabled && n.a("enable") != Some("false");
        if n.kind == "ControlWindow" && n.a("nativeControlStartMs").is_some() {
            control_window = Some(id);
        }
        if self.fade_starts.contains_key(&id) {
            fade_window = Some(id);
        }
        horizontal += n.presentation.layout.horizontal;

        let (parent, clip, p) = Self::project_parent(n, parent, assigned, clip, p)?;
        let plane = Self::paint_plane(n, inherited);
        let Some(r) = self.place_window(id, n, parent, assigned, resolved, &mut tooltip_source)?
        else {
            return Ok(());
        };
        let WindowGeometry {
            rect: r,
            clip,
            projection: p,
            animated_motion,
        } = Self::transform_window(n, r, clip, p, animated_motion)?;
        let ChildLayout {
            rect: r,
            client,
            children,
            arranged,
            arrangement,
        } = self.arrange_children(id, n, parent, assigned, r)?;

        let layout = Layout {
            node: id,
            control_window,
            fade_window,
            tooltip_source,
            rect: r,
            clip,
            projection: p,
            horizontal,
            plane,
            animated_motion,
        };
        Self::record_layout(layout, enabled, path, planes, resolved)?;
        if let Some(a) = &arrangement {
            arrangements.insert(id, a.clone());
        }
        let overflowing = arrangement.as_ref().is_some_and(|a| a.max_scroll > 0.);
        let rigid = arrangement
            .as_ref()
            .and_then(|a| a.rigid_visibility.as_ref());
        let scroll = rigid.map_or(n.presentation.layout.scroll, |_| 0.);
        let show_chrome =
            overflowing || (n.is("forceScrollVisible") && !n.is("hideScrollAtNoScrollableArea"));
        for (child_index, child) in children.into_iter().enumerate() {
            let node = &self.nodes[&child];
            if node.a("layoutRole") == Some("chrome") && !show_chrome {
                continue;
            }
            let index = arranged.iter().position(|id| *id == child);
            if index.is_some_and(|i| rigid.is_some_and(|visible| !visible[i])) {
                continue;
            }
            let placement = arrangement.as_ref().and_then(|a| {
                index.and_then(|i| {
                    a.children.get(i).map(|r| Rect {
                        x: client.x + r.x - if a.vertical { 0. } else { scroll },
                        y: client.y + r.y - if a.vertical { scroll } else { 0. },
                        ..*r
                    })
                })
            });
            let placement = self.place_scrollbar_or_menu(n, child, node, r, client, placement)?;
            let next_clip = Self::child_clip(n, node, client, arrangement.as_ref(), clip);
            let bias = node.n("depthBias", 0.);
            if !bias.is_finite() {
                return Err("Invalid UI depthBias".into());
            }
            path.push((if bias == 0. { 0. } else { bias }, child_index));
            let walk_result = self.walk(
                child,
                client,
                placement,
                next_clip,
                plane,
                p,
                horizontal,
                control_window,
                fade_window,
                tooltip_source,
                animated_motion,
                enabled,
                path,
                planes,
                resolved,
                arrangements,
                depth + 1,
            );
            path.pop();
            walk_result?;
        }
        Ok(())
    }

    fn project_parent(
        n: &Node,
        mut parent: Rect,
        assigned: Option<Rect>,
        mut clip: Option<Rect>,
        mut p: Option<Projection>,
    ) -> Result<(Rect, Option<Rect>, Option<Projection>)> {
        if let Some(reference) = n.presentation.layout.coordinate {
            let value = reference.dimension;
            let dimension = if reference.vertical {
                parent.h
            } else {
                parent.w
            };
            if p.is_some() || assigned.is_some() || value <= 0. || dimension <= 0. {
                return Err("Invalid or repeated UI coordinate space".into());
            }
            let s = dimension / value;
            let retained = reference.anchor_at_bottom_right;
            let x = parent.x + if retained { parent.w } else { 0. };
            let y = parent.y + if retained { parent.h } else { 0. };
            let next = Projection {
                sx: s,
                sy: s,
                ox: x * (1. - s),
                oy: y * (1. - s),
            }
            .valid()?;
            clip = clip.map(|c| next.source(c));
            p = Some(next);
            if !retained {
                parent.w /= s;
                parent.h /= s;
            }
        }
        Ok((parent, clip, p))
    }

    fn paint_plane(n: &Node, inherited: usize) -> usize {
        match n.a("paintLayer") {
            Some("overlay") => 2,
            Some("foreground") => inherited.max(1),
            _ => {
                if n.kind == "ToolTipWindow" && n.a("zbufTest") == Some("false") {
                    2
                } else if crate::tree_source::selected_tab(n) {
                    inherited.max(1)
                } else {
                    inherited
                }
            }
        }
    }

    fn place_window(
        &self,
        id: u32,
        n: &Node,
        parent: Rect,
        assigned: Option<Rect>,
        resolved: &BTreeMap<u32, ResolvedWindow>,
        tooltip_source: &mut Option<u32>,
    ) -> Result<Option<Rect>> {
        let mut r = if let Some(a) = assigned {
            a
        } else {
            self.intrinsic(id, parent, 0)?
        };
        let c = &n.presentation.constraints;
        if c.fill {
            r = parent
        }
        if let Some([x, y]) = c.position {
            r.x = parent.x + x;
            r.y = parent.y + y;
        }
        if n.is("nativeRelativeHoverLabel") {
            // TooltipInterfaceLayer sizes the label first. A nonzero
            // altRelativePos overrides the measured placement.
            let owner = n.presentation.hover_state_source;
            let Some(origin) = resolved.get(&owner).filter(|window| window.enabled) else {
                return Ok(None);
            };
            *tooltip_source = Some(owner);
            if n.kind == "ToolTipWindow" && n.a("regPos") == Some("right") {
                r.x = origin.rect.x + origin.rect.w * 0.5 - r.w;
                r.y = origin.rect.y - r.h;
            } else {
                let offset = n.nums("altRelativePos", "0 0")?;
                require(&offset, 2)?;
                let leg = n
                    .children
                    .first()
                    .filter(|child| self.nodes[child].a("name") == Some("leg"))
                    .map(|child| self.intrinsic(*child, r, 0).map(|rect| rect.h))
                    .transpose()?
                    .unwrap_or(0.);
                (r.x, r.y) = hover_label_position(
                    origin.screen,
                    r,
                    &offset,
                    n.presentation.text.display.encode_utf16().count(),
                    leg,
                    self.frame[0],
                );
            }
        }
        r = self.place_relative_window(id, n, parent, r, resolved)?;
        // Translate the placed window so anchoring cannot discard its offset.
        if let Some([x, y]) = c.offset {
            r.x += x;
            r.y += y;
        }
        Ok(Some(r))
    }

    fn place_relative_window(
        &self,
        id: u32,
        n: &Node,
        parent: Rect,
        mut r: Rect,
        resolved: &BTreeMap<u32, ResolvedWindow>,
    ) -> Result<Rect> {
        let c = &n.presentation.constraints;
        if let Some(popover) = &c.popover {
            let a = resolved
                .get(&popover.target)
                .ok_or("UI popover anchor must precede child")?
                .rect;
            let gap = popover.gap;
            let left = a.x - r.w - gap;
            let right = a.x + a.w + gap;
            let x = if popover.prefer_right && right + r.w <= self.frame[0] {
                right
            } else if left >= 0. {
                left
            } else if right + r.w <= self.frame[0] {
                right
            } else {
                0.
            };
            r.x = clamp(x, 0., self.frame[0] - r.w);
            r.y = clamp(a.y, 0., self.frame[1] - r.h);
        }
        if let Some(t) = &c.tooltip {
            r.x = clamp(t.point[0] + t.offset[0], 0., self.frame[0] - r.w);
            r.y = clamp(
                t.point[1] + t.offset[1] - if t.above { r.h } else { 0. },
                0.,
                self.frame[1] - r.h,
            );
        }
        if let Some(row) = &c.row {
            let visible = row
                .items
                .iter()
                .filter(|v| {
                    self.nodes
                        .get(&v.id)
                        .is_some_and(|n| n.a("visible") != Some("false"))
                })
                .collect::<Vec<_>>();
            let index = visible
                .iter()
                .position(|v| v.authored_id == id as f64)
                .ok_or("Invalid UI command row")?;
            let value = row
                .positions
                .get(visible.len() - 1)
                .and_then(|row| row.get(index))
                .copied()
                .flatten()
                .ok_or("Missing UI command row position")?;
            r.x = parent.x + value;
        }
        if let Some(anchor) = &c.anchor {
            let target = anchor.target;
            let a = resolved
                .get(&target)
                .ok_or("UI anchor must precede child")?
                .rect;
            let above = anchor.edge == AnchorEdge::Above;
            r = if anchor.edge == AnchorEdge::Gutter {
                Rect {
                    x: parent.x,
                    y: a.y,
                    w: a.x - parent.x,
                    h: a.h,
                }
            } else {
                Rect {
                    x: a.x
                        + if n.s("align", "").contains("hcenter") {
                            ((a.w - r.w) / 2.).floor()
                        } else {
                            0.
                        },
                    y: if above { a.y - r.h } else { a.y + a.h },
                    ..r
                }
            };
            if n.is("nativePopupMenu") {
                let origin = self.nodes[&target].client(a);
                let adjust = n.nums("adjustLeftTop", "")?;
                require(&adjust, 2)?;
                r.x = origin.x + adjust[0];
                r.y = origin.y - r.h + adjust[1];
            }
        }
        Ok(r)
    }

    fn transform_window(
        n: &Node,
        mut r: Rect,
        mut clip: Option<Rect>,
        mut p: Option<Projection>,
        mut animated_motion: bool,
    ) -> Result<WindowGeometry> {
        if let Some(motion) = &n.motion {
            if motion.clip {
                clip = Some(clip.map_or(r, |c| c.intersect(r)));
            }
            let [ox, oy] = motion.offset;
            r.x += ox;
            r.y += oy;
            if ox != 0. || oy != 0. {
                animated_motion = true;
            }
            if let Some([sx, sy]) = motion.scale {
                let display = clip.map(|c| p.map_or(c, |p| p.display(c)));
                let old = p.unwrap_or(Projection {
                    sx: 1.,
                    sy: 1.,
                    ox: 0.,
                    oy: 0.,
                });
                if sx != 1. || sy != 1. {
                    animated_motion = true;
                }
                let next = Projection {
                    sx: old.sx * sx,
                    sy: old.sy * sy,
                    ox: old.ox + old.sx * r.x * (1. - sx),
                    oy: old.oy + old.sy * r.y * (1. - sy),
                }
                .valid()?;
                clip = display.map(|c| next.source(c));
                p = Some(next);
            }
        }
        // The authored selected edge extension is applied after flow placement.
        // It must not widen the measured tab or move its siblings on selection.
        if n.is("selected") {
            if let Some([left, top, right, bottom]) = n.text_tab_edges()? {
                r = Rect {
                    x: r.x + left,
                    y: r.y + top,
                    w: r.w + right - left,
                    h: r.h + bottom - top,
                };
                if r.w < 0. || r.h < 0. {
                    return Err("Invalid selected text tab extent".into());
                }
            }
        }
        if let Some([x, y, s]) = n.animation.tab {
            let display = clip.map(|c| p.map_or(c, |p| p.display(c)));
            let old = p.unwrap_or(Projection {
                sx: 1.,
                sy: 1.,
                ox: 0.,
                oy: 0.,
            });
            let next = Projection {
                sx: old.sx * s,
                sy: old.sy * s,
                ox: old.ox + old.sx * (r.x * (1. - s) + x),
                oy: old.oy + old.sy * (r.y * (1. - s) + y),
            }
            .valid()?;
            clip = display.map(|c| next.source(c));
            p = Some(next);
        }
        Ok(WindowGeometry {
            rect: r,
            clip,
            projection: p,
            animated_motion,
        })
    }

    fn arrange_children(
        &self,
        id: u32,
        n: &Node,
        parent: Rect,
        assigned: Option<Rect>,
        mut r: Rect,
    ) -> Result<ChildLayout> {
        let mut client = n.client(r);
        let menu_child = self.menu_child(id);
        let children = n
            .children
            .iter()
            .copied()
            .filter(|child| {
                !self.nodes[child].hidden() && (menu_child != Some(*child) || self.open_menu == id)
            })
            .collect::<Vec<_>>();
        let arranged = if let Some(ids) = &n.presentation.layout.flow.children {
            ids.iter()
                .copied()
                .filter(|id| children.contains(id) && !self.nodes[id].dialect.static_child)
                .collect::<Vec<_>>()
        } else {
            children
                .iter()
                .copied()
                .filter(|id| {
                    self.nodes[id].a("layoutRole") != Some("chrome")
                        && !self.nodes[id].dialect.static_child
                })
                .collect::<Vec<_>>()
        };
        let sizes = arranged
            .iter()
            .map(|id| {
                self.intrinsic(
                    *id,
                    Rect {
                        x: 0.,
                        y: 0.,
                        ..client
                    },
                    0,
                )
            })
            .collect::<Result<Vec<_>>>()?;
        let arrangement = self.arrange(n, client, &arranged, &sizes)?;
        if let Some(a) = &arrangement {
            (r, client) = self.fit_grid(n, parent, assigned, (r, client), &children, a)?;
        }
        Ok(ChildLayout {
            rect: r,
            client,
            children,
            arranged,
            arrangement,
        })
    }

    fn fit_grid(
        &self,
        n: &Node,
        parent: Rect,
        assigned: Option<Rect>,
        (mut r, mut client): (Rect, Rect),
        children: &[u32],
        a: &Arrangement,
    ) -> Result<(Rect, Rect)> {
        let c = &n.presentation.constraints;
        if layout_class(&n.kind) == LayoutClass::Grid || n.kind == "NativeTrackDifficulty" {
            if n.kind == "NativeTrackDifficulty" {
                r.x = a.rect.x;
                r.y = a.rect.y;
            }
            r.w = a.rect.w + r.w - client.w;
            r.h = a.rect.h + r.h - client.h;
            client = n.client(r);
            if n.is("fitGridHeader") {
                // Reserve space for authored negative offsets, including Skip
                // captions that do not participate in the grid's card sizing.
                let mut top = a.children.iter().map(|card| card.y).fold(0., min);
                for child in children
                    .iter()
                    .filter(|child| self.nodes[child].dialect.static_child)
                {
                    top = min(top, self.intrinsic(*child, client, 0)?.y - client.y);
                }
                r.h -= top;
                client.y -= top;
            }
            if layout_class(&n.kind) == LayoutClass::Grid
                && assigned.is_none()
                && !c.fill
                && c.position.is_none()
                && c.anchor.is_none()
                && c.popover.is_none()
                && c.tooltip.is_none()
                && c.row.is_none()
                && n.a("align").is_some()
            {
                // GridSelector resizes its window to the arranged card bounds;
                // re-evaluate alignment (e.g. align="hcenter") against the parent
                // so cards stay centered when their extent differs from the
                // template placeholder windowRect.
                let before = self.window(n, parent, [None, None])?;
                let after = self.window(n, parent, [Some(r.w), Some(r.h)])?;
                let dx = after.x - before.x;
                let dy = after.y - before.y;
                r.x += dx;
                r.y += dy;
                client.x += dx;
                client.y += dy;
            }
        }
        Ok((r, client))
    }

    fn record_layout(
        layout: Layout,
        enabled: bool,
        path: &[(f64, usize)],
        planes: &mut LayoutPlanes,
        resolved: &mut BTreeMap<u32, ResolvedWindow>,
    ) -> Result<()> {
        let Layout {
            node: id,
            rect: r,
            clip,
            projection: p,
            horizontal,
            plane,
            ..
        } = layout;
        if r.array().iter().any(|n| !n.is_finite())
            || !horizontal.is_finite()
            || clip.is_some_and(|r| r.array().iter().any(|n| !n.is_finite()))
        {
            return Err("Non-finite UI layout result".into());
        }
        let mut screen = p.map_or(r, |projection| projection.display(r));
        screen.x += horizontal;
        resolved.insert(
            id,
            ResolvedWindow {
                rect: r,
                screen,
                enabled,
            },
        );
        if clip.is_none_or(|c| {
            let i = r.intersect(c);
            i.w != 0. && i.h != 0.
        }) {
            planes[plane].push((path.to_vec(), layout));
        }
        Ok(())
    }

    fn place_scrollbar_or_menu(
        &self,
        n: &Node,
        child: u32,
        node: &Node,
        r: Rect,
        client: Rect,
        mut placement: Option<Rect>,
    ) -> Result<Option<Rect>> {
        if n.kind == "ScrollBar" {
            placement = Some(
                self.scrollbar(n, r)?
                    .get(node.s("scrollPart", ""))
                    .copied()
                    .ok_or("Missing UI scrollbar part")?,
            );
        }
        if n.kind == "MenuButton"
            && n.a("menuName")
                .is_some_and(|name| node.a("name") == Some(name))
        {
            let v = n.nums("menuLeftTop", "")?;
            require(&v, 2)?;
            let mut a = self.intrinsic(child, client, 0)?;
            a.x = client.x + r.w + v[0];
            a.y = client.y + v[1];
            placement = Some(a);
        }
        Ok(placement)
    }

    fn child_clip(
        n: &Node,
        node: &Node,
        client: Rect,
        arrangement: Option<&Arrangement>,
        clip: Option<Rect>,
    ) -> Option<Rect> {
        let static_child = node.dialect.static_child;
        let view = if static_child || node.a("layoutRole") == Some("chrome") {
            client
        } else {
            arrangement.and_then(|a| a.view).unwrap_or(client)
        };
        if (!static_child && arrangement.is_some_and(|a| a.scrollable)) || n.is("clipChildren") {
            Some(clip.map_or(view, |c| c.intersect(view)))
        } else {
            clip
        }
    }
}

// Retain the open popup on a direct path between its visible area and the
// button. The convex hull excludes the unused corners of a bounding box.
fn menu_corridor(button: Rect, menu: Rect, point: [f64; 2]) -> bool {
    let corners = |rect: Rect| {
        [
            [rect.x, rect.y],
            [rect.x + rect.w, rect.y],
            [rect.x + rect.w, rect.y + rect.h],
            [rect.x, rect.y + rect.h],
        ]
    };
    let [a, b, c, d] = corners(button);
    let [e, f, g, h] = corners(menu);
    let mut points = [a, b, c, d, e, f, g, h];
    points.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    let cross = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| {
        (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
    };
    let mut hull = Vec::with_capacity(16);
    for pass in [
        points,
        std::array::from_fn(|index| points[points.len() - 1 - index]),
    ] {
        let start = hull.len();
        for point in pass {
            while hull.len() >= start + 2
                && cross(hull[hull.len() - 2], hull[hull.len() - 1], point) <= 0.
            {
                hull.pop();
            }
            hull.push(point);
        }
        hull.pop();
    }
    hull.len() >= 3
        && hull
            .iter()
            .zip(hull.iter().cycle().skip(1))
            .all(|(&a, &b)| cross(a, b, point) >= 0.)
}

pub fn menu(
    world: &mut World,
    handle: u32,
    op: u32,
    button: u32,
    x: f64,
    y: f64,
) -> Result<Vec<u32>> {
    if !x.is_finite() || !y.is_finite() {
        return Err("Invalid UI menu pointer".into());
    }
    let e = entity(world, handle)?;
    let tree = world.get::<Tree>(e).unwrap();
    let current = tree.open_menu;
    let target = |id| {
        let child = tree.menu_child(id)?;
        if tree.nodes[&id].a("enable") == Some("false") || tree.nodes[&child].hidden() {
            return None;
        }
        tree.layouts
            .iter()
            .rev()
            .find(|layout| layout.node == id)
            .map(|layout| (child, screen_rect(layout)))
    };
    let active = target(current);
    let click_mode = active.is_some() && tree.nodes[&current].a("foldType") == Some("click");
    // Menu fold dispatch toggles the named window and separates click mode
    // from mouse-on hover mode. Hover menus stay open for a 300ms grace window
    // after the pointer leaves the button or menu before folding.
    const MENU_HOVER_GRACE_MS: f64 = 300.0;
    let now = tree.frame_time;
    let (next, leave_at) = match op {
        0 => tree
            .layouts
            .iter()
            .rev()
            .find(|row| {
                target(row.node).is_some_and(|(_, rect)| rect.contains(x, y))
                    && tree.nodes[&row.node].a("foldType") != Some("click")
            })
            .map_or_else(
                || {
                    if click_mode {
                        (current, None)
                    } else if let Some((child, rect)) = active {
                        let inside = rect.contains(x, y)
                            || tree
                                .layouts
                                .iter()
                                .find(|row| row.node == child)
                                .is_some_and(|row| {
                                    let menu_rect = screen_rect(row);
                                    menu_rect.contains(x, y)
                                        || menu_corridor(rect, menu_rect, [x, y])
                                });
                        if inside {
                            (current, None)
                        } else {
                            let since = tree.menu_leave_at.unwrap_or(now);
                            if now - since >= MENU_HOVER_GRACE_MS {
                                (0, None)
                            } else {
                                (current, Some(since))
                            }
                        }
                    } else {
                        (0, None)
                    }
                },
                |row| (row.node, None),
            ),
        1 if target(button).is_some() => {
            if button == current && click_mode {
                (0, None)
            } else {
                (button, None)
            }
        }
        1 | 3 => (0, None),
        2 if click_mode => (current, None),
        2 => {
            if current != 0 && active.is_some() {
                let since = tree.menu_leave_at.unwrap_or(now);
                if now - since >= MENU_HOVER_GRACE_MS {
                    (0, None)
                } else {
                    (current, Some(since))
                }
            } else {
                (0, None)
            }
        }
        4 => {
            if current != 0 && !click_mode {
                if let Some(since) = tree.menu_leave_at {
                    if now - since >= MENU_HOVER_GRACE_MS {
                        (0, None)
                    } else {
                        (current, Some(since))
                    }
                } else {
                    (current, None)
                }
            } else {
                (current, None)
            }
        }
        _ => return Err("Unknown UI menu operation".into()),
    };
    let revision = tree.revision;
    if next == current && leave_at == tree.menu_leave_at {
        return Ok(vec![current, revision]);
    }
    if next == current {
        world.get_mut::<Tree>(e).unwrap().menu_leave_at = leave_at;
        return Ok(vec![current, revision]);
    }
    let mut staged = tree.clone();
    staged.open_menu = next;
    staged.menu_leave_at = leave_at;
    staged.relayout()?;
    staged.paint_dirty = true;
    let revision = staged.revision;
    world.entity_mut(e).insert(staged);
    Ok(vec![next, revision])
}
