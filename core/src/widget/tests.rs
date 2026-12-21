use super::window;
use super::*;
use crate::color::Color;
use crate::geometry::Rect;
use crate::resources::handle::FontDescriptor;
use crate::scene::{NodeKind, Scene};

#[derive(Default)]
struct MockMetrics {
    calls: usize,
}

impl TextMetrics for MockMetrics {
    fn measure(
        &mut self,
        text: &str,
        _font: &FontDescriptor,
        size: f32,
        max_width: Option<f32>,
    ) -> Size {
        self.calls += 1;
        let natural = text.chars().count() as f32 * size * 0.5;
        let width = match max_width {
            Some(max) if max > 0.0 => natural.min(max),
            _ => natural,
        };
        let lines = if width > 0.0 {
            (natural / width).ceil().max(1.0)
        } else {
            1.0
        };
        Size::new(width, lines * size * 1.2)
    }
}

fn fill_color(rect: &crate::scene::RectNode) -> Color {
    match &rect.fill {
        crate::scene::Fill::Color(color) => *color,
        crate::scene::Fill::Gradient(_) => panic!("expected a solid fill"),
        _ => panic!("expected a solid fill"),
    }
}

fn approx(a: f32, b: f32) {
    assert!((a - b).abs() < 0.01, "expected {b}, got {a}");
}

fn dot(tree: &mut WidgetTree, parent: WidgetId, diameter: f32) -> WidgetId {
    let id = tree.add(parent, WidgetKind::Dot(DotSpec::new(diameter)));
    tree.set_slot(
        id,
        Slot {
            align: Align::Start,
            ..Slot::default()
        },
    );
    id
}

fn layout(tree: &mut WidgetTree, width: f32, height: f32) -> (Size, MockMetrics) {
    let mut metrics = MockMetrics::default();
    let desired = tree.layout(Rect::new(0.0, 0.0, width, height), &mut metrics);
    (desired, metrics)
}

fn layout_with(tree: &mut WidgetTree, width: f32, height: f32, metrics: &mut MockMetrics) -> Size {
    tree.layout(Rect::new(0.0, 0.0, width, height), metrics)
}

fn rect(tree: &WidgetTree, id: WidgetId) -> Rect {
    tree.get(id).unwrap().rect
}

fn button(tree: &mut WidgetTree, parent: WidgetId, text: &str) -> WidgetId {
    let id = tree.add(parent, WidgetKind::Button(TextSpec::new(text, 10.0)));
    tree.set_flag(id, WidgetState::FOCUSABLE, true);
    id
}

#[test]
fn row_measures_and_arranges_children_with_gap() {
    let mut tree = WidgetTree::new(WidgetKind::Row);
    let root = tree.root();
    tree.set_gap(root, 4.0);
    let a = dot(&mut tree, root, 10.0);
    let b = dot(&mut tree, root, 20.0);
    let c = dot(&mut tree, root, 30.0);

    let (desired, _) = layout(&mut tree, 200.0, 50.0);
    approx(desired.width, 68.0);
    approx(desired.height, 30.0);
    approx(rect(&tree, a).x, 0.0);
    approx(rect(&tree, b).x, 14.0);
    approx(rect(&tree, c).x, 38.0);
    approx(rect(&tree, a).width, 10.0);
    approx(rect(&tree, c).width, 30.0);
}

#[test]
fn rtl_row_mirrors_visual_placement_but_keeps_logical_order() {
    let mut tree = WidgetTree::new(WidgetKind::Row);
    let root = tree.root();
    tree.set_gap(root, 4.0);
    tree.set_direction(root, Direction::Rtl);
    let a = dot(&mut tree, root, 10.0);
    let b = dot(&mut tree, root, 20.0);
    let c = dot(&mut tree, root, 30.0);

    layout(&mut tree, 100.0, 40.0);
    approx(rect(&tree, a).x, 90.0);
    approx(rect(&tree, b).x, 66.0);
    approx(rect(&tree, c).x, 32.0);
    assert_eq!(tree.children(root), &[a, b, c]);

    let hit = tree
        .hit_test(Point::new(95.0, 5.0))
        .expect("first logical child is on the right");
    assert_eq!(hit, a);
}

#[test]
fn column_distributes_leftover_to_flex_spacer() {
    let mut tree = WidgetTree::new(WidgetKind::Column);
    let root = tree.root();
    let a = dot(&mut tree, root, 10.0);
    let spacer = tree.add(root, WidgetKind::Spacer);
    tree.set_slot(spacer, Slot::fill(1.0));
    let b = dot(&mut tree, root, 10.0);

    let (desired, _) = layout(&mut tree, 100.0, 100.0);
    approx(desired.height, 20.0);
    approx(rect(&tree, a).y, 0.0);
    approx(rect(&tree, spacer).y, 10.0);
    approx(rect(&tree, spacer).height, 80.0);
    approx(rect(&tree, b).y, 90.0);
}

#[test]
fn container_padding_and_center_alignment() {
    let mut tree = WidgetTree::new(WidgetKind::Container);
    let root = tree.root();
    tree.set_padding(root, Edges::all(10.0));
    let child = tree.add(root, WidgetKind::Dot(DotSpec::new(10.0)));
    tree.set_slot(
        child,
        Slot {
            align: Align::Center,
            ..Slot::default()
        },
    );

    let (desired, _) = layout(&mut tree, 100.0, 100.0);
    approx(desired.width, 30.0);
    approx(desired.height, 30.0);
    let r = rect(&tree, child);
    approx(r.x, 45.0);
    approx(r.y, 45.0);
    approx(r.width, 10.0);
    approx(r.height, 10.0);
}

