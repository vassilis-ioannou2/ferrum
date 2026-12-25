//! Collects the licences of everything in the application that others have made.
//!
//! Nearly all of them require that their copyright notice accompanies the
//! program. The result is shipped with every package.

use crate::args::{Args, fail};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

const PLATFORMS: [&str; 4] = [
    "x86_64-unknown-linux-gnu",
    "x86_64-pc-windows-msvc",
    "aarch64-apple-darwin",
    "x86_64-apple-darwin",
];
const APPLICATION: &str = "ferrum";
const CREDITS: &str = include_str!("../../app/assets/NOTICE.txt");

#[derive(PartialEq, Eq, PartialOrd, Ord, Clone, Debug)]
struct Library {
    name: String,
    version: String,
    license: String,
    /// The texts that have to accompany it.
    notices: Vec<String>,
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
            result.insert(Library {
                name: text(package, "name"),
                version: text(package, "version"),
                license: text(package, "license"),
                notices: license_texts(Path::new(&manifest).parent().unwrap_or(Path::new("."))),
            });
        }
    }
    result
}

/// The licence files of a library.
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
    let texts = files.iter().filter_map(|path| std::fs::read(path).ok());
    texts.map(|bytes| tidy(&String::from_utf8_lossy(&bytes))).filter(|t| !t.is_empty()).collect()
}

/// The same text without what cannot be seen, so that it is recognised when it comes again.
fn tidy(text: &str) -> String {
    let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
    lines.join("\n").trim_matches('\n').to_string()
}

/// What a program of the Rust toolchain prints.
fn ask(program: &str, args: &[&str]) -> String {
    let name = std::env::var(program.to_uppercase()).unwrap_or_else(|_| program.into());
    let output = Command::new(name).args(args).output();
    let output = output.unwrap_or_else(|e| fail(format!("cannot run {program}: {e}")));
    if !output.status.success() {
        fail(String::from_utf8_lossy(&output.stderr));
    }
    String::from_utf8_lossy(&output.stdout).trim_end().to_string()
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path)
        .unwrap_or_else(|e| fail(format!("cannot read {}: {e}", path.display())))
}

/// Rust's standard library, which is a part of every program, and what it consists of.
fn standard_library() -> Vec<Library> {
    /// These belong to its error reports, but are missing in the file below.
    const FORGOTTEN: [&str; 4] = ["addr2line", "adler2", "miniz_oxide", "object"];

    let version = ask("rustc", &["--version"]);
    let toolchain = PathBuf::from(ask("rustc", &["--print", "sysroot"]));
    // Everything that can end up in a program is there in compiled form, for example as
    // "libhashbrown-2f05b1ab5b9dcd2a.rlib".
    let platforms = std::fs::read_dir(toolchain.join("lib/rustlib")).into_iter().flatten();
    let compiled: BTreeSet<String> = platforms
        .filter_map(|platform| std::fs::read_dir(platform.ok()?.path().join("lib")).ok())
        .flatten()
        .filter_map(|file| {
            let file = file.ok()?.file_name().into_string().ok()?;
            let name = file.strip_prefix("lib")?.strip_suffix(".rlib")?;
            Some(name.rsplit_once('-')?.0.to_string())
        })
        .collect();

    let folder = toolchain.join("share/doc/rust");
    let (own, mut result) = parts(&read(&folder.join("COPYRIGHT-library.html")), &compiled);
    let licences = ["MIT", "Unicode-3.0"].map(|l| read(&folder.join(format!("licenses/{l}.txt"))));
    result.push(Library {
        name: "Rust standard library".into(),
        version: version.split(' ').nth(1).unwrap_or_default().into(),
        license: "MIT OR Apache-2.0".into(),
        notices: std::iter::once(own).chain(licences.map(|text| tidy(&text))).collect(),
    });
    result.extend(FORGOTTEN.map(|name| Library {
        name: name.into(),
        version: "in the Rust standard library".into(),
        license: "MIT OR Apache-2.0".into(),
        notices: Vec::new(),
    }));
    result
}

