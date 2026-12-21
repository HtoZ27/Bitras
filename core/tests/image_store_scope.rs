//! B-013: whole-store reset and scope teardown are exercised in their own
//! integration-test process, so clearing the global store cannot race the
//! library unit tests that share it.

use bitras_core::image_store::{
    clear_image_store, get_image, register_image, ImageScope, ImageStoreError, MAX_STORE_BYTES,
};

fn serial() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();
    LOCK.get_or_init(|| std::sync::Mutex::new(()))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

#[test]
fn clear_image_store_removes_every_entry_and_keeps_ids_monotonic() {
    let _serial = serial();
    let a = register_image(1, 1, vec![0; 4]).expect("valid image");
    let scope = ImageScope::new();
    let b = scope.register(1, 1, vec![0; 4]).expect("valid image");
    assert_eq!(scope.len(), 1);
    assert!(get_image(a).is_some() && get_image(b).is_some());

    assert_eq!(clear_image_store(), 2);
    assert!(get_image(a).is_none(), "global entry cleared");
    assert!(get_image(b).is_none(), "scoped entry cleared");
    assert_eq!(clear_image_store(), 0, "second clear is a no-op");

    let c = register_image(1, 1, vec![255; 4]).expect("valid image");
    assert!(
        c > a && c > b,
        "the id counter must not reset: stale handles never alias"
    );
    clear_image_store();
}

#[test]
fn registration_errors_are_explicit() {
    let _serial = serial();
    assert_eq!(
        register_image(1, 1, vec![0; 3]),
        Err(ImageStoreError::LengthMismatch {
            expected: 4,
            actual: 3
        })
    );
    assert_eq!(
        register_image(0, 0, Vec::new()),
        Err(ImageStoreError::EmptyDimensions)
    );
    assert_eq!(
        register_image(u32::MAX, u32::MAX, vec![0; 4]),
        Err(ImageStoreError::PixelCountOverflow)
    );
    let bytes = MAX_STORE_BYTES + 4;
    assert_eq!(
        register_image((bytes / 4) as u32, 1, vec![0; bytes]),
        Err(ImageStoreError::ExceedsStoreBudget {
            bytes,
            max: MAX_STORE_BYTES
        })
    );
}