#[test]
fn text_measure_is_cached_and_invalidated_only_where_needed() {
    let mut tree = WidgetTree::new(WidgetKind::Column);
    let root = tree.root();
    let label = tree.add(root, WidgetKind::Label(TextSpec::new("hello", 10.0)));
    let _dot = dot(&mut tree, root, 10.0);

    let mut metrics = MockMetrics::default();
    layout_with(&mut tree, 100.0, 100.0, &mut metrics);
    assert_eq!(metrics.calls, 1);

    layout_with(&mut tree, 100.0, 100.0, &mut metrics);
    assert_eq!(metrics.calls, 1, "clean tree must not re-measure");

    assert!(tree.set_text(label, "hello world"));
    let desired = layout_with(&mut tree, 100.0, 100.0, &mut metrics);
    assert_eq!(metrics.calls, 2, "only the changed label re-measures");
    approx(desired.width, 55.0);

    assert!(!tree.set_text(label, "hello world"));
    layout_with(&mut tree, 100.0, 100.0, &mut metrics);
    assert_eq!(metrics.calls, 2, "identical text must not invalidate");
}

#[test]
fn collapsed_widget_measures_zero_and_skips_gap() {
    let mut tree = WidgetTree::new(WidgetKind::Column);
    let root = tree.root();
    tree.set_gap(root, 5.0);
    let a = dot(&mut tree, root, 10.0);
    let b = dot(&mut tree, root, 20.0);
    let c = dot(&mut tree, root, 10.0);

    let (desired, _) = layout(&mut tree, 100.0, 100.0);
    approx(desired.height, 50.0);

    tree.set_visibility(b, Visibility::Collapsed);
    let (desired, _) = layout(&mut tree, 100.0, 100.0);
    approx(desired.height, 25.0);
    approx(rect(&tree, c).y, 15.0);

    tree.set_visibility(b, Visibility::Visible);
    let (desired, _) = layout(&mut tree, 100.0, 100.0);
    approx(desired.height, 50.0);
    approx(rect(&tree, b).y, 15.0);
    let _ = a;
}

#[test]
fn hit_test_prefers_topmost_child_and_respects_no_hit() {
    let mut tree = WidgetTree::new(WidgetKind::Stack);
    let root = tree.root();
    let lower = tree.add(root, WidgetKind::Container);
    let upper = tree.add(root, WidgetKind::Container);
    layout(&mut tree, 100.0, 100.0);
    assert_eq!(tree.hit_test(Point::new(50.0, 50.0)), Some(upper));
    assert_ne!(lower, upper);

    tree.set_flag(root, WidgetState::NO_HIT, true);
    assert_eq!(tree.hit_test(Point::new(50.0, 50.0)), Some(upper));
}

#[test]
fn no_hit_background_lets_pointer_through_except_over_widgets() {
    let mut tree = WidgetTree::new(WidgetKind::Row);
    let root = tree.root();
    tree.set_padding(root, Edges::all(10.0));
    tree.set_gap(root, 10.0);
    let a = tree.add(root, WidgetKind::Button(TextSpec::new("A", 10.0)));
    let b = tree.add(root, WidgetKind::Button(TextSpec::new("B", 10.0)));
    tree.set_flag(root, WidgetState::NO_HIT, true);
    tree.set_style(
        root,
        WidgetStyle {
            surface: LookSet::idle(Look::fill(Color::rgba(0.0, 0.0, 0.0, 1.0))),
            ..WidgetStyle::default()
        },
    );
    layout(&mut tree, 100.0, 50.0);

    let a_rect = rect(&tree, a);
    assert_eq!(
        tree.hit_test(Point::new(a_rect.x + 1.0, a_rect.y + 1.0)),
        Some(a)
    );
    assert_eq!(
        tree.hit_test(Point::new(a_rect.right() + 2.0, a_rect.y + 1.0)),
        None,
        "background is NO_HIT, so the 10px gap is click-through"
    );

    let region = tree.input_region();
    assert_eq!(region.len(), 2);
    assert_eq!(region[0], a_rect);
    assert_eq!(region[1], rect(&tree, b));
}

#[test]
fn adjacent_same_size_hits_merge_into_one_input_rect() {
    let mut tree = WidgetTree::new(WidgetKind::Row);
    let root = tree.root();
    let a = tree.add(root, WidgetKind::Container);
    let b = tree.add(root, WidgetKind::Container);
    tree.set_slot(a, Slot::fill(1.0));
    tree.set_slot(b, Slot::fill(1.0));
    tree.set_flag(root, WidgetState::NO_HIT, true);
    layout(&mut tree, 100.0, 40.0);
    assert_eq!(rect(&tree, a).width, 50.0);
    assert_eq!(rect(&tree, b).x, 50.0);
    let region = tree.input_region();
    assert_eq!(region.len(), 1);
    assert_eq!(region[0], Rect::new(0.0, 0.0, 100.0, 40.0));
}

