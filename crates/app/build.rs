#[path = "src/icon.rs"]
mod icon;

use std::path::Path;

fn main() {
    let folder = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let manifest = Path::new(&folder).join("app.manifest");
    println!("cargo:rerun-if-changed={}", manifest.display());
    println!("cargo:rerun-if-changed=src/icon.rs");
    println!("cargo:rerun-if-changed=build.rs");
    for target in ["bins", "examples"] {
        println!("cargo:rustc-link-arg-{target}=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-{target}=/MANIFESTINPUT:{}",
            manifest.display()
        );
    }

    let file = Path::new(&std::env::var("OUT_DIR").unwrap()).join("barometer.ico");
    std::fs::write(&file, ico(&[16, 20, 24, 32, 40, 48, 64, 128, 256])).unwrap();
    winresource::WindowsResource::new()
        .set_icon(file.to_str().unwrap())
        .set("ProductName", "barometer")
        .set("FileDescription", "barometer")
        .compile()
        .unwrap();
}

/// An icon file with one uncompressed image per size.
fn ico(sizes: &[u32]) -> Vec<u8> {
    let mut directory = Vec::new();
    let mut images = Vec::new();
    for part in [0u16, 1, sizes.len() as u16] {
        directory.extend(part.to_le_bytes());
    }
    let start = 6 + 16 * sizes.len();
    for &size in sizes {
        // A one-bit mask follows the colours. Alpha makes it redundant.
        let mask = (size.div_ceil(32) * 4 * size) as usize;
        let length = 40 + (size * size * 4) as usize + mask;
        // 256 doesn't fit in a byte. It is written as 0.
        directory.extend([size as u8, size as u8, 0, 0, 1, 0, 32, 0]);
        directory.extend((length as u32).to_le_bytes());
        directory.extend(((start + images.len()) as u32).to_le_bytes());

        images.extend(40u32.to_le_bytes());
        images.extend(size.to_le_bytes());
        images.extend((size * 2).to_le_bytes()); // Colours and mask together.
        images.extend(1u16.to_le_bytes());
        images.extend(32u16.to_le_bytes());
        images.extend([0; 24]);
        // Bottom row first, blue before red.
        let pixels = icon::rgba(size);
        for row in pixels.chunks_exact((size * 4) as usize).rev() {
            for pixel in row.chunks(4) {
                images.extend([pixel[2], pixel[1], pixel[0], pixel[3]]);
            }
        }
        images.extend(vec![0; mask]);
    }
    directory.extend(images);
    directory
}
