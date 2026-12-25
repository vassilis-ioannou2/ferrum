//! Reading games from files that are dropped onto the window or named on the
//! command line, which is also what happens when somebody double-clicks one.

use std::fs;
use std::path::Path;

/// Larger files are certainly not something to load into a move list.
const MAX_FILE_SIZE: u64 = 64 * 1024 * 1024;

/// Reads a text file of any common encoding, or explains why it cannot be read.
pub fn read(path: &Path) -> Result<String, String> {
    let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy();
    match fs::metadata(path) {
        Ok(meta) if meta.len() > MAX_FILE_SIZE => {
            return Err(format!("{name} is too large to open."));
        }
        Ok(meta) if meta.is_dir() => {
            return Err(format!("{name} is a folder, not a game file."));
        }
        _ => {}
    }
    fs::read(path).map(decode).map_err(|error| format!("Could not open {name}: {error}"))
}

/// Old PGN collections are often Latin-1 rather than UTF-8.
fn decode(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes)
        .unwrap_or_else(|error| error.into_bytes().into_iter().map(char::from).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latin1_files_are_readable() {
        assert_eq!(decode(b"Andr\xE9".to_vec()), "André");
        assert_eq!(decode("André".into()), "André");
    }

    #[test]
    fn missing_files_and_folders_are_reported() {
        assert!(read(Path::new("/does/not/exist.pgn")).unwrap_err().contains("exist.pgn"));
        assert!(read(&std::env::temp_dir()).unwrap_err().contains("folder"));
    }
}