#[test]
fn rounded_corners_are_not_hit() {
    let rect = Rect::new(0.0, 0.0, 100.0, 100.0);
    let radii = [50.0; 4];
    assert!(rounded_rect_contains(
        rect,
        [50.0; 4],
        Point::new(50.0, 50.0)
    ));
    assert!(!rounded_rect_contains(rect, radii, Point::new(1.0, 1.0)));
    assert!(rounded_rect_contains(rect, [8.0; 4], Point::new(4.0, 4.0)));
    assert!(!rounded_rect_contains(rect, [8.0; 4], Point::new(1.0, 1.0)));
    assert!(!rounded_rect_contains(
        Rect::new(0.0, 0.0, 10.0, 10.0),
        [0.0; 4],
        Point::new(11.0, 5.0)
    ));
}

#[test]
fn hover_enter_leave_tracks_target_and_ancestors() {
    let mut tree = WidgetTree::new(WidgetKind::Column);
    let root = tree.root();
    let button = button(&mut tree, root, "OK");
    layout(&mut tree, 100.0, 100.0);
    let r = rect(&tree, button);

    let result = tree.handle(&InputEvent::PointerMoved(Point::new(r.x + 2.0, r.y + 2.0)));
    assert!(result.repaint);
    assert_eq!(result.events.len(), 1);
    assert_eq!(result.events[0].kind, WidgetEventKind::HoverEnter);
    assert_eq!(result.events[0].target, button);
    assert!(tree
        .get(button)
        .unwrap()
        .state
        .contains(WidgetState::HOVERED));
    assert!(tree.get(root).unwrap().state.contains(WidgetState::HOVERED));

    let result = tree.handle(&InputEvent::PointerLeft);
    assert_eq!(result.events[0].kind, WidgetEventKind::HoverLeave);
    assert!(!tree
        .get(button)
        .unwrap()
        .state
        .contains(WidgetState::HOVERED));
    assert!(!tree.get(root).unwrap().state.contains(WidgetState::HOVERED));
    assert!(tree.hovered().is_none());
}

#[test]
fn press_captures_pointer_and_click_requires_release_inside() {
    let mut tree = WidgetTree::new(WidgetKind::Column);
    let root = tree.root();
    let button = button(&mut tree, root, "OK");
    layout(&mut tree, 100.0, 100.0);
    let r = rect(&tree, button);
    let inside = Point::new(r.x + 1.0, r.y + 1.0);

    let press = tree.handle(&InputEvent::PointerPressed {
        position: inside,
        button: 1,
    });
    assert!(press.handled);
    assert_eq!(tree.pressed(), Some(button));
    assert!(press
        .events
        .iter()
        .any(|e| e.kind == WidgetEventKind::Press));
    assert_eq!(tree.focused(), Some(button));
    assert!(tree
        .get(button)
        .unwrap()
        .state
        .contains(WidgetState::PRESSED));

    let release = tree.handle(&InputEvent::PointerReleased {
        position: Point::new(99.0, 99.0),
        button: 1,
    });
    assert!(release.handled);
    assert_eq!(tree.pressed(), None);
    assert!(release
        .events
        .iter()
        .any(|e| e.kind == WidgetEventKind::Release));
    assert!(!release
        .events
        .iter()
        .any(|e| e.kind == WidgetEventKind::Click));

    tree.handle(&InputEvent::PointerPressed {
        position: inside,
        button: 1,
    });
    let release = tree.handle(&InputEvent::PointerReleased {
        position: inside,
        button: 1,
    });
    assert!(release
        .events
        .iter()
        .any(|e| e.kind == WidgetEventKind::Click));
}

#[test]
fn disabled_widget_does_not_press_focus_or_click() {
    let mut tree = WidgetTree::new(WidgetKind::Column);
    let root = tree.root();
    let button = button(&mut tree, root, "OK");
    tree.set_flag(button, WidgetState::DISABLED, true);
    layout(&mut tree, 100.0, 100.0);
    let r = rect(&tree, button);
    let at = Point::new(r.x + 1.0, r.y + 1.0);

    let result = tree.handle(&InputEvent::PointerPressed {
        position: at,
        button: 1,
    });
    assert!(result.handled);
    assert!(result.events.is_empty());
    assert_eq!(tree.pressed(), None);
    assert_eq!(tree.focused(), None);

    let result = tree.handle(&InputEvent::PointerReleased {
        position: at,
        button: 1,
    });
    assert!(!result.handled);
}

