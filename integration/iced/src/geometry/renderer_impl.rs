//! `geometry::Renderer` implementation (split from
//! `geometry.rs`, WP-19 pure move).

use super::*;

impl geometry::Renderer for BitrasRenderer {
    type Geometry = Geometry;
    type Frame = Frame;

    fn new_frame(&self, bounds: Rectangle) -> Self::Frame {
        Frame::new_root(bounds)
    }

    fn draw_geometry(&mut self, geometry: Geometry) {
        // The frame records geometry in its own root space; `outer` maps
        // that space into screen space (it carries the widget's placement
        // translation, like tiny-skia's `Item::Group(.., transformation)`).
        let outer = self.transform;
        // The root clip travels with the geometry; apply it (transformed)
        // as an additional intersection on top of each item's own clip.
        let group_clip = transformed_bounds(geometry.clip_bounds, outer);

        for item in geometry.items.iter() {
            let item_clip = item
                .clip()
                .map(|c| transformed_bounds(to_iced_rect(c), outer));
            let world_clip = match item_clip {
                Some(c) => intersect_clip(Some(group_clip), c),
                None => Some(group_clip),
            };
            // An item clipped to nothing contributes nothing.
            let Some(world_clip) = world_clip.filter(nonzero) else {
                continue;
            };
            let world_transform = compose_opt(outer, item.transform());

            match item {
                DrawItem::Node(node) => {
                    let mut node = node.clone();
                    node.transform = world_transform;
                    node.clip = Some(world_clip);
                    self.scene.add(*node);
                }
                DrawItem::Image { image, bounds, .. } => {
                    draw_image_node(
                        self,
                        image.clone(),
                        *bounds,
                        world_transform,
                        Some(world_clip),
                    );
                }
                DrawItem::Svg { svg, bounds, .. } => {
                    push_svg_node(
                        self,
                        svg.clone(),
                        *bounds,
                        world_transform,
                        Some(world_clip),
                    );
                }
            }
        }
    }
}
