//! SVG path `d` parsing (facade leaf of `svg`).
//!
//! Converts path command strings (M/L/H/V/C/Q/Z, absolute + relative)
//! into [`Path2D`]. Rejects NaN/Inf coordinates and caps command counts
//! so untrusted input cannot blow up geometry or allocation.

use crate::geometry::Path2D;

use super::paints::parse_finite;
use super::MAX_PATH_COMMANDS;

/// Parse SVG path `d` attribute into a Path2D.
///
/// `Ok(None)` = invalid syntax (lenient drop, as before);
/// `Ok(Some(path))` = parsed (possibly truncated at
/// MAX_PATH_COMMANDS with a warning -- F-222 policy, B5#18: this
/// function no longer fails the document on the cap).
pub(crate) fn parse_path_data(d: &str) -> Result<Option<Path2D>, super::SvgError> {
    let mut limit_hit = false;
    let path = parse_path_data_inner(d, &mut limit_hit);
    if limit_hit {
        // F-222 (eval D-16): truncated path, document survives.
        crate::bitras_warn!(
            "[bitras/svg] path command count exceeds {MAX_PATH_COMMANDS}; path truncated"
        );
    }
    Ok(path)
}

fn parse_path_data_inner(d: &str, limit_hit: &mut bool) -> Option<Path2D> {
    let mut path = Path2D::new();
    let mut chars = d.chars().peekable();
    let mut cur_x = 0.0f32;
    let mut cur_y = 0.0f32;
    let mut start_x = 0.0f32;
    let mut start_y = 0.0f32;
    let mut cmd_count = 0usize;
    // Smooth-command reflection state (reset by non-curve commands).
    let mut prev_cubic_c2: Option<(f32, f32)> = None;
    let mut prev_quad_c: Option<(f32, f32)> = None;

    macro_rules! emit {
        ($call:expr) => {{
            cmd_count += 1;
            if cmd_count > MAX_PATH_COMMANDS {
                // F-222 (eval D-16): keep the commands parsed so far
                // (truncated path) instead of failing the document;
                // numbers keep being consumed so the scan stays in sync.
                *limit_hit = true;
            } else {
                $call;
            }
        }};
    }

    fn parse_num(chars: &mut std::iter::Peekable<std::str::Chars>) -> Option<f32> {
        while let Some(&c) = chars.peek() {
            if c == ' ' || c == ',' || c == '\n' || c == '\r' || c == '\t' {
                chars.next();
            } else {
                break;
            }
        }
        let mut s = String::new();
        // Limit 1: one sign, one decimal point, digits, and one exponent.
        // A new sign/point starts the next number (`M10-20`, `.5.5`).
        if matches!(chars.peek().copied(), Some('+') | Some('-')) {
            s.push(chars.next()?);
        }
        let mut has_digit = false;
        let mut has_dot = false;
        while let Some(&c) = chars.peek() {
            if c.is_ascii_digit() {
                has_digit = true;
                s.push(c);
                chars.next();
            } else if c == '.' && !has_dot {
                has_dot = true;
                s.push(c);
                chars.next();
            } else {
                break;
            }
        }
        if !has_digit {
            return None;
        }
        if matches!(chars.peek().copied(), Some('e') | Some('E')) {
            let mut look = chars.clone();
            look.next();
            let exp_ok = matches!(look.peek().copied(), Some(c) if c.is_ascii_digit() || c == '+' || c == '-');
            if exp_ok {
                s.push(chars.next()?);
                if matches!(chars.peek().copied(), Some('+') | Some('-')) {
                    s.push(chars.next()?);
                }
                let mut exp_digits = false;
                while let Some(&c) = chars.peek() {
                    if c.is_ascii_digit() {
                        exp_digits = true;
                        s.push(c);
                        chars.next();
                    } else {
                        break;
                    }
                }
                if !exp_digits {
                    return None;
                }
            }
        }
        // S-nan: reject NaN/Inf (+1e999 floods to +inf) before they reach
        // curve coordinates and bounding boxes.
        parse_finite(&s)
    }

    fn parse_flag(chars: &mut std::iter::Peekable<std::str::Chars>) -> Option<bool> {
        while let Some(&c) = chars.peek() {
            if c == ' ' || c == ',' || c == '\n' || c == '\r' || c == '\t' {
                chars.next();
            } else {
                break;
            }
        }
        match chars.next()? {
            '0' => Some(false),
            '1' => Some(true),
            _ => None,
        }
    }

    fn add(a: f32, b: f32) -> Option<f32> {
        let v = a + b;
        v.is_finite().then_some(v)
    }

    fn reflect(prev: (f32, f32), cur: (f32, f32)) -> Option<(f32, f32)> {
        let x = 2.0 * cur.0 - prev.0;
        let y = 2.0 * cur.1 - prev.1;
        (x.is_finite() && y.is_finite()).then_some((x, y))
    }

    // Implicit repetition: a number-starting segment reuses the
    // last command (M/m become L/l after their first pair).
    let mut cmd: Option<char> = None;
    loop {
        while let Some(&c) = chars.peek() {
            if c == ' ' || c == ',' || c == '\n' || c == '\r' || c == '\t' {
                chars.next();
            } else {
                break;
            }
        }
        let Some(&c) = chars.peek() else { break };
        let effective = if c.is_alphabetic() {
            if !matches!(
                c,
                'M' | 'm'
                    | 'L'
                    | 'l'
                    | 'H'
                    | 'h'
                    | 'V'
                    | 'v'
                    | 'C'
                    | 'c'
                    | 'S'
                    | 's'
                    | 'Q'
                    | 'q'
                    | 'T'
                    | 't'
                    | 'A'
                    | 'a'
                    | 'Z'
                    | 'z'
            ) {
                // Unknown command letter: drop the whole path
                // (lenient-invalid semantics) instead of silently
                // misinterpreting the remaining numbers.
                return None;
            }
            chars.next();
            cmd = Some(c);
            c
        } else {
            cmd?
        };
        match effective {
            'M' => {
                cur_x = parse_num(&mut chars)?;
                cur_y = parse_num(&mut chars)?;
                emit!(path.move_to(cur_x, cur_y));
                start_x = cur_x;
                start_y = cur_y;
                prev_cubic_c2 = None;
                prev_quad_c = None;
                cmd = Some('L');
            }
            'm' => {
                let dx = parse_num(&mut chars)?;
                let dy = parse_num(&mut chars)?;
                cur_x = add(cur_x, dx)?;
                cur_y = add(cur_y, dy)?;
                emit!(path.move_to(cur_x, cur_y));
                start_x = cur_x;
                start_y = cur_y;
                prev_cubic_c2 = None;
                prev_quad_c = None;
                cmd = Some('l');
            }
            'L' => {
                cur_x = parse_num(&mut chars)?;
                cur_y = parse_num(&mut chars)?;
                emit!(path.line_to(cur_x, cur_y));
                prev_cubic_c2 = None;
                prev_quad_c = None;
            }
            'l' => {
                let dx = parse_num(&mut chars)?;
                let dy = parse_num(&mut chars)?;
                cur_x = add(cur_x, dx)?;
                cur_y = add(cur_y, dy)?;
                emit!(path.line_to(cur_x, cur_y));
                prev_cubic_c2 = None;
                prev_quad_c = None;
            }
            'H' => {
                cur_x = parse_num(&mut chars)?;
                emit!(path.line_to(cur_x, cur_y));
                prev_cubic_c2 = None;
                prev_quad_c = None;
            }
            'h' => {
                let dx = parse_num(&mut chars)?;
                cur_x = add(cur_x, dx)?;
                emit!(path.line_to(cur_x, cur_y));
                prev_cubic_c2 = None;
                prev_quad_c = None;
            }
            'V' => {
                cur_y = parse_num(&mut chars)?;
                emit!(path.line_to(cur_x, cur_y));
                prev_cubic_c2 = None;
                prev_quad_c = None;
            }
            'v' => {
                let dy = parse_num(&mut chars)?;
                cur_y = add(cur_y, dy)?;
                emit!(path.line_to(cur_x, cur_y));
                prev_cubic_c2 = None;
                prev_quad_c = None;
            }
            'C' => {
                let c1x = parse_num(&mut chars)?;
                let c1y = parse_num(&mut chars)?;
                let c2x = parse_num(&mut chars)?;
                let c2y = parse_num(&mut chars)?;
                cur_x = parse_num(&mut chars)?;
                cur_y = parse_num(&mut chars)?;
                emit!(path.cubic_to(c1x, c1y, c2x, c2y, cur_x, cur_y));
                prev_cubic_c2 = Some((c2x, c2y));
                prev_quad_c = None;
            }
            'c' => {
                let c1x = add(cur_x, parse_num(&mut chars)?)?;
                let c1y = add(cur_y, parse_num(&mut chars)?)?;
                let c2x = add(cur_x, parse_num(&mut chars)?)?;
                let c2y = add(cur_y, parse_num(&mut chars)?)?;
                cur_x = add(cur_x, parse_num(&mut chars)?)?;
                cur_y = add(cur_y, parse_num(&mut chars)?)?;
                emit!(path.cubic_to(c1x, c1y, c2x, c2y, cur_x, cur_y));
                prev_cubic_c2 = Some((c2x, c2y));
                prev_quad_c = None;
            }
            'S' => {
                let c1 = match prev_cubic_c2 {
                    Some(p) => reflect(p, (cur_x, cur_y))?,
                    None => (cur_x, cur_y),
                };
                let c2x = parse_num(&mut chars)?;
                let c2y = parse_num(&mut chars)?;
                cur_x = parse_num(&mut chars)?;
                cur_y = parse_num(&mut chars)?;
                emit!(path.cubic_to(c1.0, c1.1, c2x, c2y, cur_x, cur_y));
                prev_cubic_c2 = Some((c2x, c2y));
                prev_quad_c = None;
            }
            's' => {
                let c1 = match prev_cubic_c2 {
                    Some(p) => reflect(p, (cur_x, cur_y))?,
                    None => (cur_x, cur_y),
                };
                let c2x = add(cur_x, parse_num(&mut chars)?)?;
                let c2y = add(cur_y, parse_num(&mut chars)?)?;
                cur_x = add(cur_x, parse_num(&mut chars)?)?;
                cur_y = add(cur_y, parse_num(&mut chars)?)?;
                emit!(path.cubic_to(c1.0, c1.1, c2x, c2y, cur_x, cur_y));
                prev_cubic_c2 = Some((c2x, c2y));
                prev_quad_c = None;
            }
            'Q' => {
                let cx = parse_num(&mut chars)?;
                let cy = parse_num(&mut chars)?;
                cur_x = parse_num(&mut chars)?;
                cur_y = parse_num(&mut chars)?;
                emit!(path.quad_to(cx, cy, cur_x, cur_y));
                prev_quad_c = Some((cx, cy));
                prev_cubic_c2 = None;
            }
            'q' => {
                let cx = add(cur_x, parse_num(&mut chars)?)?;
                let cy = add(cur_y, parse_num(&mut chars)?)?;
                cur_x = add(cur_x, parse_num(&mut chars)?)?;
                cur_y = add(cur_y, parse_num(&mut chars)?)?;
                emit!(path.quad_to(cx, cy, cur_x, cur_y));
                prev_quad_c = Some((cx, cy));
                prev_cubic_c2 = None;
            }
            'T' => {
                let c = match prev_quad_c {
                    Some(p) => reflect(p, (cur_x, cur_y))?,
                    None => (cur_x, cur_y),
                };
                cur_x = parse_num(&mut chars)?;
                cur_y = parse_num(&mut chars)?;
                emit!(path.quad_to(c.0, c.1, cur_x, cur_y));
                prev_quad_c = Some(c);
                // Per SVG, T/t resets the cubic reflection state so a
                // following S/s reflects the current point instead.
                prev_cubic_c2 = None;
            }
            't' => {
                let c = match prev_quad_c {
                    Some(p) => reflect(p, (cur_x, cur_y))?,
                    None => (cur_x, cur_y),
                };
                cur_x = add(cur_x, parse_num(&mut chars)?)?;
                cur_y = add(cur_y, parse_num(&mut chars)?)?;
                emit!(path.quad_to(c.0, c.1, cur_x, cur_y));
                prev_quad_c = Some(c);
                prev_cubic_c2 = None;
            }
            'A' | 'a' => {
                let rx = parse_num(&mut chars)?;
                let ry = parse_num(&mut chars)?;
                let rot = parse_num(&mut chars)?;
                let large = parse_flag(&mut chars)?;
                let sweep = parse_flag(&mut chars)?;
                let (ex, ey) = if effective == 'A' {
                    (parse_num(&mut chars)?, parse_num(&mut chars)?)
                } else {
                    (
                        add(cur_x, parse_num(&mut chars)?)?,
                        add(cur_y, parse_num(&mut chars)?)?,
                    )
                };
                let segments = arc_to_cubics((cur_x, cur_y), rx, ry, rot, large, sweep, (ex, ey));
                if segments.iter().any(|c| {
                    !(c.0.is_finite()
                        && c.1.is_finite()
                        && c.2.is_finite()
                        && c.3.is_finite()
                        && c.4.is_finite()
                        && c.5.is_finite())
                }) {
                    return None;
                }
                for (c1x, c1y, c2x, c2y, px, py) in segments {
                    emit!(path.cubic_to(c1x, c1y, c2x, c2y, px, py));
                }
                cur_x = ex;
                cur_y = ey;
                prev_cubic_c2 = None;
                prev_quad_c = None;
            }
            'Z' | 'z' => {
                emit!(path.close());
                cur_x = start_x;
                cur_y = start_y;
                prev_cubic_c2 = None;
                prev_quad_c = None;
                cmd = None;
            }
            _ => unreachable!("pre-checked command set"),
        }
    }
    Some(path)
}

