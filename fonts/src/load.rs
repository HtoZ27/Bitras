//! Deferred font ledger for the process-wide box.
//!
//! Fonts pushed before the shared `FontSystem` is live are queued and loaded
//! once at init; fonts pushed later are inserted immediately. Both paths share
//! one budget:
//!
//! - per font: `max_font_bytes` (default 64MiB -- a single Noto CJK face is
//!   ~19-26MB, so the old 16MiB total rejected real applications),
//! - per process: `max_total_bytes` (default 64MiB of font data actually
//!   accepted, deferred or live),
//! - deferred queue: `max_entries` (default 64).
//!
//! Only fonts the application registers are counted; fontconfig/system faces
//! are scanned by `FontSystem::new_cached` and are not part of this ledger.
//!
//! Rejections are never silent: every rejected payload is logged with its
//! size and reason and reported to the caller as a [`FontLoadError`]. A
//! byte-identical registration is a no-op (`Ok(None)`) -- dedup memory is a
//! 64-bit FNV fingerprint plus the length, not the bytes themselves, and the
//! byte queue is freed as soon as the box drains it.

use std::fmt;
use std::sync::Mutex;

use super::unlock;

/// Ceilings on application-registered fonts.
///
/// Lowering a value never evicts already-accepted fonts; it applies to later
/// registrations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FontBudget {
    /// Maximum number of fonts held in the pre-init queue.
    pub max_entries: usize,
    /// Maximum size of one font payload.
    pub max_font_bytes: usize,
    /// Maximum total bytes of fonts accepted over the process lifetime.
    pub max_total_bytes: usize,
}

impl Default for FontBudget {
    fn default() -> Self {
        Self {
            max_entries: 64,
            max_font_bytes: 64 * 1024 * 1024,
            max_total_bytes: 64 * 1024 * 1024,
        }
    }
}

/// Why [`super::load_font_data`] refused a payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FontLoadError {
    /// One font exceeds `max_font_bytes`.
    TooLarge { size: usize, limit: usize },
    /// The deferred queue already holds `max_entries` fonts.
    EntryLimit { size: usize, limit: usize },
    /// Accepting this font would exceed `max_total_bytes`.
    BudgetExceeded {
        size: usize,
        used: usize,
        limit: usize,
    },
    /// Payload parses as no font face at all (empty or garbage bytes).
    InvalidFontData { size: usize },
}

impl fmt::Display for FontLoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge { size, limit } => write!(
                f,
                "font of {size} bytes exceeds the per-font limit of {limit} bytes"
            ),
            Self::EntryLimit { size, limit } => write!(
                f,
                "font of {size} bytes rejected: the queue already holds {limit} fonts"
            ),
            Self::BudgetExceeded { size, used, limit } => write!(
                f,
                "font of {size} bytes rejected: {used} bytes used of the \
                 {limit}-byte total budget"
            ),
            Self::InvalidFontData { size } => {
                write!(f, "font payload of {size} bytes parses as no font face")
            }
        }
    }
}

impl std::error::Error for FontLoadError {}

