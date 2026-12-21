//! read-meta: trend analyzer for bitras frame-metadata JSON.
//!
//! Reads screenshot sidecar files (`compositor.rs` meta JSON) or
//! `ram_baseline` frame arrays and judges cache stability across frames:
//! shape/L2 entries must stay constant and post-warmup `swash_calls` must be
//! zero for identical frames. std-only, zero dependencies.
//!
//! Usage: read-meta [--warmup N] <meta.json>...
//!        read-meta --compare [--warmup N] <a.json> <b.json>
//! Exit codes mirror compare-png: 0 STABLE, 1 REVIEW, 2 FAIL.
//! `--compare` prints a per-metric median/max/p95 table with a B/A ratio
//! and a WIN|LOSS|TIE verdict per metric (lower is better); exit 0.

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::ExitCode;

/// One parsed frame record. Missing numeric fields default to `None`
/// (metric skipped) rather than failing the whole file.
#[derive(Default, Debug, Clone)]
struct Frame {
    frame: u64,
    nodes: u64,
    commands: u64,
    raster_us: u64,
    /// L2 per-frame glyph entries (`cache_entries` sidecar name or
    /// `glyph_cache_entries` extended name).
    l2_entries: Option<u64>,
    shape_entries: Option<u64>,
    swash_calls: Option<u64>,
    cache_hits: Option<u64>,
    cache_misses: Option<u64>,
    rss_kb: Option<u64>,
}

/// Minimal flat-JSON object parser: extracts `"key": number|"string"` pairs.
/// Input is machine-generated (sidecar / baseline harness) -- flat, no nesting
/// except the optional top-level array handled by [`split_objects`].
fn parse_object(s: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'"' {
            let ks = i + 1;
            let mut ke = ks;
            while ke < b.len() && b[ke] != b'"' {
                ke += 1;
            }
            if ke >= b.len() {
                break;
            }
            let key = &s[ks..ke];
            let mut j = ke + 1;
            while j < b.len() && (b[j] == b' ' || b[j] == b'\t' || b[j] == b':') {
                j += 1;
            }
            if j >= b.len() {
                break;
            }
            let val = if b[j] == b'"' {
                let vs = j + 1;
                let mut ve = vs;
                while ve < b.len() && b[ve] != b'"' {
                    ve += 1;
                }
                let v = s[vs..ve.min(b.len())].to_string();
                i = ve + 1;
                v
            } else {
                let mut ve = j;
                while ve < b.len() && !matches!(b[ve], b',' | b'}' | b']') {
                    ve += 1;
                }
                let v = s[j..ve].trim().to_string();
                i = ve;
                v
            };
            map.insert(key.to_string(), val);
        } else {
            i += 1;
        }
    }
    map
}

/// Split file content into top-level `{...}` objects (single object or array).
fn split_objects(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut start = None;
    for (i, c) in s.char_indices() {
        match c {
            '{' => {
                if depth == 0 {
                    start = Some(i);
                }
                depth += 1;
            }
            '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    if let Some(st) = start.take() {
                        out.push(&s[st..=i]);
                    }
                }
            }
            _ => {}
        }
    }
    out
}

fn num(map: &HashMap<String, String>, key: &str) -> Option<u64> {
    map.get(key)?.trim().parse::<u64>().ok()
}

fn to_frame(map: &HashMap<String, String>) -> Frame {
    let mut f = Frame {
        frame: num(map, "frame").unwrap_or(0),
        nodes: num(map, "nodes").unwrap_or(0),
        commands: num(map, "commands").unwrap_or(0),
        raster_us: num(map, "raster_us").unwrap_or(0),
        shape_entries: num(map, "shape_cache_entries"),
        swash_calls: num(map, "swash_calls"),
        cache_hits: num(map, "cache_hits"),
        cache_misses: num(map, "cache_misses"),
        rss_kb: num(map, "rss_kb"),
        ..Default::default()
    };
    // Sidecar names `cache_entries`, harness names `glyph_cache_entries`.
    f.l2_entries = num(map, "cache_entries").or_else(|| num(map, "glyph_cache_entries"));
    f
}

fn const_after_warmup(vals: &[Option<u64>]) -> bool {
    let mut it = vals.iter().flatten();
    match it.next() {
        None => true, // metric absent -- skip, don't fail
        Some(first) => it.all(|v| v == first),
    }
}

