//! Full CSS selector parsing/matching via Servo's `selectors`
//! crate (feature `svg-selectors`, F-145). The default build keeps
//! the legacy subset matcher in `parse.rs` and stays
//! dependency-free; enabling the feature upgrades `<style>` rule
//! matching to the full selector grammar: attribute selectors,
//! adjacent/general sibling combinators, structural pseudo-classes
//! computable from previous-sibling snapshots (`:first-child`,
//! `:nth-child(an+b)`, `:nth-of-type`, ...), `:not()`/`:is()`/
//! `:where()`, with correct specificity from the crate.
//!
//! Documented subset boundaries within this path (streaming
//! parser): selectors needing following siblings or children
//! (`:last-child`, `:nth-last-*`, `:only-child`, `:has()`,
//! pseudo-elements) are rejected before parsing and fall back to
//! the legacy matcher (which also rejects them), so they never
//! match. Dynamic pseudo-classes (`:hover`, `:focus`, ...) parse
//! but never match in static rendering.

use std::borrow::Borrow;
use std::collections::HashMap;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::marker::PhantomData;

use cssparser::{CowRcStr, Parser as CssParser, ParserInput, SourceLocation, ToCss};
use selectors::attr::{AttrSelectorOperation, CaseSensitivity, NamespaceConstraint};
use selectors::context::{
    MatchingContext, MatchingForInvalidation, MatchingMode, NeedsSelectorFlags, QuirksMode,
};
use selectors::matching::{matches_selector_list, SelectorCaches};
use selectors::parser::{
    NonTSPseudoClass, ParseRelative, Parser, PseudoElement, SelectorImpl, SelectorList,
};
use selectors::{Element, OpaqueElement};

use super::paints::AncestorInfo;

/// String atom used for every selector component type.
#[derive(Clone, Debug, Default, Eq, Hash, PartialEq)]
pub struct Atom(String);

impl Atom {
    fn as_str(&self) -> &str {
        &self.0
    }
}

impl AsRef<str> for Atom {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl Borrow<str> for Atom {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Atom {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<&str> for Atom {
    fn from(s: &str) -> Self {
        Atom(s.to_string())
    }
}

impl From<String> for Atom {
    fn from(s: String) -> Self {
        Atom(s)
    }
}

impl ToCss for Atom {
    fn to_css<W>(&self, dest: &mut W) -> fmt::Result
    where
        W: fmt::Write,
    {
        dest.write_str(&self.0)
    }
}

impl precomputed_hash::PrecomputedHash for Atom {
    fn precomputed_hash(&self) -> u32 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.0.hash(&mut hasher);
        hasher.finish() as u32
    }
}

/// Dynamic pseudo-class name (parsed, never matches statically).
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct NonTsPseudo(String);

impl ToCss for NonTsPseudo {
    fn to_css<W>(&self, dest: &mut W) -> fmt::Result
    where
        W: fmt::Write,
    {
        dest.write_str(&self.0)
    }
}

impl NonTSPseudoClass for NonTsPseudo {
    type Impl = SelImpl;

    fn is_active_or_hover(&self) -> bool {
        matches!(self.0.as_str(), "hover" | "active")
    }

    fn is_user_action_state(&self) -> bool {
        matches!(
            self.0.as_str(),
            "hover" | "active" | "focus" | "focus-visible" | "focus-within"
        )
    }
}

/// Pseudo-element name (parsing rejects all of them; type exists
/// to satisfy the impl bounds).
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct PseudoEl(String);

impl ToCss for PseudoEl {
    fn to_css<W>(&self, dest: &mut W) -> fmt::Result
    where
        W: fmt::Write,
    {
        dest.write_str(&self.0)
    }
}

impl PseudoElement for PseudoEl {
    type Impl = SelImpl;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelImpl;

impl SelectorImpl for SelImpl {
    type ExtraMatchingData<'a> = PhantomData<&'a ()>;
    type AttrValue = Atom;
    type Identifier = Atom;
    type LocalName = Atom;
    type NamespaceUrl = Atom;
    type NamespacePrefix = Atom;
    type BorrowedLocalName = str;
    type BorrowedNamespaceUrl = str;
    type NonTSPseudoClass = NonTsPseudo;
    type PseudoElement = PseudoEl;
}

struct SelParser;

const DYNAMIC_PSEUDOS: &[&str] = &[
    "hover",
    "active",
    "focus",
    "focus-visible",
    "focus-within",
    "visited",
    "link",
    "any-link",
    "target",
    "enabled",
    "disabled",
    "checked",
    "default",
    "valid",
    "invalid",
    "required",
    "optional",
    "read-only",
    "read-write",
    "placeholder-shown",
    "autofill",
    "user-valid",
    "user-invalid",
    "in-range",
    "out-of-range",
    "indeterminate",
    "blank",
];

impl<'i> Parser<'i> for SelParser {
    type Impl = SelImpl;
    type Error = selectors::parser::SelectorParseErrorKind<'i>;

