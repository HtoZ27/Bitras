/// One OpenType feature setting (F-102, audit B3/#9 remainder):
/// a 4-byte feature tag (`"liga"`, `"smcp"`, `"tnum"`, ...) and its
/// value (1 = on, 0 = off). Passed to the shaper via cosmic-text
/// `Attrs::font_features`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FontFeature {
    /// Four-byte OpenType feature tag.
    pub tag: [u8; 4],
    /// Feature value.
    pub value: u32,
}

impl FontFeature {
    /// Create a feature from a 4-character tag (e.g. `"liga"`), or
    /// `None` when `tag` is not exactly 4 bytes. This is the entry
    /// point for untrusted input (parsed CSS/font settings): it
    /// never panics (D-48 remainder).
    pub fn try_new(tag: &str, value: u32) -> Option<Self> {
        let bytes = tag.as_bytes();
        if bytes.len() != 4 {
            return None;
        }
        let mut tag_bytes = [0u8; 4];
        tag_bytes.copy_from_slice(bytes);
        Some(Self {
            tag: tag_bytes,
            value,
        })
    }

    /// Enable a feature (value 1), if `tag` is exactly 4 bytes.
    pub fn try_enable(tag: &str) -> Option<Self> {
        Self::try_new(tag, 1)
    }

    /// Disable a feature (value 0), if `tag` is exactly 4 bytes.
    pub fn try_disable(tag: &str) -> Option<Self> {
        Self::try_new(tag, 0)
    }
}

/// One OpenType variation-axis setting (F-121, audit #8):
/// a 4-byte axis tag (`"wght"`, `"wdth"`, `"opsz"`, ...) and the
/// axis value in font units. Applied at rasterization via the
/// vendored cosmic-text patch; shaping advances stay at the
/// default instance (documented subset).
#[derive(Debug, Clone, Copy)]
pub struct FontVariation {
    /// Four-byte OpenType axis tag.
    pub tag: [u8; 4],
    /// Axis value in font units (must be finite).
    pub value: f32,
}

impl FontVariation {
    /// Create a setting from a 4-character tag and value, or `None`
    /// when `tag` is not exactly 4 bytes or `value` is not finite.
    /// Never panics -- the entry point for untrusted input (D-48).
    pub fn try_new(tag: &str, value: f32) -> Option<Self> {
        let bytes = tag.as_bytes();
        if bytes.len() != 4 || !value.is_finite() {
            return None;
        }
        let mut tag_bytes = [0u8; 4];
        tag_bytes.copy_from_slice(bytes);
        Some(Self {
            tag: tag_bytes,
            value,
        })
    }
}

/// Canonical bit pattern for Eq/Hash agreement (B7-FontVariation):
/// -0.0 folds to 0.0 and every NaN folds to one canonical NaN, so
/// the manual `Eq` is a true equivalence (derived f32 `PartialEq`
/// made NaN != NaN under a manual `Eq`).
fn fv_value_bits(v: f32) -> u32 {
    if v == 0.0 {
        0.0f32.to_bits()
    } else if v.is_nan() {
        0x7fc0_0000
    } else {
        v.to_bits()
    }
}

impl PartialEq for FontVariation {
    fn eq(&self, other: &Self) -> bool {
        self.tag == other.tag && fv_value_bits(self.value) == fv_value_bits(other.value)
    }
}

impl Eq for FontVariation {}

impl std::hash::Hash for FontVariation {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.tag.hash(state);
        fv_value_bits(self.value).hash(state);
    }
}

/// Describes a font by family name, weight, stretch, style, and
/// OpenType feature settings.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FontDescriptor {
    /// Font family name (e.g. "sans-serif", "monospace").
    pub family: String,
    /// Font weight (e.g. 400 = normal, 700 = bold).
    pub weight: u16,
    /// Font width/stretch on the OpenType 1-9 scale (5 = normal,
    /// 3 = condensed, 7 = expanded). Out-of-range values fall back to normal
    /// at shaping time.
    pub stretch: u16,
    /// Font style (0 = normal, 1 = italic, 2 = oblique).
    pub style: u8,
    /// OpenType feature settings for shaping (F-102). Empty = font
    /// defaults. Participates in layout-cache keys via `Hash`.
    pub features: Vec<FontFeature>,
    /// Variation-axis settings for rasterization (F-121). Empty =
    /// font defaults. Participates in layout-cache keys via `Hash`.
    pub variations: Vec<FontVariation>,
}

impl FontDescriptor {
    /// Create a new font descriptor with normal stretch (5).
    pub fn new(family: &str, weight: u16, style: u8) -> Self {
        Self {
            family: family.to_string(),
            weight,
            stretch: 5,
            style,
            features: Vec::new(),
            variations: Vec::new(),
        }
    }

    /// Set the OpenType feature settings carried by this descriptor.
    pub fn with_features(mut self, features: Vec<FontFeature>) -> Self {
        self.features = features;
        self
    }

    /// Set the variation-axis settings carried by this descriptor.
    pub fn with_variations(mut self, variations: Vec<FontVariation>) -> Self {
        self.variations = variations;
        self
    }

    /// Set the OpenType width class (1-9; 5 = normal, 3 = condensed,
    /// 7 = expanded). Invalid values are treated as normal by the backends.
    pub fn with_stretch(mut self, stretch: u16) -> Self {
        self.stretch = stretch;
        self
    }
}

impl Default for FontDescriptor {
    fn default() -> Self {
        Self {
            family: "sans-serif".to_string(),
            weight: 400,
            stretch: 5,
            style: 0,
            features: Vec::new(),
            variations: Vec::new(),
        }
    }
}