#[test]
fn tab_focus_wraps_and_enter_activates() {
    let mut tree = WidgetTree::new(WidgetKind::Column);
    let root = tree.root();
    let a = button(&mut tree, root, "A");
    let b = button(&mut tree, root, "B");
    let disabled = button(&mut tree, root, "C");
    tree.set_flag(disabled, WidgetState::DISABLED, true);
    layout(&mut tree, 100.0, 100.0);

    let result = tree.handle(&InputEvent::KeyPressed(Key::Tab));
    assert!(result
        .events
        .iter()
        .any(|e| e.kind == WidgetEventKind::Focus && e.target == a));
    assert_eq!(tree.focused(), Some(a));

    tree.handle(&InputEvent::KeyPressed(Key::Tab));
    assert_eq!(tree.focused(), Some(b));

    tree.handle(&InputEvent::KeyPressed(Key::Tab));
    assert_eq!(
        tree.focused(),
        Some(a),
        "Tab wraps and skips disabled nodes"
    );

    // R-036: Enter presses on down, clicks/activates on release.
    let result = tree.handle(&InputEvent::KeyPressed(Key::Enter));
    assert!(result
        .events
        .iter()
        .any(|e| e.kind == WidgetEventKind::Press && e.keyboard));
    assert!(!result
        .events
        .iter()
        .any(|e| e.kind == WidgetEventKind::Click));
    assert!(tree.get(a).unwrap().state.contains(WidgetState::PRESSED));

    let result = tree.handle(&InputEvent::KeyReleased(Key::Enter));
    assert!(result
        .events
        .iter()
        .any(|e| e.kind == WidgetEventKind::Release));
    assert!(result
        .events
        .iter()
        .any(|e| e.kind == WidgetEventKind::Click && e.keyboard));
    assert!(result
        .events
        .iter()
        .any(|e| e.kind == WidgetEventKind::Activate));
    assert!(!tree.get(a).unwrap().state.contains(WidgetState::PRESSED));

    tree.handle(&InputEvent::KeyPressed(Key::Escape));
    assert_eq!(tree.focused(), None);
}

#[test]
fn looks_resolve_by_state_and_ease() {
    let idle = Look::fill(Color::rgba(0.0, 0.0, 0.0, 1.0));
    let hover = Look::fill(Color::rgba(1.0, 1.0, 1.0, 1.0));
    let pressed = Look::fill(Color::rgba(1.0, 0.0, 0.0, 1.0));
    let set = LookSet::idle(idle)
        .hover(hover.clone())
        .pressed(pressed.clone())
        .disabled(Look::fill(Color::rgba(0.0, 1.0, 0.0, 1.0)));

    let half = set.resolve(WidgetState::HOVERED, 0.5, 0.0);
    approx(half.fill.unwrap().r, 0.5);
    let full_press = set.resolve(WidgetState::HOVERED, 1.0, 1.0);
    approx(full_press.fill.unwrap().r, 1.0);
    approx(full_press.fill.unwrap().g, 0.0);
    let disabled = set.resolve(WidgetState::DISABLED.insert(WidgetState::HOVERED), 1.0, 1.0);
    approx(disabled.fill.unwrap().g, 1.0);
}

#[test]
fn animate_moves_hover_and_press_towards_their_flags() {
    let mut tree = WidgetTree::new(WidgetKind::Container);
    let root = tree.root();
    tree.set_flag(root, WidgetState::HOVERED, true);
    assert!(tree.animate(0.01));
    let hover = tree.get(root).unwrap().hover_t;
    assert!(hover > 0.0 && hover < 1.0, "hover_t={hover}");
    tree.animate(10.0);
    approx(tree.get(root).unwrap().hover_t, 1.0);
    assert!(
        !tree.animate(0.01),
        "settled amounts do not request repaints"
    );
}

#[test]
fn scene_painter_emits_rect_and_text_with_origin_and_clip() {
    let mut tree = WidgetTree::new(WidgetKind::Column);
    let root = tree.root();
    tree.set_padding(root, Edges::all(8.0));
    tree.set_gap(root, 4.0);
    tree.set_style(
        root,
        WidgetStyle {
            surface: LookSet::idle(Look::fill(Color::rgba(0.1, 0.1, 0.2, 1.0)).with_radius(12.0)),
            ..WidgetStyle::default()
        },
    );
    let label = tree.add(root, WidgetKind::Label(TextSpec::new("CPU", 12.0)));
    tree.set_flag(root, WidgetState::CLIP, true);
    layout(&mut tree, 200.0, 100.0);

    let mut scene = Scene::new();
    let mut painter = ScenePainter::new(&mut scene).with_origin(10.0, 20.0);
    tree.paint(&mut painter, Rect::new(0.0, 0.0, 200.0, 100.0));

    assert_eq!(scene.len(), 2);
    let rect_node = scene
        .nodes
        .iter()
        .find_map(|node| match &node.kind {
            NodeKind::Rect(rect) => Some(rect),
            _ => None,
        })
        .expect("panel rect");
    approx(rect_node.rect.x, 10.0);
    approx(rect_node.rect.y, 20.0);
    approx(rect_node.rect.width, 200.0);
    approx(rect_node.border_radius[0], 12.0);

    let text_node = scene
        .nodes
        .iter()
        .find_map(|node| match &node.kind {
            NodeKind::Text(text) => Some(text),
            _ => None,
        })
        .expect("label text");
    assert_eq!(text_node.text, "CPU");
    approx(text_node.rect.x, 18.0);
    approx(text_node.rect.y, 28.0);
    let _ = label;
}

