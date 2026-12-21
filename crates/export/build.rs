use std::env;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-env-changed=FFMPEG_DIR");
    println!("cargo:rerun-if-changed=src/ffencode.c");

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let ffmpeg_dir = env::var("FFMPEG_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| manifest_dir.join("../../vendor/ffmpeg/win64-lgpl-shared"));

    let include_dir = ffmpeg_dir.join("include");
    let lib_dir = ffmpeg_dir.join("lib");
    println!("cargo:rerun-if-changed={}", lib_dir.display());

    if !lib_dir.exists() || !include_dir.exists() {
        panic!(
            "FFmpeg SDK not found at {}. Run `pwsh scripts/fetch-ffmpeg.ps1` first or set FFMPEG_DIR.",
            ffmpeg_dir.display()
        );
    }

    cc::Build::new()
        .file("src/ffencode.c")
        .include(&include_dir)
        .opt_level(3)
        .warnings(false)
        .compile("er_ffencode");

    println!("cargo:rustc-link-search=native={}", lib_dir.display());
    for lib in ["avutil", "avformat", "avcodec", "swscale", "swresample"] {
        println!("cargo:rustc-link-lib=dylib={lib}");
    }
}
