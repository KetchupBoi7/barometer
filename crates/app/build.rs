fn main() {
    let manifest =
        std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("app.manifest");
    println!("cargo:rerun-if-changed={}", manifest.display());
    for target in ["bins", "examples"] {
        println!("cargo:rustc-link-arg-{target}=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-{target}=/MANIFESTINPUT:{}",
            manifest.display()
        );
    }
}
