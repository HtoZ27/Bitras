//! `frame::Backend` implementation (split from
//! `geometry.rs`, WP-19 pure move).

use super::*;

impl iced_graphics::geometry::frame::Backend for Frame {
    type Geometry = Geometry;

    fn width(&self) -> f32 {
        self.clip_root.width
    }

    fn height(&self) -> f32 {
        self.clip_root.height
    }

    fn size(&self) -> Size {
        self.clip_root.size()
    }

    fn center(&self) -> Point {
        Point::new(self.clip_root.width / 2.0, self.clip_root.height / 2.0)
    }

    fn push_transform(&mut self) {
        self.stack.push(self.transform);
    }

    fn pop_transform(&mut self) {
        // Underflow (a malformed widget pairing pushes/pops unevenly)
        // is a no-op, never a panic: a broken widget must not take
        // down the host application mid-frame.
        if let Some(previous) = self.stack.pop() {
            self.transform = previous;
        }
    }

    fn translate(&mut self, translation: Vector) {
        self.transform = compose_transform(
            Some(self.transform),
            [
                1.0,
                0.0,
                0.0,
                0.0, //
                0.0,
                1.0,
                0.0,
                0.0, //
                0.0,
                0.0,
                1.0,
                0.0, //
                translation.x,
                translation.y,
                0.0,
                1.0,
            ],
        );
    }

    fn rotate(&mut self, angle: impl Into<Radians>) {
        let a = angle.into().0;
        let (s, c) = a.sin_cos();
        // Screen-space rotation (y down): positive angles rotate clockwise.
        self.transform = compose_transform(
            Some(self.transform),
            [
                c, s, 0.0, 0.0, //
                -s, c, 0.0, 0.0, //
                0.0, 0.0, 1.0, 0.0, //
                0.0, 0.0, 0.0, 1.0,
            ],
        );
    }

    fn scale(&mut self, scale: f32) {
        self.scale_nonuniform(Vector::new(scale, scale));
    }

    fn scale_nonuniform(&mut self, scale: impl Into<Vector>) {
        let scale = scale.into();
        self.transform = compose_transform(
            Some(self.transform),
            [
                scale.x, 0.0, 0.0, 0.0, //
                0.0, scale.y, 0.0, 0.0, //
                0.0, 0.0, 1.0, 0.0, //
                0.0, 0.0, 0.0, 1.0,
            ],
        );
    }

    fn draft(&mut self, clip_bounds: Rectangle) -> Self {
        Self::new_root(clip_bounds)
    }

    fn paste(&mut self, frame: Self) {
        let clip = to_bitras_rect(frame.clip_root);
        for mut item in frame.items {
            let merged = match item.clip() {
                Some(existing) => existing.intersect(clip),
                None => Some(clip),
            };
            // An item clipped to nothing contributes nothing.
            let Some(merged) = merged else { continue };
            *item.clip_mut() = Some(merged);
            self.items.push(item);
        }
    }

    fn fill(&mut self, path: &Path, fill: impl Into<Fill>) {
        let fill = fill.into();
        let Some(paint) = style_to_fill(&fill.style) else {
            return;
        };
        self.push_path_node(
            path_to_path2d(path),
            Some(paint),
            None,
            fill_rule(fill.rule),
        );
    }

    fn fill_rectangle(&mut self, top_left: Point, size: Size, fill: impl Into<Fill>) {
        self.fill(&Path::rectangle(top_left, size), fill)
    }

    fn stroke<'a>(&mut self, path: &Path, stroke: impl Into<geometry::Stroke<'a>>) {
        let stroke = stroke.into();
        let Some(color) = solid_color(&stroke.style) else {
            return;
        };
        if color.a == 0.0 || stroke.width.max(0.0) == 0.0 {
            return;
        }
        self.push_path_node(
            path_to_path2d(path),
            None,
            Some(path_stroke_from(color, &stroke)),
            ClipRule::NonZero,
        );
    }

    fn stroke_rectangle<'a>(
        &mut self,
        top_left: Point,
        size: Size,
        stroke: impl Into<geometry::Stroke<'a>>,
    ) {
        self.stroke(&Path::rectangle(top_left, size), stroke)
    }

    fn fill_text(&mut self, text: impl Into<geometry::Text>) {
        let text = text.into();
        if text.color.a == 0.0 {
            return;
        }
        let clip = Some(self.current_clip());
        if let Some(node) = canvas_text_node(&text, self.node_transform(), clip) {
            self.items.push(DrawItem::Node(Box::new(node)));
            return;
        }
        let transform = self.node_transform();
        let mut items = Vec::new();
        text.draw_with(|path, color| {
            items.push(DrawItem::Node(Box::new(Node {
                transform,
                opacity: 1.0,
                clip,
                clip_path: None,
                mask_filter: None,
                kind: NodeKind::Path(PathNode {
                    path: path_to_path2d(&path),
                    fill: Some(bitras_core::scene::Fill::Color(to_bitras_color(color))),
                    stroke: None,
                    fill_rule: ClipRule::NonZero,
                }),
            })));
        });
        self.items.extend(items);
    }

    fn stroke_text<'a>(
        &mut self,
        text: impl Into<geometry::Text>,
        stroke: impl Into<geometry::Stroke<'a>>,
    ) {
        let text = text.into();
        let stroke = stroke.into();
        let Some(color) = solid_color(&stroke.style) else {
            return;
        };
        if color.a == 0.0 || stroke.width.max(0.0) == 0.0 {
            return;
        }
        let stroke_style = path_stroke_from(color, &stroke);
        let transform = self.node_transform();
        let clip = Some(self.current_clip());
        let mut items = Vec::new();
        text.draw_with(|path, _| {
            items.push(DrawItem::Node(Box::new(Node {
                transform,
                opacity: 1.0,
                clip,
                clip_path: None,
                mask_filter: None,
                kind: NodeKind::Path(PathNode {
                    path: path_to_path2d(&path),
                    fill: None,
                    stroke: Some(stroke_style.clone()),
                    fill_rule: ClipRule::NonZero,
                }),
            })));
        });
        self.items.extend(items);
    }

    fn draw_image(&mut self, bounds: Rectangle, image: impl Into<Image>) {
        self.items.push(DrawItem::Image {
            image: image.into(),
            bounds,
            transform: self.node_transform(),
            clip: Some(self.current_clip()),
        });
    }

    fn draw_svg(&mut self, bounds: Rectangle, svg: impl Into<Svg>) {
        self.items.push(DrawItem::Svg {
            svg: svg.into(),
            bounds,
            transform: self.node_transform(),
            clip: Some(self.current_clip()),
        });
    }

    fn into_geometry(self) -> Geometry {
        Geometry {
            items: self.items.into(),
            clip_bounds: self.clip_root,
        }
    }
}
