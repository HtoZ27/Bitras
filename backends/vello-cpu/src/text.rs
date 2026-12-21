//! Native text-run translation for `VelloCpuBackend`
//! (split from `lib.rs`, WP-19 pure move).

use super::*;

use vello_cpu::peniko::FontData;
use vello_cpu::Glyph;

/// Bounded cache of glyph-space outlines (glyph outlines depend on
/// font face, glyph, size, variations, weight and cache flags -- not
/// on pen position or subpixel bins). Rebuilding hinted outlines with
/// swash every frame is the dominant cost of native text runs.
const MAX_GLYPH_OUTLINE_CACHE_ENTRIES: usize = 4096;
const MAX_GLYPH_OUTLINE_CACHE_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone)]
pub(super) enum GlyphCacheValue {
    Outline { path: Arc<BezPath>, bbox: KRect },
    Empty,
}

impl GlyphCacheValue {
    fn bytes(&self) -> usize {
        match self {
            Self::Outline { path, .. } => {
                std::mem::size_of::<Self>()
                    + std::mem::size_of::<BezPath>()
                    + std::mem::size_of_val(path.elements())
            }
            _ => std::mem::size_of::<Self>(),
        }
    }
}

#[derive(Default)]
pub(super) struct GlyphOutlineCache {
    entries: HashMap<CacheKey, GlyphCacheValue>,
    bytes: usize,
    generation: u64,
    hits: u64,
    misses: u64,
    atlas_enabled: bool,
}

impl GlyphOutlineCache {
    pub(super) fn set_atlas_enabled(&mut self, enabled: bool) {
        self.atlas_enabled = enabled;
    }

    fn atlas_enabled(&self) -> bool {
        self.atlas_enabled
    }

    /// Drop every entry when the font generation moved (same policy
    /// as `LayoutCache`: a wholesale reset is the correct invalidation).
    pub(super) fn invalidate_stale_generation(&mut self, generation: u64) {
        if generation != self.generation {
            self.entries.clear();
            self.bytes = 0;
            self.generation = generation;
        }
    }

    pub(super) fn get(&mut self, key: &CacheKey) -> Option<GlyphCacheValue> {
        match self.entries.get(key) {
            Some(value) => {
                self.hits += 1;
                Some(value.clone())
            }
            None => {
                self.misses += 1;
                None
            }
        }
    }

    pub(super) fn insert(&mut self, key: CacheKey, value: GlyphCacheValue) {
        let new_bytes = value.bytes();
        if new_bytes > MAX_GLYPH_OUTLINE_CACHE_BYTES {
            return;
        }
        if let Some(old) = self.entries.remove(&key) {
            self.bytes = self.bytes.saturating_sub(old.bytes());
        }
        while self.entries.len() >= MAX_GLYPH_OUTLINE_CACHE_ENTRIES
            || self.bytes.saturating_add(new_bytes) > MAX_GLYPH_OUTLINE_CACHE_BYTES
        {
            let Some(victim) = self.entries.keys().next().copied() else {
                break;
            };
            if let Some(old) = self.entries.remove(&victim) {
                self.bytes = self.bytes.saturating_sub(old.bytes());
            }
        }
        self.bytes = self.bytes.saturating_add(new_bytes);
        self.entries.insert(key, value);
    }

    #[cfg(test)]
    pub(super) fn hits(&self) -> u64 {
        self.hits
    }

