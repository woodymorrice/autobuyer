//! Saved pages in `tests/fixtures/` must not carry the API keys sites embed in them: the repo is
//! public, and GitHub flags them. Redact keys when saving a page.

use std::fs;
use std::path::{Path, PathBuf};

/// Google API keys start `AIza` and are 39 characters of letters, digits, `_` and `-`.
fn contains_google_api_key(text: &str) -> bool {
    text.match_indices("AIza").any(|(start, _)| {
        let key = &text[start..];
        key.len() >= 39
            && key[..39]
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    })
}

fn files_under(folder: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.extend(files_under(&path));
        } else {
            files.push(path);
        }
    }
    files
}

#[test]
fn fixtures_contain_no_google_api_keys() {
    let with_keys: Vec<PathBuf> = files_under(Path::new("tests/fixtures"))
        .into_iter()
        .filter(|path| contains_google_api_key(&fs::read_to_string(path).unwrap_or_default()))
        .collect();
    assert!(with_keys.is_empty(), "redact the API keys in {with_keys:?}");
}

#[test]
fn key_check_recognises_a_key() {
    // Built at run time so this file does not itself contain something shaped like a key.
    let fake_key = format!("AIza{}", "x".repeat(35));
    assert!(contains_google_api_key(&format!("js?key={fake_key}\"")));
    assert!(!contains_google_api_key(&fake_key[..38]));
    assert!(!contains_google_api_key("key=REDACTED_GOOGLE_API_KEY"));
}