#[test]
fn window_anchor_placement_covers_nine_points_and_clamps() {
    let area = Rect::new(0.0, 0.0, 1000.0, 800.0);
    let size = Size::new(200.0, 100.0);
    let margin = Edges::all(10.0);
    let cases = [
        (Anchor::TopLeft, (10.0, 10.0)),
        (Anchor::TopCenter, (400.0, 10.0)),
        (Anchor::TopRight, (790.0, 10.0)),
        (Anchor::CenterLeft, (10.0, 350.0)),
        (Anchor::Center, (400.0, 350.0)),
        (Anchor::CenterRight, (790.0, 350.0)),
        (Anchor::BottomLeft, (10.0, 690.0)),
        (Anchor::BottomCenter, (400.0, 690.0)),
        (Anchor::BottomRight, (790.0, 690.0)),
    ];
    for (anchor, (x, y)) in cases {
        let rect = window::place(anchor, size, area, margin);
        approx(rect.x, x);
        approx(rect.y, y);
    }
    let rect = window::place(Anchor::Custom { x: 30.0, y: 40.0 }, size, area, margin);
    approx(rect.x, 40.0);
    approx(rect.y, 50.0);

    let huge = window::place(Anchor::Center, Size::new(2000.0, 100.0), area, margin);
    approx(huge.x, 0.0);
    approx(huge.width, 2000.0);
}

#[test]
fn monitor_selection_and_window_input_policy() {
    let mut primary = Monitor::new("eDP-1", Rect::new(0.0, 0.0, 1920.0, 1080.0));
    primary.primary = true;
    let mut second = Monitor::new("HDMI-1", Rect::new(1920.0, 0.0, 2560.0, 1440.0));
    second.active = true;
    let monitors = [primary, second];

    let mut policy = WidgetWindowPolicy::default();
    assert_eq!(policy.monitor(&monitors).unwrap().name, "eDP-1");
    policy.monitor = MonitorSelector::Active;
    assert_eq!(policy.monitor(&monitors).unwrap().name, "HDMI-1");
    policy.monitor = MonitorSelector::Index(1);
    assert_eq!(policy.monitor(&monitors).unwrap().name, "HDMI-1");
    policy.monitor = MonitorSelector::Name("eDP-1".into());
    assert_eq!(policy.monitor(&monitors).unwrap().name, "eDP-1");

    let mut tree = WidgetTree::new(WidgetKind::Column);
    let root = tree.root();
    let button = button(&mut tree, root, "OK");
    tree.set_flag(root, WidgetState::NO_HIT, true);
    layout(&mut tree, 100.0, 100.0);
    policy.pointer = PointerPolicy::None;
    assert!(policy
        .input_region(&tree, Size::new(100.0, 100.0))
        .is_empty());
    policy.pointer = PointerPolicy::Full;
    assert_eq!(
        policy.input_region(&tree, Size::new(100.0, 100.0)),
        vec![Rect::new(0.0, 0.0, 100.0, 100.0)]
    );
    policy.pointer = PointerPolicy::Widgets;
    assert_eq!(
        policy.input_region(&tree, Size::new(100.0, 100.0)),
        vec![rect(&tree, button)]
    );
}

#[test]
fn glass_look_emits_engine_glass_material() {
    let mut tree = WidgetTree::new(WidgetKind::Container);
    let root = tree.root();
    let tint = Color::rgba(1.0, 1.0, 1.0, 0.08);
    tree.set_style(
        root,
        WidgetStyle {
            surface: LookSet::idle(
                Look::glass(14.0, tint)
                    .with_radius(12.0)
                    .with_border(1.0, Color::rgba(1.0, 1.0, 1.0, 0.25)),
            ),
            ..WidgetStyle::default()
        },
    );
    layout(&mut tree, 100.0, 80.0);

    let mut scene = Scene::new();
    let mut painter = ScenePainter::new(&mut scene);
    tree.paint(&mut painter, Rect::new(0.0, 0.0, 100.0, 80.0));
    let rect = scene
        .nodes
        .iter()
        .find_map(|node| match &node.kind {
            NodeKind::Rect(rect) => Some(rect),
            _ => None,
        })
        .expect("glass rect");
    match &rect.material {
        crate::scene::Material::Glass {
            blur_radius,
            tint: actual,
        } => {
            approx(*blur_radius, 14.0);
            approx(actual.a, 0.08);
        }
        other => panic!("expected Glass, got {other:?}"),
    }
    approx(rect.border_width, 1.0);
}

#[test]
fn glass_without_tint_falls_back_to_fill_color() {
    let mut tree = WidgetTree::new(WidgetKind::Container);
    let root = tree.root();
    let fill = Color::rgba(0.2, 0.4, 0.9, 0.35);
    tree.set_style(
        root,
        WidgetStyle {
            surface: LookSet::idle(Look::fill(fill).with_glass(9.0)),
            ..WidgetStyle::default()
        },
    );
    layout(&mut tree, 60.0, 40.0);

    let mut scene = Scene::new();
    let mut painter = ScenePainter::new(&mut scene);
    tree.paint(&mut painter, Rect::new(0.0, 0.0, 60.0, 40.0));
    let rect = scene
        .nodes
        .iter()
        .find_map(|node| match &node.kind {
            NodeKind::Rect(rect) => Some(rect),
            _ => None,
        })
        .expect("glass rect");
    match &rect.material {
        crate::scene::Material::Glass { blur_radius, tint } => {
            approx(*blur_radius, 9.0);
            approx(tint.a, 0.35);
            approx(tint.b, 0.9);
        }
        other => panic!("expected Glass, got {other:?}"),
    }
}

