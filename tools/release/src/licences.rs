//! The licences of what Motodesk is built with, written as one text the application carries
//! (« Aide » › « Licences des composants libres »). It is made from the locked dependencies of
//! the application as built for Windows, and the tests below refuse a text that is out of date
//! and a component under terms nobody has looked at.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

use crate::{Outcome, read_text};

/// The package whose dependencies the installer carries, and the platform it is built for.
const APPLICATION: &str = "motodesk-gpui";
const PLATFORM: &str = "x86_64-pc-windows-msvc";

/// Licences that ask for no more than their text and copyright lines to travel with the
/// program. A component under anything else is looked at, then listed below by name.
const REVIEWED: &[&str] = &[
    "0BSD",
    "Apache-2.0",
    "Apache-2.0 WITH LLVM-exception",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "BSL-1.0",
    "CC0-1.0",
    "CDLA-Permissive-2.0",
    "ISC",
    "MIT",
    "MIT-0",
    "Unicode-3.0",
    "Unlicense",
    "Zlib",
];

/// Components accepted one by one, because their licence asks for more. MPL-2.0: the source of
/// the files it covers must stay obtainable. Motodesk changes none of them, and the text says
/// where each component's source is.
const ACCEPTED: &[(&str, &str)] = &[("option-ext", "MPL-2.0")];

/// The standard texts, for the components published without a licence file of their own.
const REFERENCE: &[(&str, &str)] = &[("MIT", include_str!("../licences/MIT.txt")), ("Apache-2.0", include_str!("../licences/Apache-2.0.txt"))];

/// The licence of the interface's font, kept next to it.
const FONT_LICENCE: &str = "crates/motodesk-ui/assets/fonts/Inter-LICENSE.txt";

/// An outside package the application is built from.
struct Component {
    name: String,
    version: String,
    /// The SPDX expression its manifest declares; empty when it declares none.
    licence: String,
    authors: Vec<String>,
    /// The licence and notice files it was published with: their path in the package, and text.
    files: Vec<(String, String)>,
}

/// Whether the terms of `expression` can be met with licences `allowed` says yes to: one side
/// of an `OR` is enough, an `AND` needs both. `/` is the old way of writing `OR`.
fn accepts(expression: &str, allowed: &dyn Fn(&str) -> bool) -> bool {
    let spaced = expression.replace('/', " OR ").replace('(', " ( ").replace(')', " ) ");
    let tokens: Vec<&str> = spaced.split_whitespace().collect();
    let mut at = 0;
    any_of(&tokens, &mut at, allowed).is_some_and(|accepted| accepted && at == tokens.len())
}

/// `all ( OR all )*`; `None` when the expression does not read.
fn any_of(tokens: &[&str], at: &mut usize, allowed: &dyn Fn(&str) -> bool) -> Option<bool> {
    let mut accepted = all_of(tokens, at, allowed)?;
    while tokens.get(*at) == Some(&"OR") {
        *at += 1;
        // Read the other side even when this one is enough.
        accepted |= all_of(tokens, at, allowed)?;
    }
    Some(accepted)
}

/// `term ( AND term )*`.
fn all_of(tokens: &[&str], at: &mut usize, allowed: &dyn Fn(&str) -> bool) -> Option<bool> {
    let mut accepted = term(tokens, at, allowed)?;
    while tokens.get(*at) == Some(&"AND") {
        *at += 1;
        accepted &= term(tokens, at, allowed)?;
    }
    Some(accepted)
}

/// A licence, a licence `WITH` an exception, or a bracketed expression.
fn term(tokens: &[&str], at: &mut usize, allowed: &dyn Fn(&str) -> bool) -> Option<bool> {
    let first = *tokens.get(*at)?;
    *at += 1;
    match first {
        "(" => {
            let accepted = any_of(tokens, at, allowed)?;
            (tokens.get(*at) == Some(&")")).then(|| {
                *at += 1;
                accepted
            })
        }
        ")" | "OR" | "AND" | "WITH" => None,
        licence if tokens.get(*at) == Some(&"WITH") => {
            let exception = tokens.get(*at + 1)?;
            *at += 2;
            Some(allowed(&format!("{licence} WITH {exception}")))
        }
        licence => Some(allowed(licence)),
    }
}

