//! Links the app icon (assets/raccord.res, made by installer/icons.py) into Raccord.exe on Windows.
fn main() {
    println!("cargo:rerun-if-changed=assets/raccord.res");
    let target = std::env::var("TARGET").unwrap_or_default();
    if target.contains("windows-msvc") {
        let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default();
        let res = std::path::Path::new(&dir).join("assets").join("raccord.res");
        println!("cargo:rustc-link-arg-bins={}", res.display());
    }
}
