use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=native");
    let library = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("VorkUI.metallib");
    let status = Command::new("xcrun")
        .args([
            "--sdk",
            "macosx",
            "metal",
            "-std=metal3.1",
            "-mmacosx-version-min=26.0",
            "-o",
        ])
        .arg(&library)
        .arg("native/Surface.metal")
        .status()
        .expect("run the Metal compiler from Xcode");
    assert!(
        status.success(),
        "compiling VorkUI shaders failed. Check xcodebuild -showComponent MetalToolchain"
    );
    cc::Build::new()
        .files([
            "native/Queue.m",
            "native/Text.m",
            "native/Host.m",
            "native/Surface.m",
            "native/Dialogs.m",
            "native/Renderer.m",
        ])
        .flag("-mmacosx-version-min=26.0")
        .flag("-fobjc-arc")
        .flag("-fblocks")
        .compile("vorkui_native");
    for framework in ["AppKit", "CoreGraphics", "CoreText", "QuartzCore", "Metal"] {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
}
