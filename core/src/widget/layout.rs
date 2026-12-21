//! Measure (bottom-up) and arrange (top-down), following Raven's two-pass
//! model. The only external input is text measurement; everything else is pure
//! tree math.

use crate::geometry::Rect;

use super::{Align, Size, Slot, Visibility, WidgetId, WidgetKind, WidgetTree};

/// Text measurement supplied by the host (cosmic-text in the engine, the
/// iced paragraph engine in a surface, a deterministic mock in tests).
pub trait TextMetrics {
    /// Natural size of `text`, wrapped at `max_width` when it is finite.
    fn measure(
        &mut self,
        text: &str,
        font: &crate::resources::handle::FontDescriptor,
        size: f32,
        max_width: Option<f32>,
    ) -> Size;
}

impl WidgetTree {
    /// Run both passes against `viewport` and return the root's desired size.
    ///
    /// A clean subtree returns its cached desired size; a node whose size did
    /// not change keeps its whole arrangement (Raven's invalidation rule).
    pub fn layout(&mut self, viewport: Rect, metrics: &mut dyn TextMetrics) -> Size {
        let available = Size::new(viewport.width.max(0.0), viewport.height.max(0.0));
        let desired = self.measure_node(self.root, available, metrics);
        let root_rect = Rect::new(viewport.x, viewport.y, available.width, available.height);
        self.arrange_node(self.root, root_rect);
        desired
    }

    /// Desired size of the root from the last measure pass.
    pub fn desired_size(&self) -> Size {
        self.get(self.root)
            .map(|node| node.desired)
            .unwrap_or(Size::ZERO)
    }

    fn measure_node(
        &mut self,
        id: WidgetId,
        available: Size,
        metrics: &mut dyn TextMetrics,
    ) -> Size {
        let Some(node) = self.get(id) else {
            return Size::ZERO;
        };

        if node.visibility == Visibility::Collapsed {
            if let Some(node) = self.get_mut(id) {
                node.desired = Size::ZERO;
                node.measure_dirty = false;
                node.arrange_dirty = true;
                node.measured = true;
                node.measured_available = available;
            }
            return Size::ZERO;
        }
        // B8#4/R-036: the cache is only valid for the available size
        // it was measured at (wrapping text remeasures on resize).
        if node.measured && !node.measure_dirty && node.measured_available == available {
            return node.desired;
        }

        let kind = node.kind.clone();
        let padding = node.padding;
        let gap = node.gap.max(0.0);
        let children = node.children.clone();
        let available = Size::new(available.width.max(0.0), available.height.max(0.0));
        let content = Size::new(
            (available.width - padding.horizontal()).max(0.0),
            (available.height - padding.vertical()).max(0.0),
        );

        if let Some(node) = self.get_mut(id) {
            node.measure_dirty = false;
        }

        let content_desired = match &kind {
            WidgetKind::Container => self.measure_container(&children, content, metrics),
            WidgetKind::Row => self.measure_sequence(&children, content, gap, true, metrics),
            WidgetKind::Column => self.measure_sequence(&children, content, gap, false, metrics),
            WidgetKind::Stack => self.measure_stack(&children, content, metrics),
            WidgetKind::Label(spec) => {
                let max_width = if spec.wrap && content.width.is_finite() {
                    Some(content.width)
                } else {
                    None
                };
                metrics.measure(&spec.text, &spec.font, spec.size, max_width)
            }
            WidgetKind::Bar(spec) => {
                let width = if content.width.is_finite() && content.width > 0.0 {
                    content.width.min(160.0)
                } else {
                    160.0
                };
                Size::new(width, spec.height.max(1.0))
            }
            WidgetKind::Dot(spec) => Size::new(spec.diameter.max(1.0), spec.diameter.max(1.0)),
            WidgetKind::Separator(spec) => Size::new(1.0, spec.thickness.max(1.0)),
            WidgetKind::Spacer => Size::ZERO,
            WidgetKind::Button(spec) => {
                let max_width = if spec.wrap && content.width.is_finite() {
                    Some(content.width)
                } else {
                    None
                };
                metrics.measure(&spec.text, &spec.font, spec.size, max_width)
            }
        };

        let desired = Size::new(
            content_desired.width + padding.horizontal(),
            content_desired.height + padding.vertical(),
        );

        if let Some(node) = self.get_mut(id) {
            node.desired = desired;
            node.measured = true;
            node.measured_available = available;
        }
        desired
    }

    fn measure_container(
        &mut self,
        children: &[WidgetId],
        available: Size,
        metrics: &mut dyn TextMetrics,
    ) -> Size {
        let mut desired = Size::ZERO;
        for &child in children {
            if self.is_collapsed(child) {
                continue;
            }
            let outer = self.measure_outer(child, available, metrics);
            desired = desired.max(outer);
        }
        desired
    }

