// Linking policy for TDLib:
// * iOS/Android: the app links the static TDLib archive; nothing to do here.
// * Desktop/tests: set TDJSON_LIB_DIR to a folder containing libtdjson
//   (built from https://github.com/tdlib/td) and enable feature `tdjson`.
fn main() {
    println!("cargo:rerun-if-env-changed=TDJSON_LIB_DIR");
    if std::env::var("CARGO_FEATURE_TDJSON").is_err() {
        return;
    }
    let target = std::env::var("TARGET").unwrap_or_default();
    if target.contains("apple-ios") || target.contains("android") {
        return;
    }
    if let Ok(dir) = std::env::var("TDJSON_LIB_DIR") {
        println!("cargo:rustc-link-search=native={dir}");
        println!("cargo:rustc-link-lib=dylib=tdjson");
    } else {
        println!(
            "cargo:warning=feature tdjson enabled but TDJSON_LIB_DIR is not set; linking may fail"
        );
        println!("cargo:rustc-link-lib=dylib=tdjson");
    }
}