/// Opaque handle indexing into the global image store.
///
/// The inner `u64` matches the ID type returned by [`crate::image_store::register_image`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ImageHandle(pub u64);

impl ImageHandle {
    /// An invalid handle (ID = 0).
    pub const INVALID: Self = Self(0);

    /// Create a new image handle.
    pub fn new(id: u64) -> Self {
        Self(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_font_descriptor_new() {
        let fd = FontDescriptor::new("mono", 700, 1);
        assert_eq!(fd.family, "mono");
        assert_eq!(fd.weight, 700);
        assert_eq!(fd.stretch, 5, "default stretch is normal");
        assert_eq!(fd.style, 1);
    }

    #[test]
    fn test_font_feature_new_disable_and_hash() {
        let f = FontFeature::try_new("liga", 1).expect("4-byte tag");
        assert_eq!(f.tag, *b"liga");
        assert_eq!(f.value, 1);
        assert_eq!(
            FontFeature::try_disable("smcp").expect("4-byte tag").value,
            0
        );
        assert_eq!(
            FontFeature::try_enable("tnum").expect("4-byte tag").value,
            1
        );
        // Features participate in descriptor identity (layout cache keys).
        let a = FontDescriptor::new("sans", 400, 0);
        let b = a
            .clone()
            .with_features(vec![FontFeature::try_disable("liga").expect("4-byte tag")]);
        assert_ne!(a, b);
        assert!(a.features.is_empty());
    }

    #[test]
    fn test_font_feature_try_new_never_panics() {
        // D-48 remainder: untrusted tags take the non-panicking path.
        assert_eq!(FontFeature::try_new("lig", 1), None);
        assert_eq!(FontFeature::try_new("ligature", 1), None);
        assert_eq!(FontFeature::try_new("", 1), None);
        assert_eq!(
            FontFeature::try_new("liga", 1),
            Some(FontFeature {
                tag: *b"liga",
                value: 1
            })
        );
        assert_eq!(FontFeature::try_enable("smcp").map(|f| f.value), Some(1));
        assert_eq!(FontFeature::try_disable("smcp").map(|f| f.value), Some(0));
        assert_eq!(FontFeature::try_enable("x"), None);
        // Variation twin: bad tag and non-finite value both rejected.
        assert_eq!(
            FontVariation::try_new("wght", 700.0).map(|v| v.value),
            Some(700.0)
        );
        assert_eq!(FontVariation::try_new("wg", 700.0), None);
        assert_eq!(FontVariation::try_new("wght", f32::NAN), None);
        assert_eq!(FontVariation::try_new("wght", f32::INFINITY), None);
    }

    #[test]
    fn test_font_descriptor_default() {
        let fd = FontDescriptor::default();
        assert_eq!(fd.family, "sans-serif");
        assert_eq!(fd.weight, 400);
        assert_eq!(fd.stretch, 5);
        assert_eq!(fd.style, 0);
    }

    #[test]
    fn test_font_descriptor_equality() {
        let a = FontDescriptor::new("sans", 400, 0);
        let b = FontDescriptor::new("sans", 400, 0);
        assert_eq!(a, b);
    }

    #[test]
    fn test_d21_stretch_participates_in_identity_and_hash() {
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};

        let hash = |fd: &FontDescriptor| {
            let mut h = DefaultHasher::new();
            fd.hash(&mut h);
            h.finish()
        };
        let normal = FontDescriptor::new("sans-serif", 400, 0);
        let condensed = normal.clone().with_stretch(3);
        let expanded = normal.clone().with_stretch(7);
        assert_eq!(condensed.stretch, 3);
        assert_eq!(expanded.stretch, 7);
        assert_ne!(normal, condensed, "stretch must affect equality");
        assert_ne!(condensed, expanded);
        assert_ne!(
            hash(&normal),
            hash(&condensed),
            "stretch must affect layout-cache keys"
        );
    }

    #[test]
    fn test_image_handle_new() {
        let h = ImageHandle::new(42);
        assert_eq!(h.0, 42);
    }

    #[test]
    fn test_image_handle_equality() {
        assert_eq!(ImageHandle::new(1), ImageHandle::new(1));
        assert_ne!(ImageHandle::new(1), ImageHandle::new(2));
    }

    #[test]
    fn test_image_handle_invalid() {
        assert_eq!(ImageHandle::INVALID.0, 0);
        assert_ne!(ImageHandle::INVALID, ImageHandle::new(1));
    }

    #[test]
    fn test_image_handle_hash() {
        use std::collections::HashSet;
        let mut set = HashSet::new();
        set.insert(ImageHandle::new(1));
        set.insert(ImageHandle::new(2));
        set.insert(ImageHandle::new(1)); // duplicate
        assert_eq!(
            set.len(),
            2,
            "duplicate handles should not increase set size"
        );
    }

    #[test]
    fn test_font_descriptor_clone_independence() {
        let a = FontDescriptor::new("mono", 700, 1);
        let b = a.clone();
        assert_eq!(a, b);
        // They should be independent
        assert_eq!(b.family, "mono");
        assert_eq!(b.weight, 700);
    }

    #[test]
    fn font_variation_hash_consistent_with_eq() {
        // F-146 audit: -0.0 == 0.0 under Eq but hashed differently
        // via to_bits, breaking HashMap lookups across zero signs.
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};
        let neg = FontVariation::try_new("wght", -0.0).expect("valid axis");
        let pos = FontVariation::try_new("wght", 0.0).expect("valid axis");
        assert_eq!(neg, pos);
        let hash_of = |v: &FontVariation| {
            let mut h = DefaultHasher::new();
            v.hash(&mut h);
            h.finish()
        };
        assert_eq!(hash_of(&neg), hash_of(&pos));
    }
}