/// FNV-1a 64-bit plus the byte length. Dedup is process-local, so a
/// non-cryptographic fingerprint is enough; an accidental collision would
/// only skip one registration.
fn fingerprint(data: &[u8]) -> (u64, usize) {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for &byte in data {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    (hash, data.len())
}

#[derive(Debug)]
struct Deferred {
    /// Byte queue, only alive until the box takes it (`take`).
    entries: Vec<Vec<u8>>,
    /// Fingerprints of every accepted font (small; retained for dedup).
    seen: Vec<(u64, usize)>,
    /// Bytes accepted over the process lifetime.
    total_bytes: usize,
    budget: FontBudget,
    /// True once the box drained the queue; later pushes go live instead.
    sealed: bool,
}

impl Deferred {
    const fn new() -> Self {
        Self {
            entries: Vec::new(),
            seen: Vec::new(),
            total_bytes: 0,
            budget: FontBudget {
                max_entries: 64,
                max_font_bytes: 64 * 1024 * 1024,
                max_total_bytes: 64 * 1024 * 1024,
            },
            sealed: false,
        }
    }

    fn push(&mut self, data: Vec<u8>) -> Result<Option<Vec<u8>>, FontLoadError> {
        let key = fingerprint(&data);
        if self.seen.contains(&key) {
            return Ok(None);
        }
        let size = data.len();
        if size > self.budget.max_font_bytes {
            return Err(FontLoadError::TooLarge {
                size,
                limit: self.budget.max_font_bytes,
            });
        }
        if !self.sealed && self.entries.len() >= self.budget.max_entries {
            return Err(FontLoadError::EntryLimit {
                size,
                limit: self.budget.max_entries,
            });
        }
        if self.total_bytes.saturating_add(size) > self.budget.max_total_bytes {
            return Err(FontLoadError::BudgetExceeded {
                size,
                used: self.total_bytes,
                limit: self.budget.max_total_bytes,
            });
        }
        self.seen.push(key);
        self.total_bytes += size;
        if !self.sealed {
            self.entries.push(data.clone());
        }
        Ok(Some(data))
    }

    #[cfg(test)]
    fn drain(&self) -> Vec<Vec<u8>> {
        self.entries.clone()
    }

    fn take(&mut self) -> Vec<Vec<u8>> {
        self.sealed = true;
        std::mem::take(&mut self.entries)
    }
}

static DEFERRED: Mutex<Deferred> = Mutex::new(Deferred::new());

/// Replace the budget for future registrations.
pub fn set_budget(budget: FontBudget) {
    DEFERRED.lock().unwrap_or_else(unlock).budget = budget;
}

/// Current budget (the default until [`set_budget`] is called).
pub fn budget() -> FontBudget {
    DEFERRED.lock().unwrap_or_else(unlock).budget
}

/// Queue (pre-init) or admit (post-init) one payload.
///
/// Every rejection is logged here because the backend trait's
/// `load_font_data` cannot return an error; direct callers still receive it.
pub fn push_deferred(data: Vec<u8>) -> Result<Option<Vec<u8>>, FontLoadError> {
    let mut queue = DEFERRED.lock().unwrap_or_else(unlock);
    let size = data.len();
    match queue.push(data) {
        Ok(accepted) => Ok(accepted),
        Err(err) => {
            if std::env::var_os("BITRAS_LOG").is_none_or(|v| v != "off") {
                eprintln!("[font] rejected ({size} bytes): {err}");
            }
            Err(err)
        }
    }
}

/// Move the deferred queue out and seal it: the box is about to store these
/// bytes in fontdb, so the ledger keeps fingerprints only from now on.
pub fn take_deferred() -> Vec<Vec<u8>> {
    DEFERRED.lock().unwrap_or_else(unlock).take()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_budget() -> FontBudget {
        FontBudget {
            max_entries: 8,
            max_font_bytes: 1024,
            max_total_bytes: 4096,
        }
    }

    #[test]
    fn test_push_and_drain() {
        let mut q = Deferred::new();
        assert!(q.push(vec![0xA1, 2, 3]).unwrap().is_some());
        assert!(q.push(vec![0xA1, 5]).unwrap().is_some());
        assert_eq!(q.drain(), vec![vec![0xA1, 2, 3], vec![0xA1, 5]]);
        // Drain is a snapshot: a second read is identical.
        assert_eq!(q.drain(), vec![vec![0xA1, 2, 3], vec![0xA1, 5]]);
    }

    #[test]
    fn test_take_seals_and_frees() {
        let mut q = Deferred::new();
        q.push(vec![0xB1, 1]).unwrap();
        assert_eq!(q.take(), vec![vec![0xB1, 1]]);
        // The bytes are gone, but dedup survives via the fingerprint.
        assert!(q.drain().is_empty());
        assert!(q.push(vec![0xB1, 1]).unwrap().is_none());
        // New fonts are admitted without being queued.
        assert!(q.push(vec![0xB1, 2]).unwrap().is_some());
        assert!(q.drain().is_empty());
    }

    #[test]
    fn test_duplicate_push_is_deduplicated() {
        let mut q = Deferred::new();
        assert!(q.push(vec![0xA5, 7, 9]).unwrap().is_some());
        assert!(q.push(vec![0xA5, 7, 9]).unwrap().is_none());
        assert_eq!(q.drain(), vec![vec![0xA5, 7, 9]]);
    }

    #[test]
    fn test_per_font_cap_is_explicit() {
        let mut q = Deferred::new();
        q.budget = test_budget();
        let err = q.push(vec![0xA7; 1025]).unwrap_err();
        assert!(matches!(
            err,
            FontLoadError::TooLarge {
                size: 1025,
                limit: 1024
            }
        ));
        assert!(q.drain().is_empty(), "rejected font must not queue");
    }

    #[test]
    fn test_entry_cap_is_explicit() {
        let mut q = Deferred::new();
        q.budget = FontBudget {
            max_entries: 2,
            ..test_budget()
        };
        assert!(q.push(vec![0xC1, 1]).unwrap().is_some());
        assert!(q.push(vec![0xC1, 2]).unwrap().is_some());
        let err = q.push(vec![0xC1, 3]).unwrap_err();
        assert!(matches!(err, FontLoadError::EntryLimit { limit: 2, .. }));
    }

    #[test]
    fn test_total_budget_is_explicit() {
        let mut q = Deferred::new();
        q.budget = FontBudget {
            max_total_bytes: 10,
            ..test_budget()
        };
        assert!(q.push(vec![0xD1; 6]).unwrap().is_some());
        let err = q.push(vec![0xD2; 6]).unwrap_err();
        assert!(matches!(
            err,
            FontLoadError::BudgetExceeded {
                size: 6,
                used: 6,
                limit: 10
            }
        ));
    }

    /// A Noto-CJK-sized payload (20MiB) is accepted under the defaults; the
    /// old 16MiB lifetime cap rejected it silently.
    #[test]
    fn test_defaults_accept_cjk_sized_font() {
        let mut q = Deferred::new();
        assert!(q.push(vec![0xE1; 20 * 1024 * 1024]).unwrap().is_some());
        assert_eq!(q.drain().len(), 1);
    }

    /// Sixty-five fonts: the 65th is an explicit, attributable error instead
    /// of a silent drop.
    #[test]
    fn test_sixty_fifth_font_is_explicit_error() {
        let mut q = Deferred::new();
        for i in 0..64u8 {
            assert!(q.push(vec![0xF1, i]).unwrap().is_some(), "font {i}");
        }
        let err = q.push(vec![0xF1, 64]).unwrap_err();
        assert!(matches!(err, FontLoadError::EntryLimit { limit: 64, .. }));
    }
}