#[test]
fn neon_glow_emits_shadow_only_node_behind_surface() {
    let mut tree = WidgetTree::new(WidgetKind::Container);
    let root = tree.root();
    let fill = Color::rgba(0.1, 0.9, 1.0, 1.0);
    let halo = Color::rgba(0.1, 0.9, 1.0, 0.9);
    tree.set_style(
        root,
        WidgetStyle {
            surface: LookSet::idle(Look::neon(fill, halo, 16.0).with_radius(8.0)),
            ..WidgetStyle::default()
        },
    );
    layout(&mut tree, 80.0, 40.0);

    let mut scene = Scene::new();
    let mut painter = ScenePainter::new(&mut scene);
    tree.paint(&mut painter, Rect::new(0.0, 0.0, 80.0, 40.0));
    assert_eq!(scene.nodes.len(), 2, "glow then surface");

    let glow = match &scene.nodes[0].kind {
        NodeKind::Rect(rect) => rect,
        _ => panic!("glow rect"),
    };
    let shadow = glow.shadow.as_ref().expect("glow shadow");
    approx(shadow.color.a, 0.9);
    approx(shadow.offset.0, 0.0);
    approx(shadow.blur_radius, 16.0);
    approx(fill_color(glow).a, 0.0);

    let surface = match &scene.nodes[1].kind {
        NodeKind::Rect(rect) => rect,
        _ => panic!("surface rect"),
    };
    approx(fill_color(surface).g, 0.9);
    assert!(
        surface.shadow.is_none(),
        "surface itself has no drop shadow"
    );
}

#[test]
fn transparency_survives_paint_as_alpha_and_node_opacity() {
    let mut tree = WidgetTree::new(WidgetKind::Container);
    let root = tree.root();
    let fill = Color::rgba(0.2, 0.3, 0.4, 0.42);
    tree.set_style(
        root,
        WidgetStyle {
            surface: LookSet::idle(Look::fill(fill)),
            ..WidgetStyle::default()
        },
    );
    tree.set_opacity(root, 0.5);
    layout(&mut tree, 50.0, 30.0);

    let mut scene = Scene::new();
    let mut painter = ScenePainter::new(&mut scene);
    tree.paint(&mut painter, Rect::new(0.0, 0.0, 50.0, 30.0));
    let node = &scene.nodes[0];
    approx(node.opacity, 0.5);
    let rect = match &node.kind {
        NodeKind::Rect(rect) => rect,
        _ => panic!("rect"),
    };
    approx(fill_color(rect).a, 0.42);
}

#[test]
fn neon_glow_eases_between_state_looks() {
    let idle = Look::neon(
        Color::rgba(1.0, 0.0, 0.0, 1.0),
        Color::rgba(1.0, 0.0, 0.0, 0.8),
        8.0,
    );
    let hover = Look::neon(
        Color::rgba(0.0, 0.6, 1.0, 1.0),
        Color::rgba(0.0, 0.6, 1.0, 0.8),
        20.0,
    );
    let set = LookSet::idle(idle).hover(hover);
    let half = set.resolve(WidgetState::HOVERED, 0.5, 0.0);
    let glow = half.glow.expect("glow survives easing");
    approx(glow.radius, 14.0);
    approx(glow.color.r, 0.5);
    approx(glow.color.b, 0.5);
}

#[test]
fn window_transparency_defaults_on() {
    let policy = WidgetWindowPolicy::default();
    assert!(
        policy.transparent,
        "desktop widgets request an ARGB surface by default"
    );
}

fn linear_gradient(from: Color, to: Color) -> crate::color::Gradient {
    let stops = vec![
        crate::color::GradientStop {
            offset: 0.0,
            color: from,
        },
        crate::color::GradientStop {
            offset: 1.0,
            color: to,
        },
    ];
    crate::color::Gradient::Linear(crate::color::LinearGradient {
        start: (0.0, 0.0),
        end: (100.0, 0.0),
        spread: crate::color::GradientSpread::Pad,
        interp: crate::color::InterpSpace::Srgb,
        stops,
        dither: false,
    })
}

#[test]
fn gradient_fill_reaches_engine_scene() {
    let mut tree = WidgetTree::new(WidgetKind::Container);
    let root = tree.root();
    let from = Color::rgba(0.9, 0.1, 0.7, 1.0);
    let to = Color::rgba(0.1, 0.7, 0.9, 1.0);
    tree.set_style(
        root,
        WidgetStyle {
            surface: LookSet::idle(Look::gradient(linear_gradient(from, to)).with_radius(12.0)),
            ..WidgetStyle::default()
        },
    );
    layout(&mut tree, 100.0, 40.0);

    let mut scene = Scene::new();
    let mut painter = ScenePainter::new(&mut scene);
    tree.paint(&mut painter, Rect::new(0.0, 0.0, 100.0, 40.0));
    let rect = scene
        .nodes
        .iter()
        .find_map(|node| match &node.kind {
            NodeKind::Rect(rect) => Some(rect),
            _ => None,
        })
        .expect("gradient rect");
    match &rect.fill {
        crate::scene::Fill::Gradient(crate::color::Gradient::Linear(gradient)) => {
            assert_eq!(gradient.stops.len(), 2);
            approx(gradient.stops[0].color.r, 0.9);
            approx(gradient.stops[1].color.b, 0.9);
            approx(gradient.end.0, 100.0);
        }
        other => panic!("expected a linear gradient fill, got {other:?}"),
    }
}

