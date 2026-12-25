//! IDF consists of a board and its companion library. Stage the pair together
//! because the CLI can fail after writing just the board.
use std::{fs, io, path::Path, sync::Mutex};

pub(super) fn export(
    out: &Path,
    run: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<(), String> {
    let dir = tempfile::Builder::new()
        .prefix(".kb-idf-")
        .tempdir_in(out.parent().unwrap_or(Path::new(".")))
        .map_err(|e| format!("Cannot stage IDF export: {e}"))?;
    let board = dir
        .path()
        .join(out.file_name().ok_or("Missing IDF filename")?);
    run(&board)?;
    let library = board.with_extension("emp");
    for file in [&board, &library] {
        if !file
            .symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.len() > 0)
        {
            return Err(format!(
                "IDF export missing or empty: {}",
                file.file_name().unwrap().to_string_lossy()
            ));
        }
    }
    // Serialize just the two renames and recovery across editor panes.
    static PUBLISH: Mutex<()> = Mutex::new(());
    let _lock = PUBLISH.lock().unwrap_or_else(|e| e.into_inner());
    let companion = out.with_extension("emp");
    for dest in [out, &companion] {
        match dest.symlink_metadata() {
            Ok(m) if m.is_file() => {}
            Ok(_) => return Err(format!("Not a regular file: {}", dest.display())),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("{}: {e}", dest.display())),
        }
    }
    publish(dir, &board, out)
}

fn publish(dir: tempfile::TempDir, board: &Path, out: &Path) -> Result<(), String> {
    let backup = dir.path().join("previous");
    let existed = match fs::copy(out, &backup) {
        Ok(_) => true,
        Err(e) if e.kind() == io::ErrorKind::NotFound => false,
        Err(e) => return Err(format!("Cannot back up {}: {e}", out.display())),
    };
    fs::rename(board, out).map_err(|e| format!("{}: {e}", out.display()))?;
    let companion = out.with_extension("emp");
    if let Err(e) = fs::rename(board.with_extension("emp"), &companion) {
        let restore = if existed {
            fs::rename(&backup, out)
        } else {
            fs::remove_file(out)
        };
        if let Err(why) = restore {
            let recovery = dir.keep();
            return Err(format!(
                "{}: {e}. Could not restore {}: {why}. Recovery files in {}",
                companion.display(),
                out.display(),
                recovery.display()
            ));
        }
        return Err(format!("{}: {e}", companion.display()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn require_both_idf_outputs_before_replacing_either() {
        let tmp = tempfile::tempdir().unwrap();
        let board = tmp.path().join("board.rev2.emn");
        let library = board.with_extension("emp");
        fs::write(&board, "old board").unwrap();
        fs::write(&library, "old library").unwrap();
        for emp in [None, Some("")] {
            assert!(
                export(&board, |file| {
                    assert_eq!(file.file_name(), board.file_name());
                    fs::write(file, "new board").unwrap();
                    if let Some(bytes) = emp {
                        fs::write(file.with_extension("emp"), bytes).unwrap();
                    }
                    Ok(())
                })
                .is_err()
            );
            assert_eq!(fs::read(&board).unwrap(), b"old board");
            assert_eq!(fs::read(&library).unwrap(), b"old library");
        }
        let both = |file: &Path| {
            fs::write(file, "new board").unwrap();
            fs::write(file.with_extension("emp"), "new library").unwrap();
            Ok(())
        };
        fs::remove_file(&library).unwrap();
        fs::create_dir(&library).unwrap();
        assert!(export(&board, both).is_err());
        assert_eq!(fs::read(&board).unwrap(), b"old board");
        fs::remove_dir(&library).unwrap();
        export(&board, both).unwrap();
        assert_eq!(fs::read(&board).unwrap(), b"new board");
        assert_eq!(fs::read(&library).unwrap(), b"new library");
    }

    #[test]
    fn second_rename_failure_restores_or_removes_board() {
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path().join("board.emn");
        for old in [None, Some("previous board")] {
            if let Some(bytes) = old {
                fs::write(&out, bytes).unwrap();
            }
            let dir = tempfile::tempdir_in(tmp.path()).unwrap();
            let staged = dir.path().join("board.emn");
            fs::write(&staged, "new board").unwrap();
            // Simulate losing the staged companion after validation.
            assert!(
                publish(dir, &staged, &out)
                    .unwrap_err()
                    .contains("board.emp")
            );
            assert_eq!(fs::read_to_string(&out).ok().as_deref(), old);
        }
    }
}
