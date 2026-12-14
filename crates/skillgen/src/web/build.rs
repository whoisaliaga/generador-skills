//! Build script for the `skillgen` package (declared as `build = "src/web/build.rs"`).
//!
//! It stages the React app under `web/dist` into `$OUT_DIR/web-dist` so `rust-embed` can embed it
//! at compile time. When `web/dist` does not exist (a checkout that never built the frontend) it
//! writes the built-in fallback page instead, so `cargo build` never fails. Nothing is written
//! outside the Cargo target directory.
use std::path::{Path, PathBuf};

const FALLBACK: &str = include_str!("fallback/index.html");

fn main() {
    println!("cargo:rerun-if-changed=src/web/build.rs");
    println!("cargo:rerun-if-changed=src/web/fallback/index.html");
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let web_dist = manifest.join("../../web/dist");
    println!("cargo:rerun-if-changed=../../web/dist");
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR")).join("web-dist");
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).expect("create the staged asset dir");
    if web_dist.join("index.html").is_file() {
        copy_tree(&web_dist, &out);
    } else {
        std::fs::write(out.join("index.html"), FALLBACK).expect("write the fallback page");
    }
    println!("cargo:rustc-env=SKILLGEN_WEB_DIST_DIR={}", out.display());
}

fn copy_tree(from: &Path, to: &Path) {
    let Ok(entries) = std::fs::read_dir(from) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let target = to.join(entry.file_name());
        if path.is_dir() {
            let _ = std::fs::create_dir_all(&target);
            copy_tree(&path, &target);
        } else if std::fs::copy(&path, &target).is_err() {
            // A staged asset is best effort; the fallback index is already written above.
        }
    }
}
