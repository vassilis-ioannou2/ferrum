//! Collects the licences of all artwork and libraries in the application.
//!
//! Nearly all of them require that their copyright notice accompanies the
//! program. The result is shipped with every package.

use crate::args::{Args, fail};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::path::Path;
use std::process::Command;

const PLATFORMS: [&str; 2] = ["x86_64-unknown-linux-gnu", "x86_64-pc-windows-msvc"];
const APPLICATION: &str = "ferrum";
const ARTWORK: &str = include_str!("../../app/assets/NOTICE.txt");

#[derive(PartialEq, Eq, PartialOrd, Ord, Clone)]
struct Library {
    name: String,
    version: String,
    license: String,
    folder: String,
}

fn text(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or_default().to_string()
}

fn list<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value[key].as_array().map_or(&[], Vec::as_slice)
}

/// Everything the application is linked with on one platform. Tools that are
/// only used during the build do not count.
fn libraries(metadata: &Value) -> BTreeSet<Library> {
    let packages: BTreeMap<&str, &Value> =
        list(metadata, "packages").iter().filter_map(|p| Some((p["id"].as_str()?, p))).collect();
    let nodes: BTreeMap<&str, &Value> = list(&metadata["resolve"], "nodes")
        .iter()
        .filter_map(|n| Some((n["id"].as_str()?, n)))
        .collect();
    let start = packages.iter().find(|(_, p)| p["name"] == APPLICATION).map(|(id, _)| *id);
    let mut open: Vec<&str> = start.into_iter().collect();
    let mut seen: BTreeSet<&str> = open.iter().copied().collect();
    let mut result = BTreeSet::new();
    while let Some(id) = open.pop() {
        for dependency in nodes.get(id).map_or(&[][..], |n| list(n, "deps")) {
            let linked = list(dependency, "dep_kinds").iter().any(|kind| kind["kind"].is_null());
            if let Some(next) = dependency["pkg"].as_str()
                && linked
                && seen.insert(next)
            {
                open.push(next);
            }
        }
        let package = packages[id];
        // Packages without a source belong to this project.
        if !package["source"].is_null() {
            let manifest = text(package, "manifest_path");
            let folder = Path::new(&manifest).parent().unwrap_or(Path::new("."));
            result.insert(Library {
                name: text(package, "name"),
                version: text(package, "version"),
                license: text(package, "license"),
                folder: folder.to_string_lossy().into_owned(),
            });
        }
    }
    result
}

/// The licence files of a library, with uniform line ends.
fn license_texts(folder: &Path) -> Vec<String> {
    let files_in = |folder: &Path| {
        let entries = std::fs::read_dir(folder).into_iter().flatten();
        entries.filter_map(|e| Some(e.ok()?.path())).filter(|path| path.is_file())
    };
    let named_like_a_licence = files_in(folder).filter(|path| {
        let name = path.file_name().unwrap_or_default().to_string_lossy().to_uppercase();
        let known = ["LICENSE", "LICENCE", "COPYING", "COPYRIGHT", "NOTICE", "UNLICENSE"];
        known.iter().any(|start| name.starts_with(start))
    });
    // Fonts have licences of their own next to them.
    let of_fonts =
        files_in(&folder.join("fonts")).filter(|p| p.extension().is_some_and(|e| e == "txt"));
    let mut files: Vec<_> = named_like_a_licence.chain(of_fonts).collect();
    files.sort();
    files
        .iter()
        .filter_map(|path| std::fs::read(path).ok())
        .map(|bytes| {
            let text = String::from_utf8_lossy(&bytes).replace('\r', "");
            let lines: Vec<&str> = text.trim_matches('\n').lines().map(str::trim_end).collect();
            lines.join("\n")
        })
        .filter(|text| !text.is_empty())
        .collect()
}

/// `notices --out FILE`
pub fn command(mut args: Args) {
    let out = args.text("--out").unwrap_or_else(|| fail("--out: file missing"));
    args.done();
    let mut all = BTreeSet::new();
    for platform in PLATFORMS {
        let output = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
            .args(["metadata", "--format-version", "1", "--locked", "--filter-platform", platform])
            .output()
            .unwrap_or_else(|e| fail(format!("cannot run cargo: {e}")));
        if !output.status.success() {
            fail(String::from_utf8_lossy(&output.stderr));
        }
        let metadata = serde_json::from_slice(&output.stdout).unwrap_or_else(|e| fail(e));
        all.extend(libraries(&metadata));
    }
    if all.is_empty() {
        fail("no libraries found");
    }

    // The same text is often used by many libraries.
    let mut texts: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut without = Vec::new();
    for library in &all {
        let label = format!("{} {}", library.name, library.version);
        let found = license_texts(Path::new(&library.folder));
        if found.is_empty() {
            without.push(format!("{label} ({})", library.license));
        }
        for text in found {
            let users = texts.entry(text).or_default();
            if !users.contains(&label) {
                users.push(label.clone());
            }
        }
    }

    let mut result = String::from(ARTWORK);
    result += "\n\nLibraries in Ferrum\n===================\n\n\
               Ferrum contains the following open source libraries. Their licences are listed \
               below.\n\n";
    for library in &all {
        let _ = writeln!(result, "{} {}: {}", library.name, library.version, library.license);
    }
    if !without.is_empty() {
        let _ = write!(
            result,
            "\nThese come without a licence file; the licences they name are the standard ones:\n{}\n",
            without.join("\n")
        );
    }
    let mut texts: Vec<_> = texts.into_iter().collect();
    texts.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
    for (text, users) in &texts {
        let _ = write!(result, "\n{}\n{}\n\n{text}\n", "=".repeat(80), users.join(", "));
    }
    if let Err(e) = std::fs::write(&out, result) {
        fail(format!("cannot write {out}: {e}"));
    }
    println!(
        "{} libraries, {} different licence texts, {} without one",
        all.len(),
        texts.len(),
        without.len()
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_linked_libraries_count() {
        let package = |name: &str, source: Value| {
            serde_json::json!({"id": name, "name": name, "version": "1.0.0", "license": "MIT",
                "source": source, "manifest_path": format!("/x/{name}/Cargo.toml")})
        };
        let dependency = |name: &str, kind: Value| serde_json::json!({"pkg": name, "dep_kinds": [{"kind": kind}]});
        let registry = Value::from("registry");
        let metadata = serde_json::json!({
            "packages": [
                package("ferrum", Value::Null), package("own", Value::Null),
                package("linked", registry.clone()), package("deep", registry.clone()),
                package("build-tool", registry.clone()), package("unrelated", registry)
            ],
            "resolve": {"nodes": [
                {"id": "ferrum", "deps": [dependency("own", Value::Null),
                    dependency("build-tool", Value::from("build"))]},
                {"id": "own", "deps": [dependency("linked", Value::Null)]},
                {"id": "linked", "deps": [dependency("deep", Value::Null)]},
                {"id": "unrelated", "deps": []}
            ]}
        });
        let names: Vec<String> = libraries(&metadata).into_iter().map(|l| l.name).collect();
        assert_eq!(names, ["deep", "linked"]);
    }
}
