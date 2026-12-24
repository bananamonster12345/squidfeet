//! Prints the licence texts of every Rust package in the lockfile, for `THIRD_PARTY_NOTICES_SERVER`.
//! `deny.toml` decides which licences are allowed. This only collects the texts.

use std::{fs, path::Path, process::Command};

use anyhow::{Context, ensure};
use serde_json::Value;

fn main() -> anyhow::Result<()> {
    let out = Command::new("cargo")
        .args(["metadata", "--format-version", "1", "--locked"])
        .output()?;
    ensure!(
        out.status.success(),
        "cargo metadata failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let metadata: Value = serde_json::from_slice(&out.stdout)?;

    for package in metadata["packages"].as_array().context("no packages")? {
        // Our own crates have no source.
        if package["source"].is_null() {
            continue;
        }
        let field = |name: &str| package[name].as_str().unwrap_or("not stated").to_owned();
        println!(
            "{}\n{} {}\nLicence: {}\n",
            "=".repeat(78),
            field("name"),
            field("version"),
            field("license")
        );
        let manifest = field("manifest_path");
        let texts = licence_texts(Path::new(&manifest).parent().context("no package folder")?)?;
        if texts.is_empty() {
            println!("The package has no licence file. See its licence identifier above.\n");
        }
        for text in texts {
            println!("{}\n", text.trim());
        }
    }
    Ok(())
}

fn licence_texts(folder: &Path) -> anyhow::Result<Vec<String>> {
    let mut files: Vec<_> = fs::read_dir(folder)?.collect::<Result<_, _>>()?;
    files.sort_by_key(|f| f.file_name());
    let mut texts = Vec::new();
    for file in files {
        let name = file.file_name().to_string_lossy().to_lowercase();
        let wanted = ["license", "licence", "notice", "copying"]
            .iter()
            .any(|p| name.starts_with(p));
        if wanted && file.path().is_file() {
            texts.push(String::from_utf8_lossy(&fs::read(file.path())?).into_owned());
        }
    }
    Ok(texts)
}
