fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android") {
        // oboe-sys may select a precompiled C++ archive that doesn't propagate its STL.
        // Link the platform-matched NDK runtime at the final cdylib boundary.
        println!("cargo:rustc-link-arg-cdylib=-Wl,--push-state,--no-as-needed,-lc++_shared,--pop-state,-z,defs");
    }
}