    #[cfg(test)]
    pub(super) fn misses(&self) -> u64 {
        self.misses
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    pub(super) fn bytes(&self) -> usize {
        self.bytes
    }
}

/// Option B prototype gate: `vello_cpu` 0.5 atlas caching is
/// experimental and allocates fixed 4096x4096 atlas pages (~64 MiB
/// RSS each), so it stays opt-in until parity is validated.
pub(super) fn glyph_atlas_enabled_from_env() -> bool {
    std::env::var("BITRAS_VELLO_CPU_GLYPH_ATLAS").is_ok_and(|value| {
        let value = value.trim();
        !(value.is_empty()
            || value == "0"
            || value.eq_ignore_ascii_case("false")
            || value.eq_ignore_ascii_case("off"))
    })
}

/// Normalized variation coordinates with the same precedence as
/// cosmic-text's swash path: explicit `variations` win per tag, and
/// the matched `wght` is added only when not overridden.
fn normalized_coords(font: &cosmic_text::Font, key: &CacheKey) -> Vec<i16> {
    let swash_font = font.as_swash();
    let variations = swash_font.variations();
    let wght_tag = swash::tag_from_bytes(b"wght");
    let mut settings: Vec<(swash::Tag, f32)> = key
        .variations
        .iter()
        .filter(|s| !s.is_empty())
        .map(|s| (swash::tag_from_bytes(&s.tag_bytes()), s.value()))
        .collect();
    if !settings.iter().any(|(tag, _)| *tag == wght_tag) {
        if let Some(variation) = variations.find_by_tag(wght_tag) {
            settings.push((
                wght_tag,
                f32::from(key.font_weight.0).clamp(variation.min_value(), variation.max_value()),
            ));
        }
    }
    if settings.is_empty() {
        Vec::new()
    } else {
        variations.normalized_coords(settings).collect()
    }
}

fn swash_outline(
    fs: &mut cosmic_text::FontSystem,
    scale_ctx: &mut swash::scale::ScaleContext,
    glyph: &cosmic_text::LayoutGlyph,
) -> Option<Arc<BezPath>> {
    let hinting_on = !glyph
        .cache_key_flags
        .contains(CacheKeyFlags::DISABLE_HINTING);
    let built = fs.db().with_face_data(glyph.font_id, |data, index| {
        let font = swash::FontRef::from_index(data, index as usize)?;
        let mut scaler = scale_ctx
            .builder(font)
            .size(glyph.font_size)
            .hint(hinting_on)
            .build();
        let outline = scaler.scale_outline(glyph.glyph_id)?;
        let mut bez = BezPath::new();
        use swash::zeno::PathData as _;
        for cmd in outline.path().commands() {
            match cmd {
                swash::zeno::Command::MoveTo(p) => bez.move_to(Point::new(p.x as f64, p.y as f64)),
                swash::zeno::Command::LineTo(p) => bez.line_to(Point::new(p.x as f64, p.y as f64)),
                swash::zeno::Command::QuadTo(p1, p2) => bez.quad_to(
                    Point::new(p1.x as f64, p1.y as f64),
                    Point::new(p2.x as f64, p2.y as f64),
                ),
                swash::zeno::Command::CurveTo(p1, p2, p3) => bez.curve_to(
                    Point::new(p1.x as f64, p1.y as f64),
                    Point::new(p2.x as f64, p2.y as f64),
                    Point::new(p3.x as f64, p3.y as f64),
                ),
                swash::zeno::Command::Close => bez.close_path(),
            }
        }
        Some(bez)
    });
    built.flatten().map(Arc::new)
}

fn fill_placed_outline(
    ctx: &mut RenderContext,
    outline: &BezPath,
    affine: Affine,
    color: Color,
    ink_shift: f64,
) {
    let m = if ink_shift != 0.0 {
        Affine::translate((0.0, ink_shift)) * affine
    } else {
        affine
    };
    ctx.set_paint(vello_color(color));
    let prev_transform = *ctx.transform();
    ctx.set_transform(prev_transform * m);
    ctx.fill_path(outline);
    ctx.set_transform(prev_transform);
}

/// F-277: shape one text run (shared `shape_run`) and fill its
/// glyph outlines natively. Returns false on color glyphs (the
/// caller falls the whole frame back to tiny-skia).
#[allow(clippy::too_many_arguments)]
pub(super) fn translate_text_run(
    ctx: &mut RenderContext,
    resources: &mut Resources,
    allow_atlas: bool,
    fs: &mut cosmic_text::FontSystem,
    swash_cache: &mut SwashCache,
    scale_ctx: &mut swash::scale::ScaleContext,
    layout_cache: &mut LayoutCache,
    glyph_outline_cache: &mut GlyphOutlineCache,
    buffer: &mut Buffer,
    glyph_pm_cache: &mut HashMap<CacheKey, Arc<Pixmap>>,
    sdf_pm_cache: &mut HashMap<(CacheKey, [u8; 4]), Arc<Pixmap>>,
    cmd: &RenderCommand,
) -> bool {
    let (
        text,
        rect,
        font_desc,
        font_size,
        color,
        h_align,
        v_align,
        direction,
        line_height,
        wrapping,
        letter_spacing,
        ellipsize,
        spans,
        fill_gradient,
        pattern_fill,
        sdf,
        hinting,
        text_path,
    ): TextRunFields<'_> = match cmd {
        RenderCommand::DrawTextRun {
            text,
            rect,
            font,
            font_size,
            color,
            horizontal_align,
            vertical_align,
            direction,
            line_height,
            wrapping,
            letter_spacing,
            ellipsize,
            spans,
            fill_gradient,
            pattern_fill,
            sdf,
            hinting,
            ..
        } => (
            text.as_str(),
            *rect,
            font,
            *font_size,
            *color,
            *horizontal_align,
            *vertical_align,
            *direction,
            *line_height,
            *wrapping,
            *letter_spacing,
            *ellipsize,
            spans.as_slice(),
            fill_gradient.as_ref(),
            pattern_fill.as_ref(),
            *sdf,
            *hinting,
            None,
        ),
        RenderCommand::DrawTextRunOnPath {
            text,
            rect,
            font,
            font_size,
            color,
            path,
            start_offset,
            right_side,
        } => (
            text.as_str(),
            *rect,
            font,
            *font_size,
            *color,
            TextAlign::Left,
            VerticalAlign::Baseline,
            TextDirection::Auto,
            None,
            TextWrap::None,
            0.0,
            EllipsizeMode::Off,
            &[][..],
            None,
            None,
            false,
            TextHinting::Default,
            Some((path, *start_offset, *right_side)),
        ),
        _ => return false,
    };

