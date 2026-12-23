//! Says which backends the facade has for this target. A feature makes a native or Tokio backend available off
//! `wasm32`; on it the host's event loop is the only backend and no feature chooses it.

#![forbid(unsafe_code)]

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rustc-check-cfg=cfg(native_backend, tokio_backend)");
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("wasm32") {
        return;
    }
    for (feature, backend) in [
        ("CARGO_FEATURE_NATIVE", "native_backend"),
        ("CARGO_FEATURE_TOKIO", "tokio_backend"),
    ] {
        if std::env::var_os(feature).is_some() {
            println!("cargo::rustc-cfg={backend}");
        }
    }
}
