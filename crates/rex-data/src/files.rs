//! Finds the data files in a folder.

use std::fs;
use std::path::{Path, PathBuf};

const EXTENSIONS: [&str; 7] = ["parquet", "csv", "tsv", "json", "jsonl", "ndjson", "duckdb"];
/// Folders with many files that are never the user's data.
const SKIP: [&str; 3] = ["node_modules", "target", "__pycache__"];
const MOST: usize = 20_000;

/// Whether DuckDB can open this file directly. Text files may be compressed.
fn is_data(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let name = name.to_lowercase();
    let plain = name.strip_suffix(".gz").or(name.strip_suffix(".zst"));
    let name = plain.unwrap_or(&name);
    name.rsplit_once('.')
        .is_some_and(|(stem, end)| !stem.is_empty() && EXTENSIONS.contains(&end))
}

pub fn is_database(path: &str) -> bool {
    path.to_lowercase().ends_with(".duckdb")
}

/// Lists the data files in a folder and its subfolders, as paths relative to the folder.
/// Symbolic links are not followed, because they can form loops.
pub fn find(dir: &Path) -> Result<Vec<String>, String> {
    let mut found = Vec::new();
    let mut dirs = vec![dir.to_owned()];
    while let Some(next) = dirs.pop() {
        let entries = match fs::read_dir(&next) {
            Ok(entries) => entries,
            Err(e) if next == dir => return Err(format!("{}: {e}", dir.display())),
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            let (path, name) = (entry.path(), entry.file_name());
            let name = name.to_string_lossy();
            match entry.file_type() {
                _ if name.starts_with('.') => {}
                Ok(t) if t.is_dir() && !SKIP.contains(&&*name) => dirs.push(path),
                Ok(t) if t.is_file() && is_data(&path) => {
                    let short = path.strip_prefix(dir).unwrap_or(&path);
                    found.push(short.to_string_lossy().into_owned());
                }
                _ => {}
            }
        }
        if found.len() >= MOST {
            break;
        }
    }
    found.sort_by_cached_key(|n| n.to_lowercase());
    Ok(found)
}

/// Replaces a leading `~` with the home folder.
pub fn expand(path: &str) -> PathBuf {
    match path.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => {
            let home = std::env::var_os("HOME").unwrap_or_default();
            PathBuf::from(home).join(rest.trim_start_matches('/'))
        }
        _ => path.into(),
    }
}

/// Writes the home folder as `~`, to save room.
pub fn shorten(path: &str) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    match path.strip_prefix(&home) {
        Some(rest) if !home.is_empty() && rest.starts_with('/') => format!("~{rest}"),
        _ => path.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_the_home_folder_as_a_tilde() {
        let full = expand("~/data/a.csv");
        assert!(!full.starts_with("~"));
        assert_eq!(shorten(&full.to_string_lossy()), "~/data/a.csv");
        assert_eq!(shorten("/elsewhere"), "/elsewhere");
        assert_eq!(expand("~other"), PathBuf::from("~other"));
    }

    #[test]
    fn knows_data_files() {
        for name in ["a.parquet", "B.CSV", "c.json.gz", "d.tsv.zst", "e.duckdb"] {
            assert!(is_data(Path::new(name)), "{name}");
        }
        for name in ["a.txt", "csv", ".csv", "a.gz", "a.parquet.bak"] {
            assert!(!is_data(Path::new(name)), "{name}");
        }
    }
}