    let line_px = line_height
        .filter(|h| h.is_finite() && *h > 0.0)
        .unwrap_or(font_size * 1.2);
    let font_generation = bitras_fonts::version();
    layout_cache.invalidate_stale_generation(font_generation);
    glyph_outline_cache.invalidate_stale_generation(font_generation);
    let layout_key = text_layout_key(
        text,
        font_desc,
        font_size,
        color,
        h_align,
        direction,
        rect,
        line_height,
        wrapping,
        letter_spacing,
        ellipsize,
        spans,
        hinting,
    );
    let shaped = match layout_cache.get_touch(&layout_key) {
        Some(s) => s,
        None => {
            let s = shape_run(
                buffer,
                fs,
                &ShapeParams {
                    text,
                    rect,
                    font_desc,
                    font_size,
                    line_px,
                    color,
                    h_align,
                    direction,
                    wrapping,
                    letter_spacing,
                    ellipsize,
                    spans,
                    hinting,
                },
            );
            layout_cache.insert(&layout_key, s.clone());
            s
        }
    };
    let glyphs = shaped.glyphs;
    let max_advance = shaped.max_advance;
    let line_count = shaped.line_count;
    let highlights = shaped.highlights;
    let decorations = shaped.decorations;

    let total_h = line_count as f32 * line_px;
    let x_off = if wrapping != TextWrap::None
        || h_align == TextAlign::Justified
        || ellipsize != EllipsizeMode::Off
    {
        0.0
    } else {
        match h_align {
            TextAlign::Left => 0.0,
            TextAlign::Center => (rect.width - max_advance) * 0.5,
            TextAlign::Right => rect.width - max_advance,
            TextAlign::Justified => 0.0,
        }
    };
    let y_off = match v_align {
        VerticalAlign::Top | VerticalAlign::Center | VerticalAlign::Baseline => 0.0,
        VerticalAlign::Bottom => {
            if rect.height == 0.0 {
                -total_h
            } else {
                (rect.height - total_h).max(0.0)
            }
        }
    };
    let baseline_shift = if matches!(v_align, VerticalAlign::Baseline) {
        glyphs.first().map(|g| g.0).unwrap_or(0.0)
    } else {
        0.0
    };

