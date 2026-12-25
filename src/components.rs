//! What this executable is made of: its own version, and the public libraries built into it.
//!
//! The model inventory (`succession.rs`) checks them against the published security flaws, next to those of the other tools.
//! The two lock files name exactly what was built. Libraries used only by the tests or by another system are listed too: the
//! lock file does not tell them apart, and one line too many is better than a flaw left out.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use serde_json::{json, Value};

const CRATES: &str = include_str!("../Cargo.lock");
const WEB: &str = include_str!("../web/package-lock.json");
/// How the public base of flaws calls the two registries.
const CRATES_REGISTRY: &str = "crates.io";
const WEB_REGISTRY: &str = "npm";

#[derive(Deserialize)]
struct CargoLock {
    package: Vec<Crate>,
}

#[derive(Deserialize)]
struct Crate {
    name: String,
    version: String,
    /// Absent for this project itself.
    source: Option<String>,
}

#[derive(Deserialize)]
struct WebLock {
    /// By folder: `node_modules/a`, `node_modules/a/node_modules/b`, and an empty name for the interface itself.
    packages: BTreeMap<String, Package>,
}

#[derive(Deserialize)]
struct Package {
    version: Option<String>,
    /// Used to build or test the interface, absent from it.
    #[serde(default)]
    dev: bool,
}

/// `(registry, name, version)`, each once.
fn read(crates: &str, web: &str) -> Result<BTreeSet<(&'static str, String, String)>, String> {
    let crates: CargoLock = toml::from_str(crates).map_err(|e| e.to_string())?;
    let web: WebLock = serde_json::from_str(web).map_err(|e| e.to_string())?;
    let of_crates = crates.package.into_iter().filter(|c| c.source.is_some()).map(|c| (CRATES_REGISTRY, c.name, c.version));
    let of_web = web.packages.into_iter().filter(|(_, p)| !p.dev).filter_map(|(folder, p)| {
        let (_, name) = folder.rsplit_once("node_modules/")?;
        Some((WEB_REGISTRY, name.to_string(), p.version?))
    });
    Ok(of_crates.chain(of_web).collect())
}

/// What the inventory's software route takes.
pub fn list() -> Result<Value, String> {
    let software: Vec<Value> = read(CRATES, WEB)?.into_iter().map(|(registry, name, version)| json!({ "ecosystem": registry, "name": name, "version": version })).collect();
    Ok(json!({ "version": env!("CARGO_PKG_VERSION"), "software": software }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_public_libraries_are_listed_and_neither_this_project_nor_its_build_tools() {
        let crates = "[[package]]\nname = \"us\"\nversion = \"1.0.0\"\n[[package]]\nname = \"a\"\nversion = \"1.2.3\"\nsource = \"registry\"\n";
        let web = r#"{ "packages": { "": { "version": "1.0.0" }, "node_modules/@x/y": { "version": "2.0.0" }, "node_modules/b/node_modules/c": { "version": "3.0.0" }, "node_modules/vite": { "version": "4.0.0", "dev": true } } }"#;
        let found: Vec<_> = read(crates, web).unwrap().into_iter().map(|(registry, name, version)| format!("{registry} {name} {version}")).collect();
        assert_eq!(found, ["crates.io a 1.2.3", "npm @x/y 2.0.0", "npm c 3.0.0"]);
        assert!(read("not a lock file", web).is_err() && read(crates, "{}").is_err());
    }

    #[test]
    fn this_executable_knows_what_it_is_made_of() {
        let list = list().unwrap();
        let names: Vec<&str> = list["software"].as_array().unwrap().iter().map(|s| s["name"].as_str().unwrap()).collect();
        assert!(names.contains(&"tokio") && names.contains(&"react") && !names.contains(&"talixio-agent") && !names.contains(&"vite"));
        assert_eq!(list["version"], env!("CARGO_PKG_VERSION"));
    }
}