/// Reads Rust's file about the copyrights in its standard library. Returns what it says about
/// Rust's own source code, and those of the libraries by others that have been `compiled`.
fn parts(html: &str, compiled: &BTreeSet<String>) -> (String, Vec<Library>) {
    fn between<'a>(text: &'a str, start: &str, end: &str) -> &'a str {
        let rest = text.split_once(start).map_or("", |(_, rest)| rest);
        rest.split_once(end).map_or("", |(inside, _)| inside).trim()
    }
    fn plain(html: &str) -> String {
        let pieces = html.split('<').map(|piece| piece.split_once('>').map_or(piece, |p| p.1));
        let mut text: String = pieces.collect();
        for (code, sign) in [("&#34;", "\""), ("&#39;", "'"), ("&#60;", "<"), ("&#62;", ">")] {
            text = text.replace(code, sign);
        }
        tidy(&text)
    }

    let mut sections = html.split("<h3>");
    let own = plain(between(sections.next().unwrap_or_default(), "In-tree files</h2>", "<h2"));
    let own: Vec<&str> = own.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
    let others = sections.filter_map(|section| {
        // The title is a picture and something like "rustc-demangle-0.1.28".
        let title = between(section, " ", "</h3>");
        let digit = |at: &usize| title[at + 1..].starts_with(|c: char| c.is_ascii_digit());
        let dash = title.match_indices('-').map(|(at, _)| at).find(digit)?;
        let notices = section.split("<pre>").skip(1).filter_map(|text| text.split_once("</pre>"));
        compiled.contains(&title[..dash].replace('-', "_")).then(|| Library {
            name: title[..dash].into(),
            version: title[dash + 1..].into(),
            license: between(section, "License:</b>", "</p>").into(),
            notices: notices.map(|(text, _)| plain(text)).collect(),
        })
    });
    (own.join("\n"), others.collect())
}

/// `notices --out FILE [--also NAME=FILE]`: something else that becomes a part of the
/// programs, and its notice.
pub fn command(mut args: Args) {
    let out = args.text("--out").unwrap_or_else(|| fail("--out: file missing"));
    let also = args.text("--also");
    args.done();
    let mut all = BTreeSet::from_iter(standard_library());
    for platform in PLATFORMS {
        let metadata =
            ["metadata", "--format-version", "1", "--locked", "--filter-platform", platform];
        let metadata = serde_json::from_str(&ask("cargo", &metadata)).unwrap_or_else(|e| fail(e));
        let found = libraries(&metadata);
        if found.is_empty() {
            fail("no libraries found");
        }
        all.extend(found);
    }
    if let Some(also) = also {
        let Some((name, file)) = also.split_once('=') else { fail("--also: NAME=FILE expected") };
        all.insert(Library {
            name: name.into(),
            version: String::new(),
            license: "see below".into(),
            notices: vec![tidy(&read(Path::new(file)))],
        });
    }

    // The same text is often used by many libraries.
    let mut texts: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    let mut without = Vec::new();
    let mut result = String::from(CREDITS);
    result += "\n\nLibraries in Ferrum\n===================\n\n\
               Ferrum contains the following open source libraries. Their licences are listed \
               below.\n\n";
    for library in &all {
        let label = format!("{} {}", library.name, library.version).trim_end().to_string();
        let _ = writeln!(result, "{label}: {}", library.license);
        if library.notices.is_empty() {
            without.push(format!("{label} ({})", library.license));
        }
        for text in &library.notices {
            let users = texts.entry(text).or_default();
            if !users.contains(&label) {
                users.push(label.clone());
            }
        }
    }
    if !without.is_empty() {
        let _ = write!(
            result,
            "\nThese come without a licence file; the licences they name are the standard ones:\n{}\n",
            without.join("\n")
        );
    }
    let mut texts: Vec<_> = texts.into_iter().collect();
    texts.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(b.0)));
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

    #[test]
    fn parts_of_the_standard_library() {
        let html = "<h2>In-tree files</h2>\n<div>\n <p><b>License:</b> MIT</p>\n\n</div>\n<h2>\
            Others</h2> <h3>📦 rustc-demangle-0.1.28</h3> <p><b>License:</b> MIT/Apache-2.0</p>\
            <pre>\n  By &#34;A&#34; &#60;a@b.c&#62;  \n  </pre> <pre>Two</pre> <h3>📦 clap-4.6.0</h3>";
        let compiled = BTreeSet::from(["rustc_demangle".to_string(), "std".to_string()]);
        let (own, others) = parts(html, &compiled);
        assert_eq!(own, "License: MIT");
        let [library] = &others[..] else { panic!("{others:?}") };
        assert_eq!((&library.name[..], &library.version[..]), ("rustc-demangle", "0.1.28"));
        assert_eq!(library.license, "MIT/Apache-2.0");
        assert_eq!(library.notices, ["  By \"A\" <a@b.c>", "Two"]);
    }
}