/// SVG elliptical-arc endpoint parameterization (spec F.6.5)
/// converted to cubic segments of at most 90 degrees each.
/// Returns `(c1x, c1y, c2x, c2y, x, y)` per segment.
fn arc_to_cubics(
    p0: (f32, f32),
    rx_in: f32,
    ry_in: f32,
    rot_deg: f32,
    large_arc: bool,
    sweep: bool,
    p1: (f32, f32),
) -> Vec<(f32, f32, f32, f32, f32, f32)> {
    let (x1, y1) = (f64::from(p0.0), f64::from(p0.1));
    let (x2, y2) = (f64::from(p1.0), f64::from(p1.1));
    let mut rx = f64::from(rx_in.abs());
    let mut ry = f64::from(ry_in.abs());
    if rx == 0.0 || ry == 0.0 || (x1 == x2 && y1 == y2) {
        if x1 == x2 && y1 == y2 {
            return Vec::new();
        }
        // Degenerate radii: straight line as one cubic.
        let c1 = (x1 + (x2 - x1) / 3.0, y1 + (y2 - y1) / 3.0);
        let c2 = (x1 + 2.0 * (x2 - x1) / 3.0, y1 + 2.0 * (y2 - y1) / 3.0);
        return vec![(
            c1.0 as f32,
            c1.1 as f32,
            c2.0 as f32,
            c2.1 as f32,
            p1.0,
            p1.1,
        )];
    }
    let phi = f64::from(rot_deg).to_radians();
    let (sin_phi, cos_phi) = phi.sin_cos();
    let dx = (x1 - x2) / 2.0;
    let dy = (y1 - y2) / 2.0;
    let x1p = cos_phi * dx + sin_phi * dy;
    let y1p = -sin_phi * dx + cos_phi * dy;
    let lambda = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry);
    if lambda > 1.0 {
        let s = lambda.sqrt();
        rx *= s;
        ry *= s;
    }
    let num = rx * rx * ry * ry - rx * rx * y1p * y1p - ry * ry * x1p * x1p;
    let den = rx * rx * y1p * y1p + ry * ry * x1p * x1p;
    let sign = if large_arc != sweep { 1.0 } else { -1.0 };
    let coef = sign * (num.max(0.0) / den).sqrt();
    let cxp = coef * rx * y1p / ry;
    let cyp = coef * (-ry * x1p / rx);
    let cx = cos_phi * cxp - sin_phi * cyp + (x1 + x2) / 2.0;
    let cy = sin_phi * cxp + cos_phi * cyp + (y1 + y2) / 2.0;
    let ux = (x1p - cxp) / rx;
    let uy = (y1p - cyp) / ry;
    let theta1 = uy.atan2(ux);
    let vx = (-x1p - cxp) / rx;
    let vy = (-y1p - cyp) / ry;
    // atan2(cross, dot) form; normalize by sweep flag below.
    let cross = ux * vy - uy * vx;
    let dot = ux * vx + uy * vy;
    let mut dtheta = cross.atan2(dot);
    if !sweep && dtheta > 0.0 {
        dtheta -= 2.0 * std::f64::consts::PI;
    }
    if sweep && dtheta < 0.0 {
        dtheta += 2.0 * std::f64::consts::PI;
    }
    let segments = (dtheta.abs() / (std::f64::consts::FRAC_PI_2))
        .ceil()
        .max(1.0) as usize;
    let delta = dtheta / segments as f64;
    let kappa = (4.0 / 3.0) * (delta / 4.0).tan();
    let point = |th: f64| -> (f64, f64) {
        let px = rx * th.cos();
        let py = ry * th.sin();
        (
            cos_phi * px - sin_phi * py + cx,
            sin_phi * px + cos_phi * py + cy,
        )
    };
    let deriv = |th: f64| -> (f64, f64) {
        let dx = -rx * th.sin();
        let dy = ry * th.cos();
        (cos_phi * dx - sin_phi * dy, sin_phi * dx + cos_phi * dy)
    };
    let mut out = Vec::with_capacity(segments);
    for i in 0..segments {
        let t1 = theta1 + delta * i as f64;
        let t2 = theta1 + delta * (i + 1) as f64;
        let p_start = point(t1);
        let p_end = point(t2);
        let d1 = deriv(t1);
        let d2 = deriv(t2);
        out.push((
            (p_start.0 + kappa * d1.0) as f32,
            (p_start.1 + kappa * d1.1) as f32,
            (p_end.0 - kappa * d2.0) as f32,
            (p_end.1 - kappa * d2.1) as f32,
            p_end.0 as f32,
            p_end.1 as f32,
        ));
    }
    // Pin the final endpoint exactly (avoid accumulated drift).
    if let Some(last) = out.last_mut() {
        last.4 = p1.0;
        last.5 = p1.1;
    }
    out
}
