//! Build-time notice (14-#17): the SVG paints are feature-gated. A
//! `--no-default-features` build is legitimate (render-command only), but it
//! silently renders SVG documents without text, gradients and group opacity.
//! Say so once at build time instead of leaving the caller to discover blank
//! output at runtime.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let enabled = ["SVG_TEXT", "SVG_GRADIENT", "SVG_GROUP_OPACITY"]
        .iter()
        .any(|f| std::env::var_os(format!("CARGO_FEATURE_{f}")).is_some());
    if !enabled {
        println!(
            "cargo:warning=svg-text, svg-gradient and svg-group-opacity are all disabled; SVG documents will render without text, gradients or group opacity"
        );
    }
}