    fn measure_sequence(
        &mut self,
        children: &[WidgetId],
        available: Size,
        gap: f32,
        horizontal: bool,
        metrics: &mut dyn TextMetrics,
    ) -> Size {
        let mut desired = Size::ZERO;
        let mut visible = 0usize;
        for &child in children {
            if self.is_collapsed(child) {
                continue;
            }
            let outer = self.measure_outer(child, available, metrics);
            if horizontal {
                desired.width += outer.width;
                desired.height = desired.height.max(outer.height);
            } else {
                desired.height += outer.height;
                desired.width = desired.width.max(outer.width);
            }
            visible += 1;
        }
        if visible > 1 {
            let space = gap * (visible - 1) as f32;
            if horizontal {
                desired.width += space;
            } else {
                desired.height += space;
            }
        }
        desired
    }

    fn measure_stack(
        &mut self,
        children: &[WidgetId],
        available: Size,
        metrics: &mut dyn TextMetrics,
    ) -> Size {
        let mut desired = Size::ZERO;
        for &child in children {
            if self.is_collapsed(child) {
                continue;
            }
            desired = desired.max(self.measure_outer(child, available, metrics));
        }
        desired
    }

    fn measure_outer(
        &mut self,
        child: WidgetId,
        available: Size,
        metrics: &mut dyn TextMetrics,
    ) -> Size {
        let padding = self
            .get(child)
            .map(|node| node.slot.padding)
            .unwrap_or_default();
        let desired = self.measure_node(child, available, metrics);
        Size::new(
            desired.width + padding.horizontal(),
            desired.height + padding.vertical(),
        )
    }

    fn is_collapsed(&self, id: WidgetId) -> bool {
        self.get(id)
            .map(|node| node.visibility == Visibility::Collapsed)
            .unwrap_or(true)
    }

    fn arrange_node(&mut self, id: WidgetId, rect: Rect) {
        let Some(node) = self.get(id) else { return };
        if node.visibility == Visibility::Collapsed {
            if let Some(node) = self.get_mut(id) {
                node.rect = Rect::new(rect.x, rect.y, 0.0, 0.0);
                node.arrange_dirty = false;
            }
            return;
        }

        let kind = node.kind.clone();
        let padding = node.padding;
        let gap = node.gap.max(0.0);
        let children = node.children.clone();
        let rtl = self.is_rtl(id);

        if let Some(node) = self.get_mut(id) {
            node.rect = rect;
            node.arrange_dirty = false;
        }

        let content = padding.inset(rect);
        match kind {
            WidgetKind::Container => {
                for child in children {
                    if self.is_collapsed(child) {
                        self.arrange_node(child, Rect::new(content.x, content.y, 0.0, 0.0));
                        continue;
                    }
                    let align = self.get(child).map(|n| n.slot.align).unwrap_or_default();
                    self.place_child(child, content, align, align);
                }
            }
            WidgetKind::Row => {
                self.arrange_row(&children, content, gap, rtl);
            }
            WidgetKind::Column => {
                self.arrange_column(&children, content, gap);
            }
            WidgetKind::Stack => {
                for child in children {
                    if self.is_collapsed(child) {
                        self.arrange_node(child, Rect::new(content.x, content.y, 0.0, 0.0));
                        continue;
                    }
                    self.place_child(child, content, Align::Fill, Align::Fill);
                }
            }
            WidgetKind::Label(_)
            | WidgetKind::Bar(_)
            | WidgetKind::Dot(_)
            | WidgetKind::Separator(_)
            | WidgetKind::Spacer
            | WidgetKind::Button(_) => {}
        }
    }

    fn arrange_row(&mut self, children: &[WidgetId], content: Rect, gap: f32, rtl: bool) {
        let visible: Vec<WidgetId> = children
            .iter()
            .copied()
            .filter(|child| !self.is_collapsed(*child))
            .collect();
        if visible.is_empty() {
            return;
        }
        let gaps = gap * (visible.len().saturating_sub(1)) as f32;
        let mut fixed = 0.0f32;
        let mut total_fill = 0.0f32;
        for &child in &visible {
            let (slot, kind) = self
                .get(child)
                .map(|node| (node.slot, node.kind.clone()))
                .unwrap_or((Slot::default(), WidgetKind::Spacer));
            let fill = effective_fill(&kind, slot.fill);
            if fill > 0.0 {
                total_fill += fill;
            } else {
                let padding = slot.padding;
                let desired = self
                    .get(child)
                    .map(|node| node.desired)
                    .unwrap_or(Size::ZERO);
                fixed += desired.width + padding.horizontal();
            }
        }
        let leftover = (content.width - fixed - gaps).max(0.0);

        let mut cursor = if rtl { content.right() } else { content.x };
        for &child in &visible {
            let (slot, kind) = self
                .get(child)
                .map(|node| (node.slot, node.kind.clone()))
                .unwrap_or((Slot::default(), WidgetKind::Spacer));
            let fill = effective_fill(&kind, slot.fill);
            let padding = slot.padding;
            let desired = self
                .get(child)
                .map(|node| node.desired)
                .unwrap_or(Size::ZERO);
            let outer_width = if fill > 0.0 {
                leftover * fill / total_fill.max(f32::EPSILON)
            } else {
                desired.width + padding.horizontal()
            };
            let outer_height = match slot.align {
                Align::Fill => content.height,
                _ => (desired.height + padding.vertical()).min(content.height),
            };
            let y = match slot.align {
                Align::Start | Align::Fill => content.y,
                Align::Center => content.y + (content.height - outer_height) * 0.5,
                Align::End => content.y + content.height - outer_height,
            };
            let x = if rtl {
                let x = cursor - outer_width;
                cursor -= outer_width + gap;
                x
            } else {
                let x = cursor;
                cursor += outer_width + gap;
                x
            };
            let outer = Rect::new(x, y, outer_width.max(0.0), outer_height.max(0.0));
            let child_rect = padding.inset(outer);
            self.arrange_node(child, child_rect);
        }
    }

