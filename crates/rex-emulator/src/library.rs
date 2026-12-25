//! Finds and loads the games in a folder and its subfolders.

use std::env;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

/// Larger than any cartridge. Prevents loading huge files by mistake.
const MAX_SIZE: u64 = 64 << 20;

pub struct Game {
    pub name: String,
    pub path: PathBuf,
}

/// Lists games sorted by name. `dir` can also be a single game. Symbolic links are not
/// followed, because they can form loops.
pub fn find(dir: &Path, extensions: &[&str]) -> Result<Vec<Game>, String> {
    if dir.is_file() {
        let name = dir.file_stem().unwrap_or_default();
        return Ok(vec![Game {
            name: name.to_string_lossy().into_owned(),
            path: dir.to_owned(),
        }]);
    }
    let mut games = Vec::new();
    let mut dirs = vec![dir.to_owned()];
    let mut first = true;
    while let Some(dir) = dirs.pop() {
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if first => return Err(format!("{}: {e}", dir.display())),
            Err(_) => continue,
        };
        first = false;
        for entry in entries.flatten() {
            let path = entry.path();
            let hidden = entry.file_name().to_string_lossy().starts_with('.');
            match entry.file_type() {
                Ok(t) if t.is_dir() && !hidden => dirs.push(path),
                Ok(t)
                    if t.is_file() && !hidden && (is(&path, extensions) || is(&path, &["zip"])) =>
                {
                    let name = path.file_stem().unwrap_or_default();
                    games.push(Game {
                        name: name.to_string_lossy().into_owned(),
                        path,
                    });
                }
                _ => {}
            }
        }
    }
    games.sort_by_cached_key(|g| g.name.to_lowercase());
    Ok(games)
}

fn is(path: &Path, extensions: &[&str]) -> bool {
    path.extension()
        .and_then(OsStr::to_str)
        .is_some_and(|e| extensions.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// Reads a game, unpacking it first if it is zipped.
pub fn load(path: &Path, extensions: &[&str]) -> Result<Vec<u8>, String> {
    let text = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    let file = File::open(path).map_err(|e| text(&e))?;
    let mut bytes = Vec::new();
    if !is(path, &["zip"]) {
        file.take(MAX_SIZE)
            .read_to_end(&mut bytes)
            .map_err(|e| text(&e))?;
        return Ok(bytes);
    }
    let mut zip = zip::ZipArchive::new(file).map_err(|e| text(&e))?;
    let is_game = |i: &usize| {
        let name = zip
            .name_for_index(*i)
            .map(|n| n.is_ok_and(|n| is(Path::new(&*n), extensions)));
        name.unwrap_or(false)
    };
    let index = (0..zip.len()).find(is_game).ok_or_else(|| {
        text(&format!(
            "the archive contains no .{} file",
            extensions.join(" or .")
        ))
    })?;
    zip.by_index(index)
        .map_err(|e| text(&e))?
        .take(MAX_SIZE)
        .read_to_end(&mut bytes)
        .map_err(|e| text(&e))?;
    Ok(bytes)
}

pub use rex_block::files::expand as home;

/// The location of a game's battery save.
pub fn save_file(folder: &str, game: &str) -> PathBuf {
    file(folder, game, "saves", "sav")
}

/// The location of a game's saved state.
pub fn state_file(folder: &str, game: &str) -> PathBuf {
    file(folder, game, "states", "state")
}

fn file(folder: &str, game: &str, kind: &str, extension: &str) -> PathBuf {
    let dir = env::var_os("REX_EMULATOR_SAVES").map_or_else(
        || home(&format!("~/.local/share/{folder}/{kind}")),
        |d| PathBuf::from(d).join(folder),
    );
    dir.join(format!("{}.{extension}", game.replace('/', "-")))
}

/// Leaves the old file intact if writing fails.
pub fn save(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let part = path.with_extension("part");
    fs::write(&part, bytes)?;
    fs::rename(part, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_games_in_folders_below() {
        let dir = env::temp_dir().join(format!("rex-emulator-{}", std::process::id()));
        fs::create_dir_all(dir.join("a/b")).unwrap();
        for f in [
            "z.NES",
            "a/m.zip",
            "a/b/B side.nes",
            "a/notes.txt",
            "a/._m.zip",
        ] {
            fs::write(dir.join(f), b"x").unwrap();
        }
        let names: Vec<_> = find(&dir, &["nes"])
            .unwrap()
            .into_iter()
            .map(|g| g.name)
            .collect();
        assert_eq!(names, ["B side", "m", "z"]);
        assert_eq!(load(&dir.join("z.NES"), &["nes"]).unwrap(), b"x");
        assert!(load(&dir.join("a/m.zip"), &["nes"]).is_err());
        assert!(find(&dir.join("none"), &["nes"]).is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}