#[test]
fn gradient_eases_between_state_looks() {
    let a = linear_gradient(
        Color::rgba(1.0, 0.0, 0.0, 1.0),
        Color::rgba(1.0, 0.0, 0.0, 1.0),
    );
    let b = linear_gradient(
        Color::rgba(0.0, 0.0, 1.0, 1.0),
        Color::rgba(0.0, 0.0, 1.0, 1.0),
    );
    let set = LookSet::idle(Look::gradient(a)).hover(Look::gradient(b));
    let half = set.resolve(WidgetState::HOVERED, 0.5, 0.0);
    let gradient = half.gradient.expect("gradient survives easing");
    let stops = gradient.stops();
    approx(stops[0].color.r, 0.5);
    approx(stops[0].color.b, 0.5);
    approx(stops[1].color.r, 0.5);
    approx(stops[1].color.b, 0.5);
}

#[test]
fn glass_with_gradient_uses_first_stop_as_tint() {
    let mut tree = WidgetTree::new(WidgetKind::Container);
    let root = tree.root();
    let tint = Color::rgba(0.2, 0.8, 0.6, 0.4);
    tree.set_style(
        root,
        WidgetStyle {
            surface: LookSet::idle(
                Look::gradient(linear_gradient(tint, Color::rgba(0.0, 0.0, 0.0, 0.0)))
                    .with_glass(12.0),
            ),
            ..WidgetStyle::default()
        },
    );
    layout(&mut tree, 80.0, 40.0);

    let mut scene = Scene::new();
    let mut painter = ScenePainter::new(&mut scene);
    tree.paint(&mut painter, Rect::new(0.0, 0.0, 80.0, 40.0));
    let rect = scene
        .nodes
        .iter()
        .find_map(|node| match &node.kind {
            NodeKind::Rect(rect) => Some(rect),
            _ => None,
        })
        .expect("glass rect");
    match &rect.material {
        crate::scene::Material::Glass {
            blur_radius,
            tint: actual,
        } => {
            approx(*blur_radius, 12.0);
            approx(actual.g, 0.8);
            approx(actual.a, 0.4);
        }
        other => panic!("expected Glass, got {other:?}"),
    }
}

#[test]
fn remove_subtree_invalidates_handles_and_clears_focus() {
    let mut tree = WidgetTree::new(WidgetKind::Column);
    let root = tree.root();
    let branch = tree.add(root, WidgetKind::Container);
    let button = button(&mut tree, branch, "OK");
    layout(&mut tree, 100.0, 100.0);
    tree.set_focus(Some(button));
    assert_eq!(tree.focused(), Some(button));
    assert_eq!(tree.len(), 3);

    assert!(tree.remove(branch));
    assert_eq!(tree.len(), 1);
    assert!(tree.get(button).is_none());
    assert!(tree.get(branch).is_none());
    assert_eq!(tree.focused(), None);
    assert!(!tree.remove(root), "root cannot be removed");

    let replacement = tree.add(root, WidgetKind::Dot(DotSpec::new(4.0)));
    assert_ne!(replacement, branch, "generation prevents slot aliasing");
}

#[test]
fn wrap_measure_cache_invalidates_on_viewport_change() {
    // B8#4: cached desired size is only valid for its measured width.
    let mut tree = WidgetTree::new(WidgetKind::Column);
    let root = tree.root();
    let mut spec = TextSpec::new("aaaa bbbb cccc dddd", 10.0);
    spec.wrap = true;
    tree.add(root, WidgetKind::Label(spec));
    let (wide, _) = layout(&mut tree, 200.0, 100.0);
    approx(wide.height, 12.0);
    let (narrow, metrics) = layout(&mut tree, 40.0, 100.0);
    assert!(metrics.calls > 0, "narrower viewport must remeasure");
    assert!(
        narrow.height > wide.height + 12.0,
        "wrapped taller: {narrow:?}"
    );
    let (_, metrics2) = layout(&mut tree, 40.0, 100.0);
    assert_eq!(metrics2.calls, 0, "same viewport reuses the cache");
}

#[test]
fn empty_clip_intersection_culls_subtree() {
    // B8#2: children under an empty clip intersection do not paint.
    let mut tree = WidgetTree::new(WidgetKind::Column);
    let root = tree.root();
    let mid = tree.add(root, WidgetKind::Container);
    tree.set_flag(mid, WidgetState::CLIP, true);
    let inner = tree.add(mid, WidgetKind::Container);
    tree.set_flag(inner, WidgetState::CLIP, true);
    let _btn = button(&mut tree, inner, "OK");
    layout(&mut tree, 100.0, 100.0);
    tree.get_mut(mid).unwrap().rect = Rect::new(0.0, 0.0, 10.0, 10.0);
    tree.get_mut(inner).unwrap().rect = Rect::new(50.0, 50.0, 20.0, 20.0);
    let mut scene = Scene::new();
    let mut painter = ScenePainter::new(&mut scene);
    tree.paint(&mut painter, Rect::new(0.0, 0.0, 200.0, 200.0));
    assert!(scene.nodes.is_empty(), "empty clip must cull the subtree");
}