    let text_path_len = match text_path {
        Some((p, _, true)) => bitras_core::tessellate::path_length(p),
        _ => 0.0,
    };

    struct AtlasGroup {
        key: CacheKey,
        color: Color,
        font_size: f32,
        font: FontData,
        coords: Vec<i16>,
        glyphs: Vec<Glyph>,
    }
    enum PlacedGlyph {
        Outline {
            outline: Arc<BezPath>,
            affine: Affine,
            color: Color,
        },
        Image {
            affine: Affine,
            image: Arc<Pixmap>,
        },
        Atlas(usize),
    }
    let mut placed: Vec<PlacedGlyph> = Vec::new();
    let mut atlas_groups: Vec<AtlasGroup> = Vec::new();
    let mut ink_min = f64::INFINITY;
    let mut ink_max = f64::NEG_INFINITY;
    let mut has_ink = false;
    let (cr, cg, cb, ca) = color.to_rgba8();
    let can_atlas_run = allow_atlas
        && glyph_outline_cache.atlas_enabled()
        && text_path.is_none()
        && fill_gradient.is_none()
        && pattern_fill.is_none()
        && !sdf
        && *ctx.transform() == Affine::IDENTITY
        && *ctx.paint_transform() == Affine::IDENTITY
        && matches!(ctx.fill_rule(), Fill::NonZero);