    fn arrange_column(&mut self, children: &[WidgetId], content: Rect, gap: f32) {
        let visible: Vec<WidgetId> = children
            .iter()
            .copied()
            .filter(|child| !self.is_collapsed(*child))
            .collect();
        if visible.is_empty() {
            return;
        }
        let gaps = gap * (visible.len().saturating_sub(1)) as f32;
        let mut fixed = 0.0f32;
        let mut total_fill = 0.0f32;
        for &child in &visible {
            let (slot, kind) = self
                .get(child)
                .map(|node| (node.slot, node.kind.clone()))
                .unwrap_or((Slot::default(), WidgetKind::Spacer));
            let fill = effective_fill(&kind, slot.fill);
            if fill > 0.0 {
                total_fill += fill;
            } else {
                let padding = slot.padding;
                let desired = self
                    .get(child)
                    .map(|node| node.desired)
                    .unwrap_or(Size::ZERO);
                fixed += desired.height + padding.vertical();
            }
        }
        let leftover = (content.height - fixed - gaps).max(0.0);

        let mut cursor = content.y;
        for &child in &visible {
            let (slot, kind) = self
                .get(child)
                .map(|node| (node.slot, node.kind.clone()))
                .unwrap_or((Slot::default(), WidgetKind::Spacer));
            let fill = effective_fill(&kind, slot.fill);
            let padding = slot.padding;
            let desired = self
                .get(child)
                .map(|node| node.desired)
                .unwrap_or(Size::ZERO);
            let outer_height = if fill > 0.0 {
                leftover * fill / total_fill.max(f32::EPSILON)
            } else {
                desired.height + padding.vertical()
            };
            let outer_width = match slot.align {
                Align::Fill => content.width,
                _ => (desired.width + padding.horizontal()).min(content.width),
            };
            let x = match slot.align {
                Align::Start | Align::Fill => content.x,
                Align::Center => content.x + (content.width - outer_width) * 0.5,
                Align::End => content.x + content.width - outer_width,
            };
            let y = cursor;
            cursor += outer_height + gap;
            let outer = Rect::new(x, y, outer_width.max(0.0), outer_height.max(0.0));
            let child_rect = padding.inset(outer);
            self.arrange_node(child, child_rect);
        }
    }

    fn place_child(&mut self, child: WidgetId, area: Rect, align_h: Align, align_v: Align) {
        let (slot, desired) = match self.get(child) {
            Some(node) => (node.slot, node.desired),
            None => return,
        };
        let padding = slot.padding;
        let outer_desired = Size::new(
            desired.width + padding.horizontal(),
            desired.height + padding.vertical(),
        );
        let width = match align_h {
            Align::Fill => area.width,
            _ => outer_desired.width.min(area.width),
        };
        let height = match align_v {
            Align::Fill => area.height,
            _ => outer_desired.height.min(area.height),
        };
        let x = match align_h {
            Align::Start | Align::Fill => area.x,
            Align::Center => area.x + (area.width - width) * 0.5,
            Align::End => area.x + area.width - width,
        };
        let y = match align_v {
            Align::Start | Align::Fill => area.y,
            Align::Center => area.y + (area.height - height) * 0.5,
            Align::End => area.y + area.height - height,
        };
        let outer = Rect::new(x, y, width.max(0.0), height.max(0.0));
        let child_rect = padding.inset(outer);
        self.arrange_node(child, child_rect);
    }
}

/// A spacer with no explicit weight fills the main axis, matching the common
/// dashboard idiom (`row[spacer, clock]`).
fn effective_fill(kind: &WidgetKind, fill: f32) -> f32 {
    if fill > 0.0 {
        fill
    } else if matches!(kind, WidgetKind::Spacer) {
        1.0
    } else {
        0.0
    }
}
