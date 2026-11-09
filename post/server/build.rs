//! Embeds the console's build (`console/dist`, made by `pnpm build`) into the
//! binary, so `agent-post serve` serves it with nothing else to install
//! (RFC 0007). Without a build the list is empty, and the server says how to
//! make one.
//!
//! Writes `console_assets.rs` into Cargo's output directory: a list of each
//! file's path and its bytes, through `include_bytes!`.

use std::path::{Path, PathBuf};
use std::{env, fs};

fn main() {
    // The library alone has no console to serve.
    if env::var_os("CARGO_FEATURE_SERVER").is_none() {
        let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
        fs::write(
            out.join("console_assets.rs"),
            "pub static ASSETS: &[(&str, &[u8])] = &[];\n",
        )
        .expect("console_assets.rs");
        return;
    }
    let dist = Path::new(env!("CARGO_MANIFEST_DIR")).join("../console/dist");
    // Cargo runs this again when anything under dist/ changes.
    println!("cargo:rerun-if-changed={}", dist.display());
    let mut files = Vec::new();
    if dist.is_dir() {
        collect(&dist, &mut files);
    }
    files.sort();
    let mut out =
        String::from("/// The console's files: path (without a leading slash) and bytes.\n");
    out.push_str("pub static ASSETS: &[(&str, &[u8])] = &[\n");
    for file in &files {
        let path = file
            .strip_prefix(&dist)
            .expect("under dist")
            .to_string_lossy()
            .replace('\\', "/");
        let full = fs::canonicalize(file).expect("a file in dist");
        out.push_str(&format!(
            "    ({path:?}, include_bytes!({:?})),\n",
            full.to_string_lossy()
        ));
    }
    out.push_str("];\n");
    let target = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR")).join("console_assets.rs");
    fs::write(target, out).expect("write console_assets.rs");
}

fn collect(dir: &Path, files: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).expect("read dist").flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect(&path, files);
        } else {
            files.push(path);
        }
    }
}
