//! Resolve a saved sound by name, never as a path. Search the same three
//! directories as the original macOS picker, preferring the user's copy.
use coderim_presentation::valid_chime_name;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

const EXTENSIONS: [&str; 5] = ["aiff", "aif", "m4a", "wav", "caf"];

fn choices(home: Option<&Path>) -> BTreeMap<String, PathBuf> {
    let mut result = BTreeMap::new();
    let directories = home
        .into_iter()
        .map(|p| p.join("Library/Sounds"))
        .chain(["/Library/Sounds", "/System/Library/Sounds"].map(PathBuf::from));
    for directory in directories {
        let Ok(entries) = fs::read_dir(directory) else {
            continue;
        };
        let mut sounds = Vec::new();
        for item in entries.flatten() {
            let path = item.path();
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let Some(ext) = path.extension().and_then(|s| s.to_str()) else {
                continue;
            };
            let Some(rank) = EXTENSIONS.iter().position(|x| ext.eq_ignore_ascii_case(x)) else {
                continue;
            };
            if valid_chime_name(stem) && item.file_type().is_ok_and(|t| t.is_file()) {
                sounds.push((rank, stem.to_owned(), path));
            }
        }
        sounds.sort();
        for (_, name, path) in sounds {
            result.entry(name).or_insert(path);
        }
    }
    result
}

pub fn names(home: &Path) -> Vec<String> {
    let mut names: Vec<_> = choices(Some(home)).into_keys().collect();
    names.sort_by_cached_key(|s| s.to_lowercase());
    names
}

pub fn next(home: &Path, previous: &str) -> Option<String> {
    let names = names(home);
    let next = names
        .iter()
        .position(|n| n == previous)
        .map_or(0, |i| i + 1);
    names.get(next).or_else(|| names.first()).cloned()
}

pub(crate) fn path(name: &str) -> Option<PathBuf> {
    valid_chime_name(name)
        .then(|| choices(std::env::home_dir().as_deref()).remove(name))
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sound_names_are_leaves_and_not_paths() {
        for invalid in [
            "", "   ", ".", "..", "../Glass", r"..\Funk", ".hidden", "a:b", "a\nb",
        ] {
            assert!(!valid_chime_name(invalid));
            assert!(path(invalid).is_none());
        }
        for valid in ["Funk", "Glass", "짧은 소리", "A.1"] {
            assert!(valid_chime_name(valid));
        }
    }
}
