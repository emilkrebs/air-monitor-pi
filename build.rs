//! Embeds the built frontend (web/dist) into the binary, so deploying stays a single file.
use std::{
    env, fs,
    path::{Path, PathBuf},
};

const PLACEHOLDER: &str = "<!doctype html><meta charset=utf-8><title>Air monitor</title>\
<p>The dashboard frontend was not built. Run <code>npm --prefix web ci &amp;&amp; \
npm --prefix web run build</code>, then rebuild the Rust binary.</p>";

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=web/dist");
    let dist = Path::new(&env::var("CARGO_MANIFEST_DIR").unwrap()).join("web/dist");
    let mut files = Vec::new();
    collect(&dist, &mut files);
    files.sort();

    let mut entries = String::new();
    for file in &files {
        let url: String = file
            .strip_prefix(&dist)
            .unwrap()
            .components()
            .map(|part| format!("/{}", part.as_os_str().to_string_lossy()))
            .collect();
        let path = file.to_str().expect("UTF-8 path");
        entries += &format!(
            "({url:?}, {:?}, include_bytes!({path:?})),\n",
            content_type(file)
        );
    }
    if !files.iter().any(|file| file.ends_with("index.html")) {
        println!(
            "cargo:warning=web/dist/index.html not found; the dashboard will show a placeholder. \
             Run `npm --prefix web ci && npm --prefix web run build` first."
        );
        entries += &format!(
            "(\"/index.html\", \"text/html; charset=utf-8\", {PLACEHOLDER:?}.as_bytes()),\n"
        );
    }

    let out = PathBuf::from(env::var("OUT_DIR").unwrap()).join("assets.rs");
    fs::write(
        out,
        format!("static ASSETS: &[(&str, &str, &[u8])] = &[\n{entries}];\n"),
    )
    .unwrap();
}

fn collect(dir: &Path, files: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect(&path, files);
        } else {
            files.push(path);
        }
    }
}

fn content_type(path: &Path) -> &'static str {
    match path.extension().and_then(|ext| ext.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("ico") => "image/x-icon",
        Some("json" | "map") => "application/json",
        Some("webmanifest") => "application/manifest+json",
        Some("woff2") => "font/woff2",
        Some("txt") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}