/// Metrics compared by `--compare` (lower is better for all of them).
const COMPARE_METRICS: [&str; 13] = [
    // Raster budget.
    "raster_us",
    "rect_us",
    "border_us",
    "record_us",
    "frame_us",
    "text_shape_us",
    "swash_us",
    "blit_us",
    // R2 RAM gate: before/after RAM must be judged on these, not just timing.
    "rss_kb",
    "hwm_kb",
    "shape_cache_bytes",
    "shape_cache_entries",
    "glyph_count",
];

/// (median, max, p95) of a series. Empty series -> None.
fn series_stats(vals: &[u64]) -> Option<(u64, u64, u64)> {
    if vals.is_empty() {
        return None;
    }
    let mut sorted = vals.to_vec();
    sorted.sort_unstable();
    let median = sorted[sorted.len() / 2];
    let max = *sorted.last().unwrap_or(&0);
    let p95 = sorted[(sorted.len() * 95 / 100).min(sorted.len() - 1)];
    Some((median, max, p95))
}

/// Verdict for a candidate/baseline median ratio (lower is better).
fn compare_verdict(ratio: f64) -> &'static str {
    if ratio < 0.95 {
        "WIN"
    } else if ratio > 1.05 {
        "LOSS"
    } else {
        "TIE"
    }
}

/// Load one file's frames as raw field maps (sorted by frame, warmup skipped).
fn load_maps(path: &PathBuf, warmup: usize) -> Result<Vec<HashMap<String, String>>, String> {
    let data = std::fs::read_to_string(path)
        .map_err(|e| format!("Error reading {}: {e}", path.display()))?;
    let mut objs: Vec<(u64, HashMap<String, String>)> = split_objects(&data)
        .iter()
        .map(|o| {
            let m = parse_object(o);
            let f = num(&m, "frame").unwrap_or(0);
            (f, m)
        })
        .collect();
    if objs.is_empty() {
        return Err(format!("No JSON object in {}", path.display()));
    }
    objs.sort_by_key(|(f, _)| *f);
    let maps: Vec<HashMap<String, String>> = objs.into_iter().map(|(_, m)| m).collect();
    Ok(if warmup > 0 {
        maps.into_iter().skip(warmup).collect()
    } else {
        maps
    })
}