fn is_reviewed(name: &str, licence: &str) -> bool {
    accepts(licence, &|one| REVIEWED.contains(&one) || ACCEPTED.contains(&(name, one)))
}

/// A licence text as it is written out: the same on every machine, whatever the line endings
/// of the file it comes from.
fn tidy(text: &str) -> String {
    let lines: Vec<&str> = text.trim_start_matches('\u{feff}').lines().map(str::trim_end).collect();
    lines.join("\n").trim_matches('\n').to_string()
}

fn is_licence_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    ["licence", "license", "copying", "copyright", "notice", "unlicense"].iter().any(|start| name.starts_with(start))
}

/// The licence and notice files at the root of a package, those inside a folder of that name,
/// and the one its manifest points to.
fn licence_files(folder: &Path, declared: Option<&str>) -> Outcome<Vec<(String, String)>> {
    let entries = |folder: &Path| -> Outcome<Vec<(String, PathBuf)>> {
        std::fs::read_dir(folder)
            .map_err(|error| format!("{}: {error}", folder.display()))?
            .map(|entry| {
                let entry = entry.map_err(|error| format!("{}: {error}", folder.display()))?;
                Ok((entry.file_name().to_string_lossy().into_owned(), entry.path()))
            })
            .collect()
    };
    let mut found = BTreeSet::new();
    for (name, path) in entries(folder)?.into_iter().filter(|(name, _)| is_licence_name(name)) {
        if path.is_dir() {
            found.extend(entries(&path)?.into_iter().filter(|(_, path)| path.is_file()).map(|(inner, path)| (format!("{name}/{inner}"), path)));
        } else {
            found.insert((name, path));
        }
    }
    if let Some(declared) = declared {
        let declared = declared.trim_start_matches("./").replace('\\', "/");
        if !found.iter().any(|(name, _)| *name == declared) {
            found.insert((declared.clone(), folder.join(&declared)));
        }
    }
    found
        .into_iter()
        .map(|(name, path)| {
            let bytes = std::fs::read(&path).map_err(|error| format!("{}: {error}", path.display()))?;
            Ok((name, tidy(&String::from_utf8_lossy(&bytes))))
        })
        .collect()
}

/// The outside packages the application is built from, by name and version: its dependencies,
/// theirs, and so on, without what only the tests or the build scripts use.
fn components(workspace: &Path) -> Outcome<Vec<Component>> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let output = Command::new(cargo)
        .args(["metadata", "--format-version", "1", "--locked", "--filter-platform", PLATFORM])
        .current_dir(workspace)
        .output()
        .map_err(|error| format!("cargo metadata did not start: {error}"))?;
    if !output.status.success() {
        return Err(format!("cargo metadata failed: {}", String::from_utf8_lossy(&output.stderr).trim()));
    }
    let metadata: Value = serde_json::from_slice(&output.stdout).map_err(|error| format!("cargo metadata: {error}"))?;
    let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
    let text = |value: &Value| value.as_str().unwrap_or_default().to_string();

    let packages: HashMap<String, Value> = list(&metadata["packages"]).into_iter().map(|package| (text(&package["id"]), package)).collect();
    let dependencies: HashMap<String, Value> =
        list(&metadata["resolve"]["nodes"]).into_iter().map(|node| (text(&node["id"]), node["deps"].clone())).collect();
    let application = packages
        .iter()
        .find(|(_, package)| package["name"] == APPLICATION)
        .map(|(id, _)| id.clone())
        .ok_or_else(|| format!("the workspace has no package {APPLICATION}"))?;

    let mut reached = BTreeSet::new();
    let mut next = vec![application];
    while let Some(id) = next.pop() {
        if !reached.insert(id.clone()) {
            continue;
        }
        for dependency in list(dependencies.get(&id).unwrap_or(&Value::Null)) {
            // A kind of `null` is an ordinary dependency, one that ends up in the program.
            if list(&dependency["dep_kinds"]).iter().any(|kind| kind["kind"].is_null()) {
                next.push(text(&dependency["pkg"]));
            }
        }
    }

    let mut components = Vec::new();
    for package in reached.iter().filter_map(|id| packages.get(id)) {
        // The workspace's own packages have no source: they are Motodesk.
        if package["source"].is_null() {
            continue;
        }
        let folder = PathBuf::from(text(&package["manifest_path"]));
        let folder = folder.parent().ok_or("a manifest without a folder")?;
        components.push(Component {
            name: text(&package["name"]),
            version: text(&package["version"]),
            licence: text(&package["license"]),
            authors: list(&package["authors"]).iter().map(text).collect(),
            files: licence_files(folder, package["license_file"].as_str())?,
        });
    }
    components.sort_by(|a, b| (&a.name, &a.version).cmp(&(&b.name, &b.version)));
    Ok(components)
}

