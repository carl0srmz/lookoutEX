//! The icon and details Windows shows for the exe, and the frameworks that
//! only load on macOS when linked by name.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    match std::env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("windows") => {
            println!("cargo:rerun-if-changed=assets/icon.ico");
            println!("cargo:rerun-if-changed=windows.rc");
            embed_resource::compile("windows.rc", embed_resource::NONE).manifest_optional().unwrap();
            // Windows N comes without Media Foundation; the app must still
            // start there. camera_windows.rs checks before calling into it.
            for dll in ["mf.dll", "mfplat.dll", "mfreadwrite.dll"] {
                println!("cargo:rustc-link-arg-bins=-Wl,--delayload={dll}");
            }
            println!("cargo:rustc-link-arg-bins=-ldelayimp");
        }
        Ok("macos") => {
            for framework in ["AVFoundation", "ColorSync", "CoreGraphics", "CoreMedia", "CoreServices", "CoreVideo"] {
                println!("cargo:rustc-link-lib=framework={framework}");
            }
            // Crates name frameworks nothing here uses, one of them missing from older systems.
            println!("cargo:rustc-link-arg-bins=-Wl,-dead_strip_dylibs");
            // QuartzCore is only used by looking its classes up at run time; asking for a function keeps it.
            println!("cargo:rustc-link-arg-bins=-Wl,-u,_CACurrentMediaTime");
        }
        _ => {}
    }
}
