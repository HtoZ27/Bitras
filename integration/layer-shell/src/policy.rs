//! Maps [`WidgetWindowPolicy`] onto wlr-layer-shell values.
//!
//! The X11 backend lives in `bitras-native-window`; this is the Wayland half.
//! Both consume the same policy so a widget definition does not change meaning
//! between sessions. Coordinates stay in logical surface pixels: the
//! compositor applies the output scale to a layer surface.

use bitras_core::widget::{Anchor as CoreAnchor, SizePolicy, Stacking, WidgetWindowPolicy};
use bitras_native_window::{effective_region, physical_rects, InputRegion};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

/// `stacking` selects the layer.
///
/// layer-shell has four layers; unlike EWMH they are ordered by the compositor
/// and cannot be reordered by the client. Mapping is one-to-one:
/// `Background` -> wallpaper layer, `Bottom` -> below normal windows,
/// `Top` -> above normal windows, `Overlay` -> above everything (including
/// other top panels).
pub fn layer(stacking: Stacking) -> Layer {
    match stacking {
        Stacking::Background => Layer::Background,
        Stacking::Bottom => Layer::Bottom,
        Stacking::Top => Layer::Top,
        Stacking::Overlay => Layer::Overlay,
    }
}

/// Nine-point anchor translation.
///
/// `Custom` has no layer-shell equivalent (there is no absolute position
/// request), so it anchors top-left and the offset is carried by the margins
/// from [`margins`].
pub fn anchor(anchor: CoreAnchor) -> Anchor {
    match anchor {
        CoreAnchor::TopLeft => Anchor::TOP | Anchor::LEFT,
        CoreAnchor::TopCenter => Anchor::TOP,
        CoreAnchor::TopRight => Anchor::TOP | Anchor::RIGHT,
        CoreAnchor::CenterLeft => Anchor::LEFT,
        CoreAnchor::Center => Anchor::empty(),
        CoreAnchor::CenterRight => Anchor::RIGHT,
        CoreAnchor::BottomLeft => Anchor::BOTTOM | Anchor::LEFT,
        CoreAnchor::BottomCenter => Anchor::BOTTOM,
        CoreAnchor::BottomRight => Anchor::BOTTOM | Anchor::RIGHT,
        CoreAnchor::Custom { .. } => Anchor::TOP | Anchor::LEFT,
    }
}

/// Margins as `(top, right, bottom, left)`, rounded to whole logical pixels.
pub fn margins(policy: &WidgetWindowPolicy) -> (i32, i32, i32, i32) {
    if let CoreAnchor::Custom { x, y } = policy.anchor {
        return (y.round() as i32, 0, 0, x.round() as i32);
    }
    (
        policy.margin.top.round() as i32,
        policy.margin.right.round() as i32,
        policy.margin.bottom.round() as i32,
        policy.margin.left.round() as i32,
    )
}

/// `exclusive_zone`: reserve thickness, `-1` for `wm_ignore`, `0` otherwise.
///
/// A positive zone asks the compositor to shrink the usable area; `-1` keeps
/// the surface out of layout entirely (it may draw under panels).
pub fn exclusive_zone(policy: &WidgetWindowPolicy) -> i32 {
    if policy.wm_ignore {
        return -1;
    }
    policy
        .reserve
        .map(|reserve| reserve.thickness.max(0.0).round() as i32)
        .unwrap_or(0)
}

/// Keyboard interactivity follows `focusable`. `None` keeps clicks working
/// while the widget never takes keyboard focus.
pub fn keyboard_interactivity(policy: &WidgetWindowPolicy) -> KeyboardInteractivity {
    if policy.focusable {
        KeyboardInteractivity::OnDemand
    } else {
        KeyboardInteractivity::None
    }
}

/// Requested surface size. `Fill` is expressed as `0x0` while anchored to both
/// edges; `Content` returns `None` because the host must first measure the tree.
pub fn size(policy: &WidgetWindowPolicy) -> Option<(u32, u32)> {
    match policy.size {
        SizePolicy::Fixed(size) => Some((
            size.width.max(0.0).round() as u32,
            size.height.max(0.0).round() as u32,
        )),
        SizePolicy::Fill => Some((0, 0)),
        SizePolicy::Content => None,
    }
}