fn heading(text: &str) -> String {
    format!("\n\n{text}\n{}\n\n", "=".repeat(text.chars().count()))
}

fn block(title: &str, text: &str) -> String {
    format!("\n{}\n{title}\n{}\n\n{text}\n", "=".repeat(80), "-".repeat(80))
}

/// The whole text, from the components and the font's licence.
fn written(components: &[Component], font: &str) -> Outcome<String> {
    let refused: Vec<String> = components
        .iter()
        .filter(|c| !is_reviewed(&c.name, &c.licence))
        .map(|c| format!("{} {} ({})", c.name, c.version, if c.licence.is_empty() { "no declared licence" } else { &c.licence }))
        .collect();
    if !refused.is_empty() {
        return Err(format!("under terms nobody has looked at (tools/release/src/licences.rs): {}", refused.join(", ")));
    }
    let bare: Vec<&Component> = components.iter().filter(|c| c.files.is_empty()).collect();
    if let Some(c) = bare.iter().find(|c| !accepts(&c.licence, &|one| REFERENCE.iter().any(|(known, _)| *known == one))) {
        return Err(format!("{} {} has no licence file, and there is no standard text here for {}", c.name, c.version, c.licence));
    }

    let mut out = String::from(
        "Motodesk — composants libres\n\n\
         Motodesk est construit avec les composants ci-dessous. Chacun reste soumis à sa propre licence,\n\
         reproduite plus loin : la licence de Motodesk ne s'y applique pas.\n\n\
         Ce texte est écrit à partir des dépendances verrouillées du projet\n\
         (cargo run -p motodesk-release -- licences desktop-gpui/THIRD-PARTY-LICENSES.txt).",
    );

    out.push_str(&heading("Autres éléments"));
    out.push_str(
        "- Police Inter, sous SIL Open Font License 1.1 : texte sous « Police Inter ».\n\
         - Icônes Lucide (ISC ; MIT pour celles issues de Feather) : texte sous « gpui-kit-assets ».\n\
         - SQLite, compilé dans l'application : domaine public (https://sqlite.org/copyright.html).\n\
         - Bibliothèque standard de Rust, sous MIT ou Apache-2.0, par les contributeurs du projet Rust\n\
         \x20 (https://github.com/rust-lang/rust) : textes sous « Textes de référence ».\n",
    );

    out.push_str(&heading(&format!("Composants ({})", components.len())));
    for c in components {
        out.push_str(&format!("{} {} — {} — https://crates.io/crates/{}/{}\n", c.name, c.version, c.licence, c.name, c.version));
    }

    out.push_str(&heading("Composants publiés sans fichier de licence"));
    out.push_str("Leur licence déclarée s'applique, avec le texte donné sous « Textes de référence ».\n\n");
    for c in &bare {
        let by = if c.authors.is_empty() { format!("les auteurs de {}", c.name) } else { c.authors.join(", ") };
        out.push_str(&format!("- {} {} — {} — {by}\n", c.name, c.version, c.licence));
    }

    out.push_str(&heading("Textes des licences"));
    // Many components carry the very same text: it is written once, under all their names.
    let mut texts: Vec<(Vec<String>, &str)> = Vec::new();
    let mut seen: HashMap<String, usize> = HashMap::new();
    for c in components {
        for (file, text) in &c.files {
            let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
            let at = *seen.entry(words).or_insert_with(|| {
                texts.push((Vec::new(), text));
                texts.len() - 1
            });
            texts[at].0.push(format!("{} {} ({file})", c.name, c.version));
        }
    }
    for (names, text) in texts {
        out.push_str(&block(&names.join("\n"), text));
    }
    out.push_str(&block("Police Inter", &tidy(font)));

    out.push_str(&heading("Textes de référence"));
    for (name, text) in REFERENCE {
        out.push_str(&block(name, &tidy(text)));
    }
    Ok(out)
}

