//! Path topology rules for morphing (evaluation lands in v0.2;
//! compatibility and value-level interpolation are v0.1).

use bitras_animation::{paths_compatible, AnimValue, Path, PathCommand, Point};

fn cmd(kind: u8) -> PathCommand {
    let p = Point::new(1.0, 2.0);
    match kind {
        0 => PathCommand::MoveTo(p),
        1 => PathCommand::LineTo(p),
        2 => PathCommand::CubicTo {
            control1: p,
            control2: p,
            end: p,
        },
        _ => PathCommand::Close,
    }
}

#[test]
fn compatibility_is_structural_only() {
    let a = Path::new(vec![cmd(0), cmd(1), cmd(2), cmd(3)]);
    let moved = Path::new(vec![
        PathCommand::MoveTo(Point::new(9.0, 9.0)),
        cmd(1),
        cmd(2),
        cmd(3),
    ]);
    assert!(
        paths_compatible(&a, &moved),
        "coordinates may differ freely"
    );
    let reordered = Path::new(vec![cmd(0), cmd(2), cmd(1), cmd(3)]);
    assert!(!paths_compatible(&a, &reordered), "order matters");
    let unclosed = Path::new(vec![cmd(0), cmd(1), cmd(2)]);
    assert!(
        !paths_compatible(&a, &unclosed),
        "closure structure matters"
    );
}

#[test]
fn incompatible_path_lerp_is_none_not_silent() {
    let a = AnimValue::Path(Path::new(vec![cmd(0), cmd(1)]));
    let b = AnimValue::Path(Path::new(vec![cmd(0), cmd(2)]));
    assert_eq!(a.lerp(&b, 0.5), None);
    let c = AnimValue::Path(Path::new(vec![
        PathCommand::MoveTo(Point::new(3.0, 4.0)),
        PathCommand::LineTo(Point::new(5.0, 6.0)),
    ]));
    assert!(a.lerp(&c, 0.5).is_some());
}