    fn parse_is_and_where(&self) -> bool {
        true
    }

    fn parse_nth_child_of(&self) -> bool {
        true
    }

    fn parse_non_ts_pseudo_class(
        &self,
        location: SourceLocation,
        name: CowRcStr<'i>,
    ) -> Result<NonTsPseudo, selectors::parser::SelectorParseError<'i>> {
        let lower = name.to_ascii_lowercase();
        if DYNAMIC_PSEUDOS.contains(&lower.as_str()) {
            return Ok(NonTsPseudo(lower));
        }
        Err(location.new_custom_error(
            selectors::parser::SelectorParseErrorKind::UnsupportedPseudoClassOrElement(name),
        ))
    }
}

/// Selectors needing following siblings/children this streaming
/// parser cannot know; rejected up front (legacy fallback also
/// rejects them, so they simply never match).
const FORBIDDEN_TOKENS: &[&str] = &[
    ":last-child",
    ":last-of-type",
    ":nth-last",
    ":only-child",
    ":only-of-type",
    ":has",
];

pub fn parse_selector_list(sel: &str) -> Option<SelectorList<SelImpl>> {
    let lower = sel.to_ascii_lowercase();
    if FORBIDDEN_TOKENS.iter().any(|t| lower.contains(t)) {
        return None;
    }
    let mut input = ParserInput::new(sel);
    let mut parser = CssParser::new(&mut input);
    SelectorList::parse(&SelParser, &mut parser, ParseRelative::No).ok()
}

pub fn list_specificity(list: &SelectorList<SelImpl>) -> u32 {
    list.slice()
        .iter()
        .map(|s| s.specificity())
        .max()
        .unwrap_or(0)
}

/// Element view over `AncestorInfo` snapshots for the selectors
/// crate's matching walks (parent chain + previous siblings).
#[derive(Clone, Debug)]
struct Elem<'a> {
    info: &'a AncestorInfo,
    ancestors: &'a [AncestorInfo],
    siblings_before: &'a [AncestorInfo],
}

fn rel_eq(a: &str, b: &str, sensitivity: CaseSensitivity) -> bool {
    match sensitivity {
        CaseSensitivity::AsciiCaseInsensitive => a.eq_ignore_ascii_case(b),
        CaseSensitivity::CaseSensitive => a == b,
    }
}

impl Element for Elem<'_> {
    type Impl = SelImpl;

    fn opaque(&self) -> OpaqueElement {
        OpaqueElement::new(self)
    }

    fn parent_element(&self) -> Option<Self> {
        let (parent, rest) = self.ancestors.split_last()?;
        Some(Elem {
            info: parent,
            ancestors: rest,
            siblings_before: &parent.prev_siblings,
        })
    }

    fn parent_node_is_shadow_root(&self) -> bool {
        false
    }

    fn containing_shadow_host(&self) -> Option<Self> {
        None
    }

    fn is_pseudo_element(&self) -> bool {
        false
    }

    fn prev_sibling_element(&self) -> Option<Self> {
        let idx = self.info.sibling_index;
        if idx == 0 || idx > self.siblings_before.len() {
            return None;
        }
        Some(Elem {
            info: &self.siblings_before[idx - 1],
            ancestors: self.ancestors,
            siblings_before: &self.siblings_before[..idx - 1],
        })
    }

    fn next_sibling_element(&self) -> Option<Self> {
        // Streaming parser: following siblings are not known when
        // this element is styled. Selectors needing them are
        // rejected up front in `parse_selector_list`.
        None
    }

    fn first_element_child(&self) -> Option<Self> {
        None
    }

    fn is_html_element_in_html_document(&self) -> bool {
        false
    }

    fn has_local_name(&self, local_name: &<Self::Impl as SelectorImpl>::BorrowedLocalName) -> bool {
        self.info.tag.eq_ignore_ascii_case(local_name)
    }

    fn has_namespace(&self, ns: &<Self::Impl as SelectorImpl>::BorrowedNamespaceUrl) -> bool {
        ns.is_empty()
    }

    fn is_same_type(&self, other: &Self) -> bool {
        self.info.tag.eq_ignore_ascii_case(&other.info.tag)
    }