/// The text for the application of the workspace at `workspace`.
pub fn notices(workspace: &Path) -> Outcome<String> {
    let font = read_text(&workspace.join(FONT_LICENCE).to_string_lossy())?;
    written(&components(workspace)?, &font)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    #[test]
    fn terms_are_met_by_one_side_of_a_choice_and_both_sides_of_a_sum() {
        let ours = |licence: &str| ["MIT", "Apache-2.0", "Apache-2.0 WITH LLVM-exception"].contains(&licence);
        for met in ["MIT", "GPL-3.0 OR MIT", "MIT/Apache-2.0", "MIT / GPL-3.0", "(MIT OR GPL-3.0) AND Apache-2.0", "Apache-2.0 WITH LLVM-exception OR GPL-3.0"] {
            assert!(accepts(met, &ours), "{met}");
        }
        for not_met in ["", "GPL-3.0", "MIT AND GPL-3.0", "(MIT OR Apache-2.0) AND GPL-3.0", "GPL-3.0 WITH Classpath-exception-2.0", "MIT OR", "(MIT", "MIT Apache-2.0"] {
            assert!(!accepts(not_met, &ours), "{not_met}");
        }
    }

    #[test]
    fn a_licence_that_asks_for_more_is_accepted_only_for_the_component_looked_at() {
        assert!(is_reviewed("option-ext", "MPL-2.0"));
        assert!(!is_reviewed("another", "MPL-2.0"));
        assert!(!is_reviewed("another", "GPL-3.0-or-later"));
        assert!(!is_reviewed("another", ""));
    }

    #[test]
    fn a_text_is_written_once_and_a_component_without_one_is_named() {
        let component = |name: &str, licence: &str, text: Option<&str>| Component {
            name: name.into(),
            version: "1.0.0".into(),
            licence: licence.into(),
            authors: vec!["Quelqu'un".into()],
            files: text.map(|text| ("LICENSE".to_string(), tidy(text))).into_iter().collect(),
        };
        let components = [component("a", "MIT", Some("Le même texte\r\n")), component("b", "MIT", Some("Le  même\ntexte")), component("c", "MIT", None)];
        let out = written(&components, "La police").unwrap();
        assert_eq!(out.matches("Le même texte").count(), 1);
        assert!(out.contains("a 1.0.0 (LICENSE)\nb 1.0.0 (LICENSE)\n"));
        assert!(out.contains("- c 1.0.0 — MIT — Quelqu'un\n"));
        assert!(out.contains("La police") && out.contains("Permission is hereby granted"));
        // Terms nobody has looked at, or no text to stand in for a missing file: nothing is written.
        assert!(written(&[component("d", "GPL-3.0", Some("x"))], "").unwrap_err().contains("d 1.0.0 (GPL-3.0)"));
        assert!(written(&[component("e", "Zlib", None)], "").is_err());
    }

    /// Fails when a dependency was added, removed or updated: write the text again
    /// (`cargo run -p motodesk-release -- licences desktop-gpui/THIRD-PARTY-LICENSES.txt`),
    /// and read what changed in it.
    #[test]
    fn the_text_the_application_carries_is_that_of_the_locked_dependencies() {
        let current = notices(&workspace()).unwrap();
        let kept = std::fs::read_to_string(workspace().join("desktop-gpui/THIRD-PARTY-LICENSES.txt")).unwrap_or_default();
        let kept = kept.replace("\r\n", "\n");
        if current != kept {
            let line = current.lines().zip(kept.lines()).position(|(a, b)| a != b).unwrap_or_else(|| current.lines().count().min(kept.lines().count()));
            panic!(
                "desktop-gpui/THIRD-PARTY-LICENSES.txt is out of date from line {}: expected {:?}, found {:?}.\n\
                 Run: cargo run -p motodesk-release -- licences desktop-gpui/THIRD-PARTY-LICENSES.txt",
                line + 1,
                current.lines().nth(line),
                kept.lines().nth(line)
            );
        }
    }
}
