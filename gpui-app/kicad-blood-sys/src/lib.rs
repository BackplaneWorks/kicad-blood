//! Generated dynamic bindings. Keep the loaded library alive as long as any
//! document handle exists. No search relative to a design's working directory.
#![allow(non_camel_case_types, non_snake_case, non_upper_case_globals)]

include!(concat!(env!("OUT_DIR"), "/bindings.rs"));

use std::{
    path::{Path, PathBuf},
    sync::RwLock,
};

static INSTALLED: RwLock<Option<PathBuf>> = RwLock::new(None);

/// Name the folder that holds the installed library, for a program whose Blood
/// runtime is neither beside it nor in the environment. It may be called again,
/// for a runtime installed while the program runs; a library already loaded
/// stays. The caller answers for the folder: its library must match this crate.
pub fn use_installed(dir: PathBuf) -> Result<(), String> {
    if !dir.is_absolute() || !dir.join(libloading::library_filename("kicad_blood")).is_file() {
        return Err(format!("No Blood library in {}", dir.display()));
    }
    *INSTALLED.write().unwrap_or_else(|e| e.into_inner()) = Some(dir);
    Ok(())
}

/// Where the runtime's library, programs and share/kicad may be, best first:
/// the environment's, beside this program, then the installed one. Never the
/// user's PATH or a design's folder.
pub fn runtime_dirs() -> Vec<PathBuf> {
    let absolute = |name| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|path: &PathBuf| path.is_absolute())
    };
    dirs(
        absolute("BACKPLANE_KICAD_BLOOD").as_deref(),
        absolute("KICAD_BLOOD_LIB").as_deref(),
        std::env::current_exe().ok().as_deref(),
        INSTALLED.read().unwrap_or_else(|e| e.into_inner()).as_deref(),
    )
}

fn dirs(
    root: Option<&Path>,
    lib: Option<&Path>,
    exe: Option<&Path>,
    installed: Option<&Path>,
) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(root) = root {
        dirs.extend(["build", "bin", "lib", ""].map(|dir| root.join(dir)));
    }
    dirs.extend(lib.and_then(Path::parent).map(Path::to_owned));
    if let Some(dir) = exe.and_then(Path::parent) {
        dirs.extend([dir.join("kicad-blood"), dir.to_owned()]);
    }
    dirs.extend(installed.map(Path::to_owned));
    dirs
}

/// One of the runtime's programs, such as `blood-kicad-cli`.
pub fn program(name: &str) -> Option<PathBuf> {
    let name = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    runtime_dirs()
        .into_iter()
        .map(|dir| dir.join(&name))
        .find(|path| path.is_file())
}

/// KICAD_BLOOD_LIB overrides both packaged and development locations.
fn library_path() -> Result<PathBuf, String> {
    if let Some(path) = std::env::var_os("KICAD_BLOOD_LIB") {
        return std::fs::canonicalize(&path).map_err(|e| format!("KICAD_BLOOD_LIB {path:?}: {e}"));
    }
    let name = libloading::library_filename("kicad_blood");
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let adjacent = exe.with_file_name(&name);
    if let Some(path) = runtime_dirs()
        .into_iter()
        .map(|dir| dir.join(&name))
        .find(|path| path.is_file())
    {
        return Ok(path);
    }
    // A release run from this checkout also uses scripts/build-ffi.sh.
    // Installed binaries use the adjacent library or an explicit override.
    if exe.starts_with(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap(),
    ) || cfg!(debug_assertions)
    {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for dir in ["build", "ffi", "."] {
            let candidate = root.join(dir).join(&name);
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
    }
    Err(format!(
        "Missing {}. Set KICAD_BLOOD_LIB to the Blood shared library.",
        adjacent.display()
    ))
}

/// # Safety
/// The installed library (including any environment override) must be trusted
/// and implement the C ABI from the header used to build this crate.
pub unsafe fn load() -> Result<Blood, String> {
    let path = library_path()?;
    unsafe { open(&path).and_then(|lib| Blood::from_library(lib)) }
        .map_err(|e| format!("Loading {}: {e}", path.display()))
}

#[cfg(not(windows))]
unsafe fn open(path: &Path) -> Result<libloading::Library, libloading::Error> {
    unsafe { libloading::Library::new(path) }
}

/// The package keeps the C runtime beside the library, where Windows looks only
/// when asked to: by default it searches the program's folder.
#[cfg(windows)]
unsafe fn open(path: &Path) -> Result<libloading::Library, libloading::Error> {
    use libloading::os::windows::{
        LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, Library,
    };
    let flags = LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS;
    // These flags need a full path with backslashes.
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    unsafe { Library::load_with_flags(path, flags) }.map(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn environment_then_beside_then_installed() {
        let got = dirs(
            Some(Path::new("/dev/blood")),
            Some(Path::new("/lib/libkicad_blood.so")),
            Some(Path::new("/app/editor")),
            Some(Path::new("/kicad/1/bin")),
        );
        let want = [
            "/dev/blood/build", "/dev/blood/bin", "/dev/blood/lib", "/dev/blood/", "/lib",
            "/app/kicad-blood", "/app", "/kicad/1/bin",
        ];
        assert_eq!(got, want.map(PathBuf::from));
        assert!(dirs(None, None, None, None).is_empty());
    }

    #[test]
    fn an_installed_folder_needs_its_library() {
        let dir = std::env::temp_dir().join(format!("blood-installed-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(use_installed(dir.clone()).is_err());
        assert!(use_installed("relative".into()).is_err());
        let file = dir.join(libloading::library_filename("kicad_blood"));
        std::fs::write(&file, []).unwrap();
        use_installed(dir.clone()).unwrap();
        assert_eq!(runtime_dirs().last(), Some(&dir));
        // named, but no library: an error with its path, never a crash
        if std::env::var_os("KICAD_BLOOD_LIB").is_none() && std::env::var_os("BACKPLANE_KICAD_BLOOD").is_none() {
            assert!(unsafe { load() }.err().unwrap().contains(file.to_str().unwrap()));
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
