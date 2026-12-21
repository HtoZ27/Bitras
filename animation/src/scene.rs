//! The animation scene graph: flat node storage, hierarchical by
//! parent reference.
//!
//! Invariants enforced by validation (see `animation`): node ids
//! are a dense permutation of `0..n` (so evaluation state can be
//! indexed by `NodeId.0` directly), parents exist and are acyclic
//! with depth <= 1024, and every stored number is finite.

use alloc::string::String;
use alloc::vec::Vec;

use crate::animation::ValidationError;
use crate::math::{Color, Rect, Transform};
use crate::value::{Path, StrokeStyle};

/// Dense node identifier: in a validated scene the ids of the
/// `n` nodes are exactly `{0, ..., n-1}` in some order, assigned by
/// the builder/importer (external ids are remapped at import).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct NodeId(pub u32);

/// Symbolic image asset reference, resolved by the host (the
/// animation crate manages no asset store).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct AssetId(pub u32);

/// Plain-data font reference (family/weight/style), resolved by
/// the host into a concrete font descriptor.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct FontRef {
    pub family: String,
    /// Font weight (400 = normal, 700 = bold).
    pub weight: u16,
    /// Style (0 = normal, 1 = italic, 2 = oblique).
    pub style: u8,
}

/// What a node draws. `Group` contributes only transform/opacity
/// composition; it emits nothing itself.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum NodeKind {
    Group,
    Shape {
        /// Static base geometry (morphing replaces it from v0.2).
        path: Path,
        fill: Option<Color>,
        stroke: Option<StrokeStyle>,
    },
    Image {
        asset_id: AssetId,
        rect: Rect,
    },
    Text {
        content: String,
        rect: Rect,
        font: Option<FontRef>,
        font_size: f32,
        color: Color,
    },
}

/// One scene node. `transform`/`opacity` are the *base* values;
/// animated tracks override them at evaluation time.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct SceneNode {
    pub id: NodeId,
    pub parent: Option<NodeId>,
    pub kind: NodeKind,
    pub transform: Transform,
    pub opacity: f32,
    /// Base clip rect (axis-aligned); animated by `ClipRect` tracks.
    #[cfg_attr(feature = "serde", serde(default))]
    pub clip: Option<Rect>,
    /// Static mask path in the node's parent (world) space, baked
    /// by the bridge into the core clip path (F-234, eval D-43
    /// subset: additive static masks only). `None` = unmasked.
    #[cfg_attr(feature = "serde", serde(default))]
    pub mask_path: Option<Path>,
    /// Additional intersect clip levels applied after `mask_path`
    /// (F-275, eval D-43): each entry clips the accumulated mask
    /// region further; the bridge wraps the node in one core group
    /// per level. Empty for the common single-level case.
    #[cfg_attr(feature = "serde", serde(default))]
    pub mask_clips: Vec<Path>,
    /// Base visibility (F-259, eval D-43): animated by `Visible`
    /// tracks and accumulated down the hierarchy at evaluation.
    #[cfg_attr(feature = "serde", serde(default = "default_visible"))]
    pub visible: bool,
    /// Base blur radius in px (`0` = none; F-266, eval D-43).
    #[cfg_attr(feature = "serde", serde(default))]
    pub blur: f32,
}

#[cfg(feature = "serde")]
fn default_visible() -> bool {
    true
}

impl SceneNode {
    pub fn new(id: NodeId, kind: NodeKind) -> Self {
        Self {
            id,
            parent: None,
            kind,
            transform: Transform::default(),
            opacity: 1.0,
            clip: None,
            mask_path: None,
            mask_clips: Vec::new(),
            visible: true,
            blur: 0.0,
        }
    }

    pub fn with_parent(mut self, parent: NodeId) -> Self {
        self.parent = Some(parent);
        self
    }
}

/// The scene graph. Vec order is draw order (back to front);
/// parents may appear anywhere in it.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Scene {
    pub nodes: Vec<SceneNode>,
}

