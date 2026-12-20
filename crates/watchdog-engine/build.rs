use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

const BUILD_HINT: &str =
    "run `pnpm --dir frontend install --frozen-lockfile && pnpm --dir frontend build`";

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let frontend = manifest.join("../../frontend");
    let dist = manifest.join("ui-dist");

    emit_rerun(&frontend, &dist);
    require_console(&frontend, &dist);
    write_embed(&dist);
}

fn emit_rerun(frontend: &Path, dist: &Path) {
    for path in stamp_inputs(frontend) {
        println!("cargo:rerun-if-changed={}", path.display());
    }
    println!("cargo:rerun-if-changed={}", frontend.join("src").display());
    println!(
        "cargo:rerun-if-changed={}",
        frontend.join("scripts").display()
    );
    println!("cargo:rerun-if-changed={}", dist.display());
}

fn require_console(frontend: &Path, dist: &Path) {
    if !frontend.is_dir() {
        panic!(
            "frontend sources are missing at {}; the operator console cannot be validated",
            frontend.display()
        );
    }
    for required in [
        "index.html",
        "package.json",
        "tsconfig.json",
        "vite.config.ts",
        "vitest.config.ts",
        "pnpm-lock.yaml",
        "src",
        "scripts",
    ] {
        if !frontend.join(required).exists() {
            panic!("frontend/{required} is missing; the operator console cannot be validated");
        }
    }
    let stamp_path = dist.join("source.sha256");
    let manifest_path = dist.join(".vite/manifest.json");
    if !dist.is_dir() || !stamp_path.is_file() || !manifest_path.is_file() {
        panic!(
            "operator console assets are missing at {}; {BUILD_HINT}",
            dist.display()
        );
    }
    let stamp = fs::read_to_string(&stamp_path)
        .unwrap_or_else(|error| panic!("console stamp {}: {error}", stamp_path.display()));
    let expected = source_hash(frontend);
    if stamp.trim() != expected {
        panic!(
            "operator console assets are stale (stamp {}, sources {}); {BUILD_HINT}",
            stamp.trim(),
            expected
        );
    }
}

fn stamp_inputs(frontend: &Path) -> Vec<PathBuf> {
    let mut inputs = vec![
        frontend.join("index.html"),
        frontend.join("package.json"),
        frontend.join("tsconfig.json"),
        frontend.join("vite.config.ts"),
        frontend.join("vitest.config.ts"),
        frontend.join("pnpm-lock.yaml"),
    ];
    walk(&frontend.join("src"), &mut inputs);
    walk(&frontend.join("scripts"), &mut inputs);
    inputs.retain(|path| path.is_file());
    inputs.sort_by_key(|left| relative(frontend, left));
    inputs
}

fn source_hash(frontend: &Path) -> String {
    let mut hash = Sha256::new();
    for path in stamp_inputs(frontend) {
        hash.update(relative(frontend, &path).as_bytes());
        hash.update([0]);
        let bytes = fs::read(&path)
            .unwrap_or_else(|error| panic!("console input {}: {error}", path.display()));
        hash.update(bytes);
        hash.update([0]);
    }
    hex(&hash.finalize())
}

fn relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

fn walk(dir: &Path, files: &mut Vec<PathBuf>) {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(_) => return,
    };
    for entry in entries {
        let entry =
            entry.unwrap_or_else(|error| panic!("console input {}: {error}", dir.display()));
        let path = entry.path();
        if path.is_dir() {
            walk(&path, files);
        } else if path.is_file() {
            files.push(path);
        }
    }
}