/// Input region as layer-shell rectangles in surface-local logical pixels.
///
/// `wl_surface.set_input_region` is surface-local and scale-free, so this must
/// not reuse the X11 physical-pixel conversion. The shared planner is called
/// with scale `1.0` and only clips/rounds.
pub fn input_rects(policy: &WidgetWindowPolicy, region: &InputRegion) -> Vec<(i32, i32, i32, i32)> {
    physical_rects(region, &effective_region(policy, region), 1.0)
        .into_iter()
        .map(|rect| {
            (
                i32::from(rect.x),
                i32::from(rect.y),
                i32::from(rect.width),
                i32::from(rect.height),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use bitras_core::geometry::Rect;
    use bitras_core::widget::Edge;
    use bitras_core::widget::{Edges, PointerPolicy, Reserve, Size};

    fn policy(pointer: PointerPolicy) -> WidgetWindowPolicy {
        WidgetWindowPolicy {
            pointer,
            ..WidgetWindowPolicy::default()
        }
    }

    #[test]
    fn stacking_maps_to_all_four_layers() {
        assert_eq!(layer(Stacking::Background), Layer::Background);
        assert_eq!(layer(Stacking::Bottom), Layer::Bottom);
        assert_eq!(layer(Stacking::Top), Layer::Top);
        assert_eq!(layer(Stacking::Overlay), Layer::Overlay);
    }

    #[test]
    fn nine_point_anchors_map() {
        assert_eq!(anchor(CoreAnchor::TopRight), Anchor::TOP | Anchor::RIGHT);
        assert_eq!(anchor(CoreAnchor::Center), Anchor::empty());
        assert_eq!(
            anchor(CoreAnchor::BottomLeft),
            Anchor::BOTTOM | Anchor::LEFT
        );
    }

    #[test]
    fn reserve_rounds_and_wm_ignore_disables_zone() {
        let plain = policy(PointerPolicy::Widgets);
        assert_eq!(exclusive_zone(&plain), 0);

        let mut reserved = plain.clone();
        reserved.reserve = Some(Reserve::new(Edge::Top, 44.4));
        assert_eq!(exclusive_zone(&reserved), 44);

        let mut ignored = plain;
        ignored.wm_ignore = true;
        assert_eq!(exclusive_zone(&ignored), -1);
    }

    #[test]
    fn fixed_fill_and_content_sizes() {
        let mut fixed = policy(PointerPolicy::Widgets);
        fixed.size = SizePolicy::Fixed(Size::new(260.4, 660.4));
        assert_eq!(size(&fixed), Some((260, 660)));

        fixed.size = SizePolicy::Fill;
        assert_eq!(size(&fixed), Some((0, 0)));

        fixed.size = SizePolicy::Content;
        assert_eq!(size(&fixed), None);
    }

    #[test]
    fn input_rects_are_logical_and_clipped() {
        let region = InputRegion::new(
            260.0,
            660.0,
            vec![
                Rect::new(10.0, 531.5, 21.4, 32.4),
                Rect::new(37.4, 531.5, 50.0, 32.4),
                Rect::new(-5.0, -5.0, 4.0, 4.0),
            ],
        );
        assert_eq!(
            input_rects(&policy(PointerPolicy::Widgets), &region),
            vec![(10, 531, 22, 33), (37, 531, 51, 33)]
        );
        assert!(input_rects(&policy(PointerPolicy::None), &region).is_empty());
        assert_eq!(
            input_rects(&policy(PointerPolicy::Full), &region),
            vec![(0, 0, 260, 660)]
        );
    }

    #[test]
    fn margins_follow_the_anchor() {
        let mut policy = policy(PointerPolicy::Widgets);
        policy.margin = Edges {
            top: 44.4,
            right: 21.6,
            bottom: 0.0,
            left: 0.0,
        };
        assert_eq!(margins(&policy), (44, 22, 0, 0));

        policy.anchor = CoreAnchor::Custom { x: 12.4, y: 30.6 };
        assert_eq!(margins(&policy), (31, 0, 0, 12));
    }
}
