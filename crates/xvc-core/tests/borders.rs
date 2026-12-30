//! What the two shared crates may know. Nothing else would notice when one of these is crossed.

use std::fs;
use std::path::{Path, PathBuf};

/// The name of every file of a crate, and what is in its sources and its manifest, in small letters.
fn files(name: &str) -> Vec<(PathBuf, String)> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let (mut folders, mut found) = (vec![crates.join(name)], Vec::new());
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                if !path.ends_with("tests") {
                    folders.push(path);
                }
                continue;
            }
            let mut text = path.strip_prefix(crates).unwrap().display().to_string();
            if path.extension().is_some_and(|ending| ending == "rs" || ending == "toml") {
                text = format!("{text}\n{}", fs::read_to_string(&path).unwrap());
            }
            found.push((path, text.to_lowercase()));
        }
    }
    assert!(found.len() > 4, "otherwise this finds nothing, whatever is there");
    found
}

/// What is in here serves every program alike. What only one of them needs stays in that one.
#[test]
fn neither_crate_names_a_program_or_its_subject() {
    let strange =
        ["lemma", "lean", "latex", "tex", "typst", "pdf", "terminal", "pty", "git", "commit", "branch", "trust"];
    // The typeface has the name of the program that it was drawn for, and Cargo has this word for where Floem is.
    let known = ["exposition sans", "expositionsans", "exposition-sans", "{ git = "];
    for (path, text) in files("xvc-core").into_iter().chain(files("xvc-base")) {
        let text = known.iter().fold(text, |text, known| text.replace(known, ""));
        let mut words = text.split(|letter: char| !letter.is_alphanumeric());
        // In xvc-base, what Windows calls things of its Recycle Bin has that word.
        let is_strange = |word: &str| strange.contains(&word) || word == "shell" && text.starts_with("xvc-core");
        let found = words.find(|word| is_strange(word));
        assert_eq!(found, None, "{}", path.display());
        assert!(!text.contains("exposition") && !text.contains("xvibecode"), "{}", path.display());
    }
}

#[test]
fn files_and_processes_need_no_window() {
    let (_, manifest) = files("xvc-base").into_iter().find(|(path, _)| path.ends_with("xvc-base/Cargo.toml")).unwrap();
    assert!(manifest.contains("[dependencies]") && !manifest.contains("floem") && !manifest.contains("xvc-core"));
}
