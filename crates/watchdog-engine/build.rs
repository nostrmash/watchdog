use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let frontend = manifest.join("../../frontend");
    let dist = manifest.join("ui-dist");
    println!("cargo:rerun-if-changed={}", frontend.join("src").display());
    println!(
        "cargo:rerun-if-changed={}",
        frontend.join("package.json").display()
    );
    println!(
        "cargo:rerun-if-changed={}",
        frontend.join("vite.config.ts").display()
    );
    println!("cargo:rerun-if-changed={}", dist.display());

    if !console_ready(&frontend, &dist) {
        build_console(&frontend);
    }
    if !console_ready(&frontend, &dist) {
        panic!(
            "the operator console assets are missing or stale; run `pnpm --dir frontend install --frozen-lockfile && pnpm --dir frontend build`"
        );
    }
    write_embed(&dist);
}

fn console_ready(frontend: &Path, dist: &Path) -> bool {
    let stamp = dist.join("source.sha256");
    let manifest = dist.join(".vite/manifest.json");
    if !stamp.is_file() || !manifest.is_file() {
        return false;
    }
    let expected = fs::read_to_string(stamp).unwrap_or_default();
    expected.trim() == source_hash(frontend)
}

fn source_hash(frontend: &Path) -> String {
    let script = frontend.join("scripts/stamp-source.mjs");
    let output = Command::new("node")
        .arg(script)
        .arg("--print")
        .current_dir(frontend)
        .output();
    match output {
        Ok(result) if result.status.success() => {
            String::from_utf8_lossy(&result.stdout).trim().to_string()
        }
        _ => String::new(),
    }
}

fn build_console(frontend: &Path) {
    let install = Command::new("pnpm")
        .args(["--dir"])
        .arg(frontend)
        .args(["install", "--frozen-lockfile"])
        .status();
    if !matches!(install, Ok(status) if status.success()) {
        return;
    }
    let _ = Command::new("pnpm")
        .args(["--dir"])
        .arg(frontend)
        .arg("build")
        .status();
}

fn write_embed(dist: &Path) {
    let manifest_text = fs::read_to_string(dist.join(".vite/manifest.json"))
        .unwrap_or_else(|error| panic!("console manifest: {error}"));
    let manifest: serde_json::Value = serde_json::from_str(&manifest_text)
        .unwrap_or_else(|error| panic!("console manifest: {error}"));
    let entry = manifest
        .get("index.html")
        .unwrap_or_else(|| panic!("console manifest has no index.html"));
    let js = entry["file"].as_str().expect("console script");
    let css = entry["css"]
        .as_array()
        .and_then(|files| files.first())
        .and_then(|file| file.as_str())
        .expect("console stylesheet");
    let out = PathBuf::from(env::var("OUT_DIR").unwrap()).join("console_embed.rs");
    let mut body = String::from(
        "pub struct ConsoleAsset {\n    pub path: &'static str,\n    pub bytes: &'static [u8],\n    pub content_type: &'static str,\n}\n\n",
    );
    body.push_str(&format!(
        "pub const CONSOLE_SCRIPT: &str = \"/assets/console/{js}\";\n"
    ));
    body.push_str(&format!(
        "pub const CONSOLE_STYLE: &str = \"/assets/console/{css}\";\n"
    ));
    body.push_str("pub const CONSOLE_ASSETS: &[ConsoleAsset] = &[\n");
    for file in fs::read_dir(dist).unwrap() {
        let file = file.unwrap();
        let name = file.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') || name == "source.sha256" {
            continue;
        }
        let content_type = if name.ends_with(".js") {
            "text/javascript; charset=utf-8"
        } else if name.ends_with(".css") {
            "text/css; charset=utf-8"
        } else {
            continue;
        };
        let path = file.path();
        body.push_str(&format!(
            "    ConsoleAsset {{ path: \"/assets/console/{name}\", bytes: include_bytes!(r\"{}\"), content_type: \"{content_type}\" }},\n",
            path.display()
        ));
    }
    body.push_str("];\n");
    fs::write(out, body).unwrap();
}