impl Scene {
    pub fn new() -> Self {
        Self { nodes: Vec::new() }
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Linear lookup by id (validation-time and host use; the
    /// evaluator indexes by dense id instead).
    pub fn node(&self, id: NodeId) -> Option<&SceneNode> {
        self.nodes.iter().find(|n| n.id == id)
    }
}

/// Maximum hierarchy depth accepted by validation.
pub const MAX_HIERARCHY_DEPTH: usize = 1024;

pub(crate) fn validate_scene(scene: &Scene) -> Result<(), ValidationError> {
    let n = scene.nodes.len();
    let mut seen = alloc::vec![false; n];
    // Indexed by dense NodeId.0 once density is established.
    let mut by_id: Vec<Option<&SceneNode>> = alloc::vec![None; n];

    for node in &scene.nodes {
        let id = node.id.0 as usize;
        if id >= n {
            return Err(ValidationError::NonDenseNodeIds);
        }
        if seen[id] {
            return Err(ValidationError::DuplicateNodeId(node.id));
        }
        seen[id] = true;
        by_id[id] = Some(node);

        if !node.opacity.is_finite() || !(0.0..=1.0).contains(&node.opacity) {
            return Err(ValidationError::InvalidOpacity(node.id));
        }
        if !node.transform.is_finite()
            || node.mask_path.as_ref().is_some_and(|p| !p.is_finite())
            || node.mask_clips.iter().any(|p| !p.is_finite())
        {
            return Err(ValidationError::NonFiniteNodeValue(node.id));
        }
        if !node.blur.is_finite() || node.blur < 0.0 {
            return Err(ValidationError::InvalidBlur(node.id));
        }
        if let Some(parent) = node.parent {
            if parent == node.id {
                return Err(ValidationError::SelfParent(node.id));
            }
            if parent.0 as usize >= n {
                return Err(ValidationError::UnknownParent(parent));
            }
        }
        validate_kind(node)?;
    }

    // Parent chains: cycle + depth in one iterative walk per node.
    let parent_of: Vec<Option<u32>> = by_id
        .iter()
        .map(|slot| slot.and_then(|node| node.parent.map(|p| p.0)))
        .collect();
    for start in 0..n as u32 {
        check_chain(start, &parent_of)?;
    }
    Ok(())
}

fn validate_kind(node: &SceneNode) -> Result<(), ValidationError> {
    if let Some(clip) = &node.clip {
        if !clip.is_finite() || clip.width < 0.0 || clip.height < 0.0 {
            return Err(ValidationError::InvalidRect(node.id));
        }
        if matches!(node.kind, NodeKind::Group) {
            return Err(ValidationError::InvalidGroupClip(node.id));
        }
    }
    match &node.kind {
        NodeKind::Group => Ok(()),
        NodeKind::Shape { path, fill, stroke } => {
            if !path.is_finite()
                || fill.is_some_and(|c| !c.is_finite())
                || stroke.as_ref().is_some_and(|s| !s.color.is_finite())
                || stroke
                    .as_ref()
                    .and_then(|s| s.gradient.as_ref())
                    .is_some_and(|g| !g.is_finite())
            {
                return Err(ValidationError::NonFiniteNodeValue(node.id));
            }
            if fill.is_some_and(|c| !c.in_unit_domain()) {
                return Err(ValidationError::NonFiniteNodeValue(node.id));
            }
            if let Some(stroke) = stroke {
                if !stroke.width.is_finite() || stroke.width < 0.0 {
                    return Err(ValidationError::InvalidStrokeWidth(node.id));
                }
                if !stroke.color.in_unit_domain() {
                    return Err(ValidationError::NonFiniteNodeValue(node.id));
                }
                if stroke.dash.as_ref().is_some_and(|d| !d.is_valid()) {
                    return Err(ValidationError::InvalidDash(node.id));
                }
                if let Some(g) = &stroke.gradient {
                    if !crate::animation::gradient_value_valid(g) {
                        return Err(ValidationError::NonFiniteNodeValue(node.id));
                    }
                }
            }
            Ok(())
        }
        NodeKind::Image { rect, .. } => {
            if !rect.is_finite() || rect.width < 0.0 || rect.height < 0.0 {
                return Err(ValidationError::InvalidRect(node.id));
            }
            Ok(())
        }
        NodeKind::Text {
            rect,
            font_size,
            color,
            ..
        } => {
            if !rect.is_finite() || rect.width < 0.0 || rect.height < 0.0 {
                return Err(ValidationError::InvalidRect(node.id));
            }
            if !font_size.is_finite() || *font_size <= 0.0 {
                return Err(ValidationError::InvalidTextSize(node.id));
            }
            if !color.is_finite() || !color.in_unit_domain() {
                return Err(ValidationError::NonFiniteNodeValue(node.id));
            }
            Ok(())
        }
    }
}

fn check_chain(start: u32, parent_of: &[Option<u32>]) -> Result<(), ValidationError> {
    let mut path: Vec<u32> = Vec::new();
    let mut cur = start;
    loop {
        if path.contains(&cur) {
            return Err(ValidationError::HierarchyCycle(NodeId(start)));
        }
        path.push(cur);
        if path.len() > MAX_HIERARCHY_DEPTH {
            return Err(ValidationError::HierarchyTooDeep(NodeId(start)));
        }
        match parent_of[cur as usize] {
            Some(parent) => cur = parent,
            None => return Ok(()),
        }
    }
}