fn write_embed(dist: &Path) {
    let manifest_text = fs::read_to_string(dist.join(".vite/manifest.json"))
        .unwrap_or_else(|error| panic!("console manifest: {error}"));
    let manifest: serde_json::Value = serde_json::from_str(&manifest_text)
        .unwrap_or_else(|error| panic!("console manifest: {error}"));
    let entry = manifest
        .get("index.html")
        .unwrap_or_else(|| panic!("console manifest has no index.html"));
    let js = entry["file"]
        .as_str()
        .unwrap_or_else(|| panic!("console manifest entry has no script"));
    let css_files: Vec<&str> = entry["css"]
        .as_array()
        .map(|files| files.iter().filter_map(|file| file.as_str()).collect())
        .unwrap_or_default();
    if css_files.is_empty() {
        panic!("console manifest entry has no stylesheet");
    }

    let mut assets = Vec::new();
    collect_assets(dist, dist, &mut assets);
    assets.sort_by_key(|asset| asset.0.clone());
    if assets.is_empty() {
        panic!("operator console dist contains no embeddable assets; {BUILD_HINT}");
    }
    if !assets.iter().any(|(name, _, _)| name == js) {
        panic!("console script {js} is missing from the built assets; {BUILD_HINT}");
    }
    for css in &css_files {
        if !assets.iter().any(|(name, _, _)| name == css) {
            panic!("console stylesheet {css} is missing from the built assets; {BUILD_HINT}");
        }
    }

    let out = PathBuf::from(env::var("OUT_DIR").unwrap()).join("console_embed.rs");
    let mut body = String::from(
        "pub struct ConsoleAsset {\n    pub path: &'static str,\n    pub bytes: &'static [u8],\n    pub content_type: &'static str,\n}\n\n",
    );
    body.push_str(&format!(
        "pub const CONSOLE_SCRIPT: &str = \"/assets/console/{js}\";\n"
    ));
    body.push_str(&format!(
        "pub const CONSOLE_STYLE: &str = \"/assets/console/{}\";\n",
        css_files[0]
    ));
    body.push_str("pub const CONSOLE_STYLES: &[&str] = &[\n");
    for css in &css_files {
        body.push_str(&format!("    \"/assets/console/{css}\",\n"));
    }
    body.push_str("];\n");
    body.push_str("pub const CONSOLE_ASSETS: &[ConsoleAsset] = &[\n");
    for (name, path, content_type) in assets {
        if name.contains('"') || path.to_string_lossy().contains('"') {
            panic!("console asset path is not embeddable: {name}");
        }
        body.push_str(&format!(
            "    ConsoleAsset {{ path: \"/assets/console/{name}\", bytes: include_bytes!(r\"{}\"), content_type: \"{content_type}\" }},\n",
            path.display()
        ));
    }
    body.push_str("];\n");
    fs::write(out, body).unwrap();
}

fn collect_assets(root: &Path, dir: &Path, assets: &mut Vec<(String, PathBuf, &'static str)>) {
    let entries =
        fs::read_dir(dir).unwrap_or_else(|error| panic!("console dist {}: {error}", dir.display()));
    for entry in entries {
        let entry = entry.unwrap_or_else(|error| panic!("console dist {}: {error}", dir.display()));
        let path = entry.path();
        let name = relative(root, &path);
        if name
            .split('/')
            .any(|part| part.starts_with('.') || part == "..")
        {
            continue;
        }
        if path.is_dir() {
            collect_assets(root, &path, assets);
            continue;
        }
        if name == "source.sha256" || name == "index.html" {
            continue;
        }
        let content_type = content_type(&name).unwrap_or_else(|| {
            panic!("console asset {name} has an unsupported type; extend the embed contract")
        });
        assets.push((name, path, content_type));
    }
}

fn content_type(name: &str) -> Option<&'static str> {
    let lower = name.to_ascii_lowercase();
    Some(if lower.ends_with(".js") {
        "text/javascript; charset=utf-8"
    } else if lower.ends_with(".css") {
        "text/css; charset=utf-8"
    } else if lower.ends_with(".svg") {
        "image/svg+xml"
    } else if lower.ends_with(".png") {
        "image/png"
    } else if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
        "image/jpeg"
    } else if lower.ends_with(".webp") {
        "image/webp"
    } else if lower.ends_with(".ico") {
        "image/x-icon"
    } else if lower.ends_with(".woff2") {
        "font/woff2"
    } else if lower.ends_with(".woff") {
        "font/woff"
    } else if lower.ends_with(".json") || lower.ends_with(".map") {
        "application/json"
    } else if lower.ends_with(".txt") {
        "text/plain; charset=utf-8"
    } else if lower.ends_with(".wasm") {
        "application/wasm"
    } else {
        return None;
    })
}

fn hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}