#[test]
fn input_region_punches_no_hit_holes_and_corners() {
    // R-036/B8#12: NO_HIT holes subtracted; rounded corners excluded.
    let mut tree = WidgetTree::new(WidgetKind::Column);
    let root = tree.root();
    let hole_panel = tree.add(root, WidgetKind::Container);
    tree.set_flag(hole_panel, WidgetState::NO_HIT, true);
    let btn = button(&mut tree, hole_panel, "OK");
    layout(&mut tree, 100.0, 100.0);
    tree.get_mut(hole_panel).unwrap().rect = Rect::new(0.0, 0.0, 50.0, 50.0);
    tree.get_mut(btn).unwrap().rect = Rect::new(10.0, 10.0, 20.0, 12.0);
    let region = tree.input_region();
    let covered = |x: f32, y: f32| region.iter().any(|r| r.contains(x, y));
    assert!(covered(75.0, 25.0), "root area outside the hole");
    assert!(!covered(45.0, 45.0), "hole area must be click-through");
    assert!(covered(15.0, 15.0), "hit child inside the hole stays");
    // Rounded root corners drop out of the region.
    tree.get_mut(root).unwrap().style.surface = LookSet::idle(Look::default().with_radius(20.0));
    let region = tree.input_region();
    assert!(
        !region.iter().any(|r| r.contains(1.0, 1.0)),
        "rounded corner must be click-through: {region:?}"
    );
    assert!(region.iter().any(|r| r.contains(50.0, 50.0)));
}

#[test]
fn input_region_rounded_corners_keep_arc_interior_clickable() {
    // B8#12: the rounded input region must approximate the hit-test
    // circle, not subtract the whole corner square.
    let mut tree = WidgetTree::new(WidgetKind::Container);
    let root = tree.root();
    tree.get_mut(root).unwrap().style.surface = LookSet::idle(Look::default().with_radius(20.0));
    layout(&mut tree, 100.0, 100.0);
    let region = tree.input_region();
    let covered = |x: f32, y: f32| region.iter().any(|r| r.contains(x, y));
    assert!(
        covered(19.0, 19.0),
        "(19,19) is inside the r=20 corner arc: {region:?}"
    );
    assert!(!covered(1.0, 1.0), "(1,1) is outside the arc: {region:?}");
    assert!(!covered(0.0, 0.0), "(0,0) is outside the arc: {region:?}");
    assert!(covered(50.0, 50.0), "center remains hit-testable");
    // Symmetric corners.
    for (x, y) in [(81.0, 19.0), (19.0, 81.0), (81.0, 81.0)] {
        assert!(covered(x, y), "arc interior ({x},{y}) must be covered");
    }
    for (x, y) in [(99.0, 1.0), (1.0, 99.0), (99.0, 99.0)] {
        assert!(
            !covered(x, y),
            "outer corner ({x},{y}) must be click-through"
        );
    }
}

#[test]
fn set_focus_rejects_dead_target() {
    // B8#10: removed node cannot be focused or announced.
    let mut tree = WidgetTree::new(WidgetKind::Column);
    let root = tree.root();
    let a = button(&mut tree, root, "A");
    let dead = dot(&mut tree, root, 5.0);
    layout(&mut tree, 100.0, 100.0);
    tree.handle(&InputEvent::KeyPressed(Key::Tab));
    assert_eq!(tree.focused(), Some(a));
    assert!(tree.remove(dead));
    let result = tree.set_focus(Some(dead));
    assert_eq!(tree.focused(), None);
    assert!(!result
        .events
        .iter()
        .any(|e| e.kind == WidgetEventKind::Focus && e.target == dead));
}

#[test]
fn enter_release_goes_to_pressed_node_after_focus_move() {
    // B8#11: release targets the pressed node, not current focus.
    let mut tree = WidgetTree::new(WidgetKind::Column);
    let root = tree.root();
    let a = button(&mut tree, root, "A");
    let b = button(&mut tree, root, "B");
    layout(&mut tree, 100.0, 100.0);
    tree.handle(&InputEvent::KeyPressed(Key::Tab));
    assert_eq!(tree.focused(), Some(a));
    tree.handle(&InputEvent::KeyPressed(Key::Enter));
    tree.handle(&InputEvent::KeyPressed(Key::Tab));
    assert_eq!(tree.focused(), Some(b));
    let result = tree.handle(&InputEvent::KeyReleased(Key::Enter));
    assert!(result
        .events
        .iter()
        .any(|e| e.kind == WidgetEventKind::Release && e.target == a));
    assert!(!result
        .events
        .iter()
        .any(|e| e.kind == WidgetEventKind::Click && e.target == b));
}

#[test]
fn non_primary_button_and_wheel_delta() {
    // B8#13: secondary buttons ignored; wheel delta delivered.
    let mut tree = WidgetTree::new(WidgetKind::Column);
    let root = tree.root();
    let btn = button(&mut tree, root, "OK");
    layout(&mut tree, 100.0, 100.0);
    let r = rect(&tree, btn);
    let at = Point::new(r.x + 1.0, r.y + 1.0);
    let press = tree.handle(&InputEvent::PointerPressed {
        position: at,
        button: 3,
    });
    assert!(!press.handled);
    assert_eq!(tree.pressed(), None);
    let wheel = tree.handle(&InputEvent::Wheel {
        position: at,
        delta: (0.0, 3.0),
    });
    assert!(wheel
        .events
        .iter()
        .any(|e| e.kind == WidgetEventKind::Wheel && e.wheel_delta == (0.0, 3.0)));
}
