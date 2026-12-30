//! What the two shared crates may know. Nothing else would notice when one of these is crossed.

use std::fs;
use std::path::{Path, PathBuf};

/// Every source and manifest of a crate, in small letters.
fn files(name: &str) -> Vec<(PathBuf, String)> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let (mut folders, mut found) = (vec![crates.join(name)], Vec::new());
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() && !path.ends_with("tests") {
                folders.push(path);
            } else if path.extension().is_some_and(|ending| ending == "rs" || ending == "toml") {
                let text = fs::read_to_string(&path).unwrap().to_lowercase();
                found.push((path, text));
            }
        }
    }
    assert!(found.len() > 4, "otherwise this finds nothing, whatever is there");
    found
}

/// What is in here serves every program alike. What only one of them needs stays in that one.
#[test]
fn neither_crate_names_a_program_or_its_subject() {
    let strange = ["xvibecode", "lemma", "lean", "latex", "typst", "terminal", "pty", "git", "trust"];
    for (path, text) in files("xvc-core").into_iter().chain(files("xvc-base")) {
        // The typeface has the name of the program that it was drawn for, and Cargo has this word for where Floem is.
        let text =
            ["exposition sans", "expositionsans", "{ git = "].iter().fold(text, |text, known| text.replace(known, ""));
        let mut words = text.split(|letter: char| !letter.is_alphanumeric());
        let found = words.find(|word| strange.contains(word));
        assert_eq!(found, None, "{}", path.display());
        assert!(!text.contains("exposition"), "{}", path.display());
    }
}

#[test]
fn files_and_processes_need_no_window() {
    let (_, manifest) = files("xvc-base").into_iter().find(|(path, _)| path.ends_with("xvc-base/Cargo.toml")).unwrap();
    assert!(manifest.contains("[dependencies]") && !manifest.contains("floem") && !manifest.contains("xvc-core"));
}
