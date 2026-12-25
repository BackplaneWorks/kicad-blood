//! Generated dynamic bindings. Keep the loaded library alive as long as any
//! document handle exists. No search relative to a design's working directory.
#![allow(non_camel_case_types, non_snake_case, non_upper_case_globals)]

include!(concat!(env!("OUT_DIR"), "/bindings.rs"));

use std::path::PathBuf;

/// KICAD_BLOOD_LIB overrides both packaged and development locations.
fn library_path() -> Result<PathBuf, String> {
    if let Some(path) = std::env::var_os("KICAD_BLOOD_LIB") {
        return std::fs::canonicalize(&path).map_err(|e| format!("KICAD_BLOOD_LIB {path:?}: {e}"));
    }
    let name = libloading::library_filename("kicad_blood");
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let adjacent = exe.with_file_name(&name);
    // A program that embeds the editor names its runtime folder, or has it
    // beside itself. Never the user's PATH.
    if let Some(root) = std::env::var_os("BACKPLANE_KICAD_BLOOD")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
    {
        for dir in ["build", "bin", "lib", ""] {
            let candidate = root.join(dir).join(&name);
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
    }
    let packaged = exe.with_file_name("kicad-blood").join(&name);
    if packaged.is_file() {
        return Ok(packaged);
    }
    if adjacent.is_file() {
        return Ok(adjacent);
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
    unsafe { Blood::new(&path) }.map_err(|e| format!("Loading {}: {e}", path.display()))
}
