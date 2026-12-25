//! Which Vulkan drivers a start loads. The loader opens every driver installed, a software renderer with all of LLVM and
//! drivers of cards that are not there, while the window waits. Those are left out here. All drivers of the cards that
//! are there stay, and so does any driver this list does not know, so the card that draws is the one it was.

use std::{ffi::OsString, path::PathBuf};

/// Set for a start that is to load every driver.
const ALL: &str = "KICAD_BLOOD_ALL_GPUS";

/// Set by somebody who has chosen the drivers, or for the second try.
const CHOSEN: [&str; 6] =
    ["VK_DRIVER_FILES", "VK_ICD_FILENAMES", "VK_ADD_DRIVER_FILES", "VK_LOADER_DRIVERS_SELECT", "VK_LOADER_DRIVERS_DISABLE", ALL];

/// Manifest names, and the kernel drivers of the cards they are for: none for one that needs no card.
const KNOWN: [(&str, &[&str]); 9] = [
    ("nvidia_", &["nvidia"]),
    ("nouveau_", &["nouveau"]),
    ("radeon_", &["amdgpu", "radeon"]),
    ("intel_", &["i915", "xe"]),
    ("asahi_", &["asahi"]),
    ("virtio_", &["virtio_gpu", "virtio-pci"]),
    ("gfxstream_", &["virtio_gpu", "virtio-pci"]),
    ("lvp_", &[]),
    ("dzn_", &["dxgkrnl"]),
];

/// The manifests to load for cards with these kernel drivers, or `None` to leave the choice to the loader.
fn choose(manifests: &[PathBuf], cards: &[String]) -> Option<Vec<PathBuf>> {
    let mut found = false;
    let kept: Vec<_> = manifests
        .iter()
        .filter(|path| {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let Some((_, drivers)) = KNOWN.iter().find(|(start, _)| name.starts_with(start)) else { return true };
            let there = drivers.iter().any(|d| cards.iter().any(|c| c == d));
            found |= there;
            there
        })
        .cloned()
        .collect();
    // Every card needs a driver of its own among them, or the loader may know better.
    let all = cards.iter().all(|card| {
        kept.iter().any(|path| {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            KNOWN.iter().any(|(start, drivers)| name.starts_with(start) && drivers.contains(&card.as_str()))
        })
    });
    (found && all && kept.len() < manifests.len()).then_some(kept)
}

/// The folders the Vulkan loader looks for manifests in, in its order.
fn folders(var: impl Fn(&str) -> Option<OsString>) -> Vec<PathBuf> {
    let set = |name: &str| var(name).filter(|v| !v.is_empty());
    let home = |name: &str, or: &str| set(name).map(PathBuf::from).or_else(|| Some(PathBuf::from(set("HOME")?).join(or)));
    let list = |name: &str, or: &str| std::env::split_paths(&set(name).unwrap_or_else(|| or.into())).collect::<Vec<_>>();
    let mut out: Vec<PathBuf> = vec![];
    out.extend(home("XDG_CONFIG_HOME", ".config"));
    out.extend(list("XDG_CONFIG_DIRS", "/etc/xdg"));
    out.push("/etc".into());
    out.extend(home("XDG_DATA_HOME", ".local/share"));
    out.extend(list("XDG_DATA_DIRS", "/usr/local/share:/usr/share"));
    let mut seen = std::collections::HashSet::new();
    out.retain(|p| seen.insert(p.clone()));
    out.into_iter().map(|p| p.join("vulkan/icd.d")).collect()
}

fn manifests() -> Vec<PathBuf> {
    let mut out = vec![];
    for folder in folders(|name| std::env::var_os(name)) {
        let mut here: Vec<_> = std::fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "json"))
            .collect();
        here.sort();
        out.extend(here);
    }
    out
}

/// The kernel drivers of the cards in this machine.
fn cards() -> Vec<String> {
    let mut out: Vec<_> = std::fs::read_dir("/sys/class/drm")
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().strip_prefix("card").is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit())))
        .filter_map(|e| Some(std::fs::read_link(e.path().join("device/driver")).ok()?.file_name()?.to_string_lossy().into_owned()))
        .collect();
    out.sort();
    out.dedup();
    out
}

/// Leaves out the drivers of cards that are not there. Call it first thing in `main`.
///
/// # Safety
/// No other thread may run yet, as this sets an environment variable.
pub unsafe fn narrow() {
    if CHOSEN.iter().any(|name| std::env::var_os(name).is_some()) {
        return;
    }
    if let Some(kept) = choose(&manifests(), &cards())
        && let Ok(list) = std::env::join_paths(kept)
    {
        // SAFETY: the caller's.
        unsafe { std::env::set_var("VK_DRIVER_FILES", list) };
        gpui::on_gpu_init_failure(start_again);
    }
}

/// Without a usable card among the chosen drivers, become a new start that loads them all. Clearing the variable here
/// instead would race with other threads that read the environment.
fn start_again() {
    use std::os::unix::process::CommandExt;
    let Ok(app) = std::env::current_exe() else { return };
    eprintln!("No graphics card could be opened with VK_DRIVER_FILES={:?}, starting again with all drivers", std::env::var_os("VK_DRIVER_FILES").unwrap_or_default());
    let error = std::process::Command::new(app).args(std::env::args_os().skip(1)).env_remove("VK_DRIVER_FILES").env(ALL, "1").exec();
    eprintln!("Could not start again: {error}");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(kept: Option<Vec<PathBuf>>) -> Option<Vec<String>> {
        Some(kept?.iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect())
    }

    #[test]
    fn only_drivers_of_absent_cards_are_left_out() {
        let all: Vec<PathBuf> = ["asahi", "gfxstream_vk", "intel_hasvk", "intel", "lvp", "nouveau", "nvidia", "radeon", "virtio"]
            .iter()
            .map(|n| format!("/usr/share/vulkan/icd.d/{n}_icd.json").into())
            .collect();
        let with = |cards: &[&str], files: &[PathBuf]| names(choose(files, &cards.iter().map(|c| c.to_string()).collect::<Vec<_>>()));
        // Both cards of a machine keep theirs, so the same one draws.
        assert_eq!(with(&["amdgpu", "nvidia"], &all).unwrap(), ["nvidia_icd.json", "radeon_icd.json"]);
        assert_eq!(with(&["i915"], &all).unwrap(), ["intel_hasvk_icd.json", "intel_icd.json"]);
        // A driver nobody here knows may be the one in use.
        let mut more = all.clone();
        more.push("/etc/vulkan/icd.d/amd_icd64.json".into());
        assert_eq!(with(&["amdgpu"], &more).unwrap(), ["radeon_icd.json", "amd_icd64.json"]);
        // No card, an unknown one, one without its driver, or nothing to leave out: the loader decides.
        assert_eq!(with(&[], &all), None);
        assert_eq!(with(&["simple-framebuffer"], &all), None);
        assert_eq!(with(&["nvidia", "simple-framebuffer"], &all), None);
        assert_eq!(with(&["nvidia"], &all[..5]), None);
        assert_eq!(with(&["nvidia"], &all[6..7]), None);
    }

    #[test]
    fn folders_are_the_loaders() {
        let got = folders(|name| match name {
            "HOME" => Some("/h".into()),
            "XDG_DATA_DIRS" => Some("/usr/share:/opt/share:/usr/share".into()),
            _ => None,
        });
        let want = ["/h/.config", "/etc/xdg", "/etc", "/h/.local/share", "/usr/share", "/opt/share"];
        assert_eq!(got, want.map(|p| PathBuf::from(p).join("vulkan/icd.d")));
    }
}
