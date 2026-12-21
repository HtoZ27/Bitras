//! Lottie animation parsing (easing + ParsedAnim) split
//! from `lib.rs` (WP-19 pure move).

use super::*;

pub(super) struct ParsedAnim {
    pub(super) base: AnimValue,
    pub(super) frames: Option<Vec<Keyframe>>,
}

pub(super) fn easing_for(
    out_kf: &Value,
    in_kf: &Value,
    dims: usize,
    label: &str,
    report: &mut Report,
) -> Interpolation {
    if out_kf.get("h").and_then(Value::as_i64) == Some(1) {
        return Interpolation::Hold;
    }
    let tangents =
        |kf: &Value, key: &str, sub: &str| -> Option<Vec<f64>> { nums(kf.get(key)?.get(sub)?) };
    let (ox, oy, ix, iy) = (
        tangents(out_kf, "o", "x"),
        tangents(out_kf, "o", "y"),
        tangents(in_kf, "i", "x"),
        tangents(in_kf, "i", "y"),
    );
    let (Some(ox), Some(oy), Some(ix), Some(iy)) = (ox, oy, ix, iy) else {
        return Interpolation::Linear;
    };
    // A length-1 tangent array is a shared handle across dimensions
    // (some exporters emit that); longer arrays must agree per dim.
    let agrees = |a: &[f64]| a.len() == 1 || (a.len() == dims && a.iter().all(|x| *x == a[0]));
    if !(agrees(&ox) && agrees(&oy) && agrees(&ix) && agrees(&iy)) {
        report.approx_once(format!("{label}: per-dimension easing linearized"));
        return Interpolation::Linear;
    }
    let (ox, oy, ix, iy) = (ox[0] as f32, oy[0] as f32, ix[0] as f32, iy[0] as f32);
    if !(0.0..=1.0).contains(&ox) || !(0.0..=1.0).contains(&ix) {
        report.approx_once(format!("{label}: easing handles out of range, linearized"));
        return Interpolation::Linear;
    }
    Interpolation::CubicBezier {
        out_x: ox,
        out_y: oy,
        in_x: ix,
        in_y: iy,
    }
}

/// Parse one Lottie animated property value (`"k"` payload).
/// `path_mode` selects the shape-object form; otherwise numeric
/// arrays. `conv` converts one static/sample value to `AnimValue`.
pub(super) fn parse_anim(
    k: &Value,
    ctx: &Ctx,
    path_mode: bool,
    conv: &dyn Fn(&Value) -> Option<AnimValue>,
    label: &str,
    report: &mut Report,
) -> Result<ParsedAnim, CompileError> {
    // Callers pass the whole property object (`{"a":..,"k":..}`);
    // unwrap to the payload when present.
    let k = k.get("k").unwrap_or(k);
    let is_keyframed = matches!(k.as_array(), Some(a) if a.first().is_some_and(Value::is_object));
    if !is_keyframed {
        let base = conv(k).ok_or_else(|| CompileError::InvalidValue(label.to_string()))?;
        return Ok(ParsedAnim { base, frames: None });
    }
    let arr = k.as_array().expect("checked above");
    if arr.is_empty() {
        return Err(CompileError::InvalidValue(label.to_string()));
    }
    // Morph topology gate. Strict (default): any vertex-count or
    // closedness change fails. Lenient (F-147 + D-43 remainder):
    // vertex-count changes resample to the minimum count and
    // closedness changes normalize to the first keyframe's
    // closedness (both reported in `report.approximated`).
    let mut lenient_k: Option<usize> = None;
    let mut lenient_closed: Option<bool> = None;
    if path_mode {
        fn sample(kf: &Value) -> Option<&Value> {
            kf.get("s")?.as_array()?.first()
        }
        let metas: Vec<Option<(usize, bool)>> = arr
            .iter()
            .map(|kf| sample(kf).and_then(shape_meta))
            .collect();
        if metas.iter().any(|m| m.is_none()) {
            return Err(CompileError::UnsupportedMorph(label.to_string()));
        }
        let first = metas[0].expect("non-empty checked");
        let closed_mismatch = metas.iter().any(|m| m.expect("checked").1 != first.1);
        let min_count = metas
            .iter()
            .map(|m| m.expect("checked").0)
            .min()
            .unwrap_or(0);
        let count_mismatch = metas.iter().any(|m| m.expect("checked").0 != first.0);
        if (closed_mismatch || count_mismatch) && !ctx.lenient_morph {
            return Err(CompileError::UnsupportedMorph(label.to_string()));
        }
        if count_mismatch || closed_mismatch {
            if min_count < 2 {
                return Err(CompileError::UnsupportedMorph(label.to_string()));
            }
            report.approx_once(format!(
                "{label}: morph topology normalized by resampling (lenient mode)"
            ));
            // One common count for every keyframe (the JSON vertex
            // minimum): closed-only normalization must resample to
            // the same k too, or flatten_path's per-keyframe point
            // counts differ and validation rejects the morph.
            lenient_k = Some(min_count);
            if closed_mismatch {
                lenient_closed = Some(first.1);
            }
        }
    }
    if arr.iter().any(|kf| kf.get("to").is_some()) {
        report.approx_once(format!(
            "{label}: spatial tangents ignored (linear interpolation)"
        ));
    }
    fn sample_of(kf: &Value, path_mode: bool) -> Option<&Value> {
        if path_mode {
            kf.get("s")?.as_array()?.first()
        } else {
            kf.get("s")
        }
    }
    let mut frames = Vec::with_capacity(arr.len());
    for (idx, kf) in arr.iter().enumerate() {
        let frame = kf
            .get("t")
            .and_then(num)
            .ok_or_else(|| CompileError::InvalidKeyframes(label.to_string()))?;
        let raw_value = sample_of(kf, path_mode)
            .and_then(conv)
            .ok_or_else(|| CompileError::InvalidValue(label.to_string()))?;
        let value = match (lenient_k.is_some() || lenient_closed.is_some(), &raw_value) {
            (true, AnimValue::Path(path)) => {
                let (pts, closed) = flatten_path(path);
                let k = lenient_k.unwrap_or(pts.len());
                let target_closed = lenient_closed.unwrap_or(closed);
                let points = trim_resample(&pts, target_closed, 0.0, 100.0, 0.0, k);
                let mut cmds = Vec::with_capacity(k + 1);
                if let Some((first_pt, rest)) = points.split_first() {
                    cmds.push(PathCommand::MoveTo(*first_pt));
                    cmds.extend(rest.iter().map(|p| PathCommand::LineTo(*p)));
                    if target_closed {
                        cmds.push(PathCommand::Close);
                    }
                }
                AnimValue::Path(Path::new(cmds))
            }
            _ => raw_value,
        };
        let interpolation = if idx + 1 < arr.len() {
            let dims = kf
                .get("s")
                .and_then(Value::as_array)
                .map_or(1, |a| a.len().max(1));
            easing_for(kf, &arr[idx + 1], dims, label, report)
        } else {
            Interpolation::Linear
        };
        frames.push(Keyframe::with_interpolation(
            ctx.time(frame),
            value,
            interpolation,
        ));
    }
    if frames.windows(2).any(|w| w[1].time <= w[0].time) {
        return Err(CompileError::InvalidKeyframes(label.to_string()));
    }
    let base = frames[0].value.clone();
    if frames.len() == 1 {
        return Ok(ParsedAnim { base, frames: None });
    }
    Ok(ParsedAnim {
        base,
        frames: Some(frames),
    })
}