fn run_compare(a_path: &PathBuf, b_path: &PathBuf, warmup: usize) -> ExitCode {
    let a_maps = match load_maps(a_path, warmup) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    let b_maps = match load_maps(b_path, warmup) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    println!("read-meta compare:");
    println!(
        "  baseline:  {} ({} frames, warmup skipped: {warmup})",
        a_path.display(),
        a_maps.len()
    );
    println!(
        "  candidate: {} ({} frames, warmup skipped: {warmup})",
        b_path.display(),
        b_maps.len()
    );
    println!(
        "  {:<20} {:>10} {:>10} {:>10} {:>10} {:>10} {:>10} {:>8} verdict",
        "metric", "med_a", "max_a", "p95_a", "med_b", "max_b", "p95_b", "ratio"
    );
    let mut rows = 0;
    for metric in COMPARE_METRICS {
        let a: Vec<u64> = a_maps.iter().filter_map(|m| num(m, metric)).collect();
        let b: Vec<u64> = b_maps.iter().filter_map(|m| num(m, metric)).collect();
        let (Some((med_a, max_a, p95_a)), Some((med_b, max_b, p95_b))) =
            (series_stats(&a), series_stats(&b))
        else {
            continue;
        };
        let ratio = med_b as f64 / med_a.max(1) as f64;
        println!(
            "  {metric:<20} {med_a:>10} {max_a:>10} {p95_a:>10} {med_b:>10} {max_b:>10} {p95_b:>10} {ratio:>8.3} {}",
            compare_verdict(ratio)
        );
        rows += 1;
    }
    if rows == 0 {
        eprintln!("No common metrics in the two files");
        return ExitCode::from(2);
    }
    ExitCode::from(0)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let mut warmup = 0usize;
    let mut compare = false;
    let mut files: Vec<PathBuf> = Vec::new();
    let mut it = args.iter().skip(1);
    while let Some(a) = it.next() {
        if a == "--warmup" {
            match it.next().and_then(|v| v.parse::<usize>().ok()) {
                Some(n) => warmup = n,
                None => {
                    eprintln!("--warmup needs a number");
                    return ExitCode::from(2);
                }
            }
        } else if a == "--compare" {
            compare = true;
        } else if a == "--help" || a == "-h" {
            eprintln!("Usage: read-meta [--warmup N] <meta.json>...");
            eprintln!("       read-meta --compare [--warmup N] <a.json> <b.json>");
            return ExitCode::from(2);
        } else {
            files.push(PathBuf::from(a));
        }
    }
    if files.is_empty() {
        eprintln!("Usage: read-meta [--warmup N] <meta.json>...");
        eprintln!("       read-meta --compare [--warmup N] <a.json> <b.json>");
        return ExitCode::from(2);
    }
    if compare {
        if files.len() != 2 {
            eprintln!("--compare needs exactly two files: <a.json> <b.json>");
            return ExitCode::from(2);
        }
        return run_compare(&files[0], &files[1], warmup);
    }

    let mut frames: Vec<Frame> = Vec::new();
    for path in &files {
        let data = match std::fs::read_to_string(path) {
            Ok(d) => d,
            Err(e) => {
                eprintln!("Error reading {}: {e}", path.display());
                return ExitCode::from(2);
            }
        };
        let objs = split_objects(&data);
        if objs.is_empty() {
            eprintln!("No JSON object in {}", path.display());
            return ExitCode::from(2);
        }
        for o in objs {
            frames.push(to_frame(&parse_object(o)));
        }
    }
    // Order by frame number when present, else keep file order.
    frames.sort_by_key(|f| f.frame);
    if warmup > 0 {
        frames = frames.into_iter().skip(warmup).collect();
    }
    if frames.is_empty() {
        eprintln!("No frames left after --warmup {warmup}");
        return ExitCode::from(2);
    }

    let l2: Vec<Option<u64>> = frames.iter().map(|f| f.l2_entries).collect();
    let l1: Vec<Option<u64>> = frames.iter().map(|f| f.shape_entries).collect();
    let swash: Vec<Option<u64>> = frames.iter().map(|f| f.swash_calls).collect();
    let raster: Vec<u64> = frames.iter().map(|f| f.raster_us).collect();

    let l2_stable = const_after_warmup(&l2);
    let l1_stable = const_after_warmup(&l1);
    let post_swash: u64 = swash.iter().flatten().sum();

    let mut sorted = raster.clone();
    sorted.sort_unstable();
    let median = sorted[sorted.len() / 2].max(1);
    let max_raster = *sorted.last().unwrap_or(&0);
    let spike = max_raster > median.saturating_mul(3);

    let show = |v: &[Option<u64>]| match (v.iter().flatten().min(), v.iter().flatten().max()) {
        (Some(lo), Some(hi)) => format!("{lo}..{hi}"),
        _ => "n/a".to_string(),
    };

    println!("read-meta report:");
    println!("  files:  {}", files.len());
    println!("  frames: {} (warmup skipped: {warmup})", frames.len());
    println!(
        "  nodes:    {}",
        show(&frames.iter().map(|f| Some(f.nodes)).collect::<Vec<_>>())
    );
    println!(
        "  commands: {}",
        show(&frames.iter().map(|f| Some(f.commands)).collect::<Vec<_>>())
    );
    println!("  l2_entries:    {} stable={l2_stable}", show(&l2));
    println!("  shape_entries: {} stable={l1_stable}", show(&l1));
    println!("  swash_calls post-warmup total: {post_swash}");
    let hits: u64 = frames.iter().filter_map(|f| f.cache_hits).sum();
    let misses: u64 = frames.iter().filter_map(|f| f.cache_misses).sum();
    if hits + misses > 0 {
        let rate = hits as f64 * 100.0 / (hits + misses) as f64;
        println!("  l2 hit-rate: {rate:.1}% ({hits} hits / {misses} misses)");
    }
    println!("  raster_us: median={median} max={max_raster} spike={spike}");
    if let (Some(lo), Some(hi)) = (
        frames.iter().filter_map(|f| f.rss_kb).min(),
        frames.iter().filter_map(|f| f.rss_kb).max(),
    ) {
        println!("  rss_kb: {lo}..{hi}");
    }

    if !l2_stable || !l1_stable {
        println!("  verdict: FAIL (cache entries grew across identical frames)");
        ExitCode::from(2)
    } else if post_swash > 0 {
        println!("  verdict: FAIL (shaping after warmup: swash_calls={post_swash})");
        ExitCode::from(2)
    } else if spike {
        println!("  verdict: REVIEW (raster spike >3x median)");
        ExitCode::from(1)
    } else {
        println!("  verdict: STABLE");
        ExitCode::from(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame_json(frame: u64, l2: u64, l1: u64, swash: u64, raster: u64) -> String {
        format!(
            r#"{{"frame":{frame},"nodes":100,"commands":150,"raster_us":{raster},"cache_entries":{l2},"shape_cache_entries":{l1},"swash_calls":{swash},"cache_hits":90,"cache_misses":10}}"#
        )
    }

    fn verdict_for(json: &str) -> &'static str {
        let frames: Vec<Frame> = split_objects(json)
            .iter()
            .map(|o| to_frame(&parse_object(o)))
            .collect();
        let l2: Vec<Option<u64>> = frames.iter().map(|f| f.l2_entries).collect();
        let l1: Vec<Option<u64>> = frames.iter().map(|f| f.shape_entries).collect();
        let swash: u64 = frames.iter().filter_map(|f| f.swash_calls).sum();
        if !const_after_warmup(&l2) || !const_after_warmup(&l1) || swash > 0 {
            "FAIL"
        } else {
            "STABLE"
        }
    }

    #[test]
    fn stable_frames_pass() {
        let j = (1..=3)
            .map(|f| frame_json(f, 42, 60, 0, 800))
            .collect::<Vec<_>>()
            .join(",");
        assert_eq!(verdict_for(&j), "STABLE");
    }

    #[test]
    fn growing_shape_entries_fail() {
        let j = [60, 61, 63]
            .iter()
            .enumerate()
            .map(|(i, e)| frame_json(i as u64 + 1, 42, *e, 0, 800))
            .collect::<Vec<_>>()
            .join(",");
        assert_eq!(verdict_for(&j), "FAIL");
    }

    #[test]
    fn post_warmup_swash_fails() {
        let j = (1..=3)
            .map(|f| frame_json(f, 42, 60, 2, 800))
            .collect::<Vec<_>>()
            .join(",");
        assert_eq!(verdict_for(&j), "FAIL");
    }

    #[test]
    fn sidecar_shape_parses() {
        // Exact sidecar shape from compositor.rs meta format (no extended fields).
        let j = r#"{"width":800,"height":200,"layout":"ara","layout_source":"detected","frame":7,"nodes":100,"commands":150,"raster_us":812,"cache_entries":42,"cache_hits":90,"cache_misses":10}"#;
        let f = to_frame(&parse_object(j));
        assert_eq!(f.frame, 7);
        assert_eq!(f.l2_entries, Some(42));
        assert_eq!(f.shape_entries, None); // absent -> skipped, not failed
    }

    #[test]
    fn array_input_splits() {
        let j = format!(
            "[{},{}]",
            frame_json(1, 42, 60, 0, 800),
            frame_json(2, 42, 60, 0, 810)
        );
        assert_eq!(split_objects(&j).len(), 2);
    }

    #[test]
    fn compare_stats_median_max_p95() {
        let v = vec![10u64, 30, 20, 40, 50];
        assert_eq!(series_stats(&v), Some((30, 50, 50)));
        assert_eq!(series_stats(&[]), None);
        let even = vec![4u64, 1, 3, 2];
        assert_eq!(series_stats(&even), Some((3, 4, 4)));
    }

    #[test]
    fn compare_verdict_thresholds() {
        assert_eq!(compare_verdict(0.40), "WIN");
        assert_eq!(compare_verdict(0.94), "WIN");
        assert_eq!(compare_verdict(0.95), "TIE");
        assert_eq!(compare_verdict(1.00), "TIE");
        assert_eq!(compare_verdict(1.05), "TIE");
        assert_eq!(compare_verdict(1.06), "LOSS");
        assert_eq!(compare_verdict(2.10), "LOSS");
    }

    #[test]
    fn compare_uses_common_metrics_only() {
        // `rect_us` present in A only -> skipped; `raster_us` in both -> row.
        let a = r#"[{"frame":1,"raster_us":2000,"rect_us":800}]"#;
        let b = r#"[{"frame":1,"raster_us":800}]"#;
        let am: Vec<_> = split_objects(a).iter().map(|o| parse_object(o)).collect();
        let bm: Vec<_> = split_objects(b).iter().map(|o| parse_object(o)).collect();
        let ra: Vec<u64> = am.iter().filter_map(|m| num(m, "rect_us")).collect();
        let rb: Vec<u64> = bm.iter().filter_map(|m| num(m, "rect_us")).collect();
        assert!(series_stats(&ra).is_some() && series_stats(&rb).is_none());
        let sa: Vec<u64> = am.iter().filter_map(|m| num(m, "raster_us")).collect();
        let sb: Vec<u64> = bm.iter().filter_map(|m| num(m, "raster_us")).collect();
        let ((med_a, _, _), (med_b, _, _)) =
            (series_stats(&sa).unwrap(), series_stats(&sb).unwrap());
        assert_eq!(compare_verdict(med_b as f64 / med_a as f64), "WIN");
    }
}