    for &(line_y, ref glyph) in &glyphs {
        let (abs_x, abs_y, glyph_rot) = if let Some((path, start_offset, right_side)) = text_path {
            let dist = if right_side {
                text_path_len - start_offset - glyph.x
            } else {
                start_offset + glyph.x
            };
            let Some(((pen_x, pen_y), (mut tx, mut ty))) =
                bitras_core::tessellate::path_point_at(path, dist)
            else {
                continue;
            };
            if right_side {
                tx = -tx;
                ty = -ty;
            }
            let (sn, cs) = ty.atan2(tx).sin_cos();
            (pen_x, pen_y, Some((cs, sn, pen_x, pen_y)))
        } else {
            (
                rect.x + glyph.x + x_off,
                rect.y + line_y + glyph.y + y_off - baseline_shift,
                None,
            )
        };

        let (mut cache_key, _pen_x, _pen_y) = CacheKey::new(
            glyph.font_id,
            glyph.glyph_id,
            glyph.font_size,
            (abs_x, abs_y),
            glyph.font_weight,
            glyph.cache_key_flags,
        );
        cache_key.variations = glyph.variations;

        let plain_solid_axis =
            pattern_fill.is_none() && fill_gradient.is_none() && !sdf && glyph_rot.is_none();
        let mut preloaded_img: Option<cosmic_text::SwashImage> = None;
        let mut plain_outline: Option<(Arc<BezPath>, KRect)> = None;
        if plain_solid_axis {
            let mut outline_key = cache_key;
            outline_key.x_bin = cosmic_text::SubpixelBin::Zero;
            outline_key.y_bin = cosmic_text::SubpixelBin::Zero;
            match glyph_outline_cache.get(&outline_key) {
                Some(GlyphCacheValue::Empty) => continue,
                Some(GlyphCacheValue::Outline { path, bbox }) => {
                    plain_outline = Some((path, bbox));
                }
                None => {
                    let Some(img) = bitras_fonts::glyph_image(swash_cache, fs, cache_key) else {
                        continue;
                    };
                    if matches!(img.content, SwashContent::Color) {
                        preloaded_img = Some(img);
                    } else if img.placement.width == 0 || img.placement.height == 0 {
                        glyph_outline_cache.insert(outline_key, GlyphCacheValue::Empty);
                        continue;
                    } else {
                        let Some(outline) = swash_outline(fs, scale_ctx, glyph) else {
                            glyph_outline_cache.insert(outline_key, GlyphCacheValue::Empty);
                            continue;
                        };
                        let bbox = outline.bounding_box();
                        let path = outline;
                        glyph_outline_cache.insert(
                            outline_key,
                            GlyphCacheValue::Outline {
                                path: path.clone(),
                                bbox,
                            },
                        );
                        plain_outline = Some((path, bbox));
                    }
                }
            }
        }

        if let Some((outline, bbox)) = plain_outline {
            let (gr, gg, gb, ga) = glyph
                .color_opt
                .map_or((cr, cg, cb, ca), |c| (c.r(), c.g(), c.b(), c.a()));
            let resolved_color = Color::rgba(
                gr as f32 / 255.0,
                gg as f32 / 255.0,
                gb as f32 / 255.0,
                ga as f32 / 255.0,
            );
            let atlas_ok = can_atlas_run
                && glyph.font_size > 0.0
                && glyph.font_size <= 128.0
                && !glyph.cache_key_flags.contains(CacheKeyFlags::FAKE_ITALIC)
                && !glyph.cache_key_flags.contains(CacheKeyFlags::PIXEL_FONT);
            if atlas_ok {
                let mut outline_key = cache_key;
                outline_key.x_bin = cosmic_text::SubpixelBin::Zero;
                outline_key.y_bin = cosmic_text::SubpixelBin::Zero;
                let group_key = CacheKey {
                    glyph_id: 0,
                    ..outline_key
                };
                let mut handled = false;
                if let Some(PlacedGlyph::Atlas(gi)) = placed.last() {
                    let group = &mut atlas_groups[*gi];
                    if group.key == group_key && group.color == resolved_color {
                        group.glyphs.push(Glyph {
                            id: u32::from(glyph.glyph_id),
                            x: abs_x,
                            y: abs_y,
                        });
                        handled = true;
                    }
                }
                if !handled {
                    if let Some(font_arc) = fs.get_font(glyph.font_id, glyph.font_weight) {
                        let coords = normalized_coords(&font_arc, &outline_key);
                        let font = font_arc.as_peniko();
                        let gi = atlas_groups.len();
                        atlas_groups.push(AtlasGroup {
                            key: group_key,
                            color: resolved_color,
                            font_size: glyph.font_size,
                            font,
                            coords,
                            glyphs: vec![Glyph {
                                id: u32::from(glyph.glyph_id),
                                x: abs_x,
                                y: abs_y,
                            }],
                        });
                        placed.push(PlacedGlyph::Atlas(gi));
                        handled = true;
                    }
                }
                if handled {
                    ink_min = ink_min.min(abs_y as f64 - bbox.y1);
                    ink_max = ink_max.max(abs_y as f64 - bbox.y0);
                    has_ink = true;
                    continue;
                }
            }
            let affine = Affine::new([1.0, 0.0, 0.0, -1.0, abs_x as f64, abs_y as f64]);
            // `plain_outline` is only populated for axis-aligned text:
            // flipping the glyph-space bbox yields the same ink range
            // without transforming the whole outline just to measure it.
            ink_min = ink_min.min(abs_y as f64 - bbox.y1);
            ink_max = ink_max.max(abs_y as f64 - bbox.y0);
            has_ink = true;
            placed.push(PlacedGlyph::Outline {
                outline,
                affine,
                color: resolved_color,
            });
            continue;
        }

        let img = match preloaded_img {
            Some(img) => img,
            None => {
                let Some(img) = bitras_fonts::glyph_image(swash_cache, fs, cache_key) else {
                    continue;
                };
                img
            }
        };
        if matches!(img.content, SwashContent::Color) {
            // F-299: color glyph as a cached bitmap paint. The
            // swash image is already at font-size resolution;
            // texel (0,0) lands at pen + (placement.left,
            // -placement.top), rotated to the path tangent when
            // on-path (no Y flip -- bitmap rows run downward).
            let (pw, ph) = (img.placement.width, img.placement.height);
            if pw == 0 || ph == 0 {
                continue;
            }
            let arc = match glyph_pm_cache.get(&cache_key) {
                Some(cached) => cached.clone(),
                None => {
                    let Some(pm) = pixmap_from_rgba(pw, ph, img.data.clone(), false) else {
                        continue;
                    };
                    // Bounded by entries and bytes (was: clear-all at
                    // 4096 entries, which thrashed the whole cache).
                    {
                        let new_bytes = pixmap_bytes(&pm);
                        while glyph_pm_cache.len() >= 4096
                            || cache_total_bytes(glyph_pm_cache) + new_bytes > 4 * 1024 * 1024
                        {
                            let Some(k) = glyph_pm_cache.keys().next().cloned() else {
                                break;
                            };
                            glyph_pm_cache.remove(&k);
                        }
                    }
                    glyph_pm_cache.insert(cache_key, pm.clone());
                    pm
                }
            };
            let (left, top) = (img.placement.left as f64, img.placement.top as f64);
            let affine = match glyph_rot {
                Some((cs, sn, pen_x, pen_y)) => {
                    Affine::translate((pen_x as f64, pen_y as f64))
                        * Affine::new([cs as f64, sn as f64, -(sn as f64), cs as f64, 0.0, 0.0])
                        * Affine::translate((left, -top))
                }
                // Software blits glyph bitmaps at floored
                // integer positions (F-112); snap to match.
                None => Affine::translate((
                    ((abs_x as f64) + left).floor(),
                    ((abs_y as f64) - top).floor(),
                )),
            };
            for (cx, cy) in [
                (0.0, 0.0),
                (pw as f64, 0.0),
                (0.0, ph as f64),
                (pw as f64, ph as f64),
            ] {
                let pt = affine * Point::new(cx, cy);
                ink_min = ink_min.min(pt.y);
                ink_max = ink_max.max(pt.y);
            }
            has_ink = true;
            placed.push(PlacedGlyph::Image { affine, image: arc });
            continue;
        }
        if img.placement.width == 0 || img.placement.height == 0 {
            continue;
        }
        // Shared per-glyph tint resolution (pattern > gradient >
        // span/run color), software order (F-300/F-301).
        let tint_rgba = |img: &cosmic_text::SwashImage| -> (u8, u8, u8, u8) {
            if let Some(pat) = pattern_fill {
                let cx =
                    abs_x + img.placement.left as f32 + img.placement.width as f32 * 0.5 - rect.x;
                let cy =
                    abs_y - img.placement.top as f32 + img.placement.height as f32 * 0.5 - rect.y;
                let (lx, ly) = bitras_core::image_store::pattern_point(pat.transform, cx, cy);
                bitras_core::image_store::sample_pattern(
                    pat.handle.0,
                    pat.repeat,
                    pat.tile_scale,
                    lx,
                    ly,
                )
                .map_or((cr, cg, cb, ca), |c| c.to_rgba8())
            } else if let Some(g) = fill_gradient {
                bitras_core::gradient::sample(g, abs_x + glyph.w * 0.5 - rect.x, abs_y - rect.y)
                    .to_rgba8()
            } else {
                glyph
                    .color_opt
                    .map_or((cr, cg, cb, ca), |c| (c.r(), c.g(), c.b(), c.a()))
            }
        };
        if sdf && matches!(img.content, SwashContent::Mask) {
            // F-301: SDF glyph as a cached tinted bitmap --
            // entry bytes mirror the software SDF path exactly
            // (pad -> signed distance -> coverage), drawn at the
            // floored integer position like its row blit.
            let (fr, fg, fb, fa) = tint_rgba(&img);
            let tint_key = [fr, fg, fb, fa];
            let arc = match sdf_pm_cache.get(&(cache_key, tint_key)) {
                Some(cached) => cached.clone(),
                None => {
                    let (padded, pw, ph) = bitras_core::sdf::pad_mask(
                        &img.data,
                        img.placement.width,
                        img.placement.height,
                        bitras_core::sdf::SDF_PADDING,
                    );
                    let dist = bitras_core::sdf::signed_distance(&padded, pw, ph);
                    let mut rgba = vec![0u8; (pw * ph) as usize * 4];
                    for (i, px) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                        let cov = bitras_core::sdf::coverage_from_distance(dist[i]);
                        px[3] = (cov * fa as f32).round().clamp(0.0, 255.0) as u8;
                        // Zero rgb at zero alpha: valid premul
                        // hygiene matching the software row
                        // blit's sa==0 skip (else vello composites
                        // the leaked straight rgb at alpha 0).
                        if px[3] == 0 {
                            px[0] = 0;
                            px[1] = 0;
                            px[2] = 0;
                        } else {
                            px[0] = fr;
                            px[1] = fg;
                            px[2] = fb;
                        }
                    }
                    let Some(pm) = pixmap_from_rgba(pw, ph, rgba, true) else {
                        continue;
                    };
                    {
                        let new_bytes = pixmap_bytes(&pm);
                        while sdf_pm_cache.len() >= 4096
                            || cache_total_bytes(sdf_pm_cache) + new_bytes > 4 * 1024 * 1024
                        {
                            let Some(k) = sdf_pm_cache.keys().next().cloned() else {
                                break;
                            };
                            sdf_pm_cache.remove(&k);
                        }
                    }
                    sdf_pm_cache.insert((cache_key, tint_key), pm.clone());
                    pm
                }
            };
            let pad = bitras_core::sdf::SDF_PADDING as f64;
            let (left, top) = (img.placement.left as f64, img.placement.top as f64);
            let affine = match glyph_rot {
                Some((cs, sn, pen_x, pen_y)) => {
                    Affine::translate((pen_x as f64, pen_y as f64))
                        * Affine::new([cs as f64, sn as f64, -(sn as f64), cs as f64, 0.0, 0.0])
                        * Affine::translate((left - pad, -top - pad))
                }
                None => Affine::translate((
                    ((abs_x as f64) + left - pad).floor(),
                    ((abs_y as f64) - top - pad).floor(),
                )),
            };
            let (pw, ph) = (f64::from(arc.width()), f64::from(arc.height()));
            for (cx, cy) in [(0.0, 0.0), (pw, 0.0), (0.0, ph), (pw, ph)] {
                let pt = affine * Point::new(cx, cy);
                ink_min = ink_min.min(pt.y);
                ink_max = ink_max.max(pt.y);
            }
            has_ink = true;
            placed.push(PlacedGlyph::Image { affine, image: arc });
            continue;
        }
        // Outline geometry does not depend on pen position or the
        // subpixel bins, so normalize those out of the key; keep the
        // face, glyph, size, weight, variations and hinting flags.
        let mut outline_key = cache_key;
        outline_key.x_bin = cosmic_text::SubpixelBin::Zero;
        outline_key.y_bin = cosmic_text::SubpixelBin::Zero;
        let outline = match glyph_outline_cache.get(&outline_key) {
            Some(GlyphCacheValue::Outline { path, .. }) => path,
            Some(GlyphCacheValue::Empty) => continue,
            None => {
                let Some(outline) = swash_outline(fs, scale_ctx, glyph) else {
                    glyph_outline_cache.insert(outline_key, GlyphCacheValue::Empty);
                    continue;
                };
                let bbox = outline.bounding_box();
                glyph_outline_cache.insert(
                    outline_key,
                    GlyphCacheValue::Outline {
                        path: outline.clone(),
                        bbox,
                    },
                );
                outline
            }
        };
        // Glyph-space (y-up outline) -> device (y-down): flip Y,
        // rotate to the path tangent when on-path, then translate
        // to the pen position.
        let affine = match glyph_rot {
            Some((cs, sn, pen_x, pen_y)) => Affine::new([
                cs as f64,
                sn as f64,
                sn as f64,
                -cs as f64,
                pen_x as f64,
                pen_y as f64,
            ]),
            None => Affine::new([1.0, 0.0, 0.0, -1.0, abs_x as f64, abs_y as f64]),
        };
        let bb = transform_path(outline.as_ref(), affine).bounding_box();
        ink_min = ink_min.min(bb.y0);
        ink_max = ink_max.max(bb.y1);
        has_ink = true;