    fn attr_matches(
        &self,
        ns: &NamespaceConstraint<&Atom>,
        local_name: &<Self::Impl as SelectorImpl>::LocalName,
        operation: &AttrSelectorOperation<&Atom>,
    ) -> bool {
        let ns_ok = match ns {
            NamespaceConstraint::Any => true,
            NamespaceConstraint::Specific(url) => url.as_str().is_empty(),
        };
        if !ns_ok {
            return false;
        }
        match self.info.attrs.get(local_name.as_ref()) {
            Some(value) => operation.eval_str(value),
            None => false,
        }
    }

    fn match_non_ts_pseudo_class(
        &self,
        _pc: &<Self::Impl as SelectorImpl>::NonTSPseudoClass,
        _context: &mut MatchingContext<Self::Impl>,
    ) -> bool {
        false
    }

    fn match_pseudo_element(
        &self,
        _pe: &<Self::Impl as SelectorImpl>::PseudoElement,
        _context: &mut MatchingContext<Self::Impl>,
    ) -> bool {
        false
    }

    fn apply_selector_flags(&self, _flags: selectors::matching::ElementSelectorFlags) {}

    fn is_link(&self) -> bool {
        false
    }

    fn is_html_slot_element(&self) -> bool {
        false
    }

    fn has_id(
        &self,
        id: &<Self::Impl as SelectorImpl>::Identifier,
        case_sensitivity: CaseSensitivity,
    ) -> bool {
        rel_eq(&self.info.id, id.as_str(), case_sensitivity)
    }

    fn has_class(
        &self,
        name: &<Self::Impl as SelectorImpl>::Identifier,
        case_sensitivity: CaseSensitivity,
    ) -> bool {
        self.info
            .classes
            .iter()
            .any(|c| rel_eq(c, name.as_str(), case_sensitivity))
    }

    fn has_custom_state(&self, _name: &<Self::Impl as SelectorImpl>::Identifier) -> bool {
        false
    }

    fn imported_part(
        &self,
        _name: &<Self::Impl as SelectorImpl>::Identifier,
    ) -> Option<<Self::Impl as SelectorImpl>::Identifier> {
        None
    }

    fn is_part(&self, _name: &<Self::Impl as SelectorImpl>::Identifier) -> bool {
        false
    }

    fn is_empty(&self) -> bool {
        // Leaf SVG tags never have children in this parser.
        matches!(
            self.info.tag.as_str(),
            "rect"
                | "circle"
                | "ellipse"
                | "line"
                | "polyline"
                | "polygon"
                | "path"
                | "image"
                | "use"
                | "stop"
        )
    }

    fn is_root(&self) -> bool {
        self.ancestors.is_empty()
    }

    fn add_element_unique_hashes(&self, _filter: &mut selectors::bloom::BloomFilter) -> bool {
        false
    }
}

/// Match a full-parsed selector list against the element snapshot.
pub fn matches(
    list: &SelectorList<SelImpl>,
    self_info: &AncestorInfo,
    ancestors: &[AncestorInfo],
) -> bool {
    let elem = Elem {
        info: self_info,
        ancestors,
        siblings_before: &self_info.prev_siblings,
    };
    let mut caches = SelectorCaches::default();
    let mut context = MatchingContext::new(
        MatchingMode::Normal,
        None,
        &mut caches,
        QuirksMode::NoQuirks,
        NeedsSelectorFlags::No,
        MatchingForInvalidation::No,
    );
    matches_selector_list(list, &elem, &mut context)
}

// Keep HashMap referenced for AncestorInfo field types in docs.
#[allow(dead_code)]
fn _attrs_type(_: &HashMap<String, String>) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(tag: &str, idx: usize, prev: Vec<AncestorInfo>) -> AncestorInfo {
        AncestorInfo {
            tag: tag.to_string(),
            id: String::new(),
            classes: Vec::new(),
            attrs: HashMap::new(),
            sibling_index: idx,
            prev_siblings: std::rc::Rc::new(prev),
        }
    }

    #[test]
    fn first_child_matches_only_index_zero() {
        let list = parse_selector_list("rect:first-child").expect("parse ok");
        let svg = info("svg", 0, vec![]);
        let rect = info("rect", 0, vec![]);
        assert!(
            matches(&list, &rect, &[svg]),
            "first-child should match idx0"
        );
        let prev = info("rect", 0, vec![]);
        let rect2 = info("rect", 1, vec![prev]);
        assert!(
            !matches(&list, &rect2, &[info("svg", 0, vec![])]),
            "second child must not match"
        );
    }
}
