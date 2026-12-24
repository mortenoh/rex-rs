//! Finds the data files in a folder.

use std::path::Path;

pub use rex_block::files::{expand, shorten};

const EXTENSIONS: [&str; 7] = ["parquet", "csv", "tsv", "json", "jsonl", "ndjson", "duckdb"];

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

/// Lists the data files in a folder and its subfolders.
pub fn find(dir: &Path) -> Result<Vec<String>, String> {
    rex_block::files::find(dir, is_data)
}

#[cfg(test)]
mod tests {
    use super::*;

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