        let (gr, gg, gb, ga) = tint_rgba(&img);
        placed.push(PlacedGlyph::Outline {
            outline,
            affine,
            color: Color::rgba(
                gr as f32 / 255.0,
                gg as f32 / 255.0,
                gb as f32 / 255.0,
                ga as f32 / 255.0,
            ),
        });
    }

    let ink_shift = match (v_align, has_ink) {
        (VerticalAlign::Center, true) => {
            rect.y as f64 + rect.height as f64 * 0.5 - (ink_min + ink_max) * 0.5
        }
        _ => 0.0,
    };

    // F-010: highlight backgrounds first.
    for h in &highlights {
        ctx.set_paint(vello_color(h.color));
        ctx.fill_rect(&KRect::new(
            (rect.x + h.x + x_off) as f64,
            (rect.y + h.line_top + y_off - baseline_shift) as f64 + ink_shift,
            (rect.x + h.x + x_off + h.w) as f64,
            (rect.y + h.line_top + y_off - baseline_shift + h.line_height) as f64 + ink_shift,
        ));
    }

    for g in placed {
        match g {
            PlacedGlyph::Image { affine, image: pm } => {
                let m = if ink_shift != 0.0 {
                    Affine::translate((0.0, ink_shift)) * affine
                } else {
                    affine
                };
                // F-299: bitmap glyph -- geometry is the texel rect
                // under the glyph affine; paint transform identity.
                let prev_transform = *ctx.transform();
                let prev_paint = *ctx.paint_transform();
                ctx.set_transform(prev_transform * m);
                ctx.set_paint_transform(Affine::IDENTITY);
                // Integer translations snap to nearest sampling
                // (software row-blit parity); rotated glyphs resample.
                let [a, b, c, d, _, _] = m.as_coeffs();
                let quality = if a == 1.0 && b == 0.0 && c == 0.0 && d == 1.0 {
                    ImageQuality::Low
                } else {
                    ImageQuality::Medium
                };
                ctx.set_paint(Brush::Image(VImage {
                    image: ImageSource::Pixmap(pm.clone()),
                    sampler: ImageSampler {
                        x_extend: Extend::Pad,
                        y_extend: Extend::Pad,
                        quality,
                        alpha: 1.0,
                    },
                }));
                ctx.fill_rect(&KRect::new(
                    0.0,
                    0.0,
                    f64::from(pm.width()),
                    f64::from(pm.height()),
                ));
                ctx.set_paint_transform(prev_paint);
                ctx.set_transform(prev_transform);
            }
            PlacedGlyph::Outline {
                outline,
                affine,
                color,
            } => {
                fill_placed_outline(ctx, outline.as_ref(), affine, color, ink_shift);
            }
            PlacedGlyph::Atlas(gi) => {
                let group = &atlas_groups[gi];
                ctx.set_paint(vello_color(group.color));
                let shift = ink_shift as f32;
                let glyphs = group.glyphs.iter().map(|g| Glyph {
                    id: g.id,
                    x: g.x,
                    y: g.y + shift,
                });
                let _ = ctx
                    .glyph_run(resources, &group.font)
                    .font_size(group.font_size)
                    .hint(!group.key.flags.contains(CacheKeyFlags::DISABLE_HINTING))
                    .normalized_coords(&group.coords)
                    .atlas_cache(true)
                    .fill_glyphs(glyphs);
            }
        }
    }

    // F-010: underline/strikethrough on top of the glyph ink.
    for d in &decorations {
        ctx.set_paint(vello_color(d.color));
        let y = (rect.y + d.baseline + y_off - baseline_shift - d.offset) as f64 + ink_shift;
        ctx.fill_rect(&KRect::new(
            (rect.x + d.x0 + x_off) as f64,
            y,
            (rect.x + d.x1 + x_off) as f64,
            y + d.thickness as f64,
        ));
    }
    true
}
