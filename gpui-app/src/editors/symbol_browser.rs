//! Searchable KiCad Symbol Library Browser & Place Power quick-picker with live GPUI vector preview.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui::{
    App, Bounds, ContentMask, MouseButton, PathBuilder, Pixels, SharedString, Window, canvas, div,
    point, prelude::*, px, rgb,
};

use super::sexpr;
use crate::theme::Theme;
use crate::ui::icons::{Icon, icon};

/// Common power rails shown as one-click chips in Place Power mode.
pub const QUICK_POWER_RAILS: &[&str] = &[
    "GND",
    "GNDD",
    "GNDA",
    "+3V3",
    "+5V",
    "+12V",
    "+24V",
    "+1V8",
    "VBUS",
    "VCC",
    "VDD",
    "PWR_FLAG",
];

/// A discovered `.kicad_sym` library source (project-local or global KiCad install).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SymbolLibrarySource {
    pub nickname: String,
    pub path: PathBuf,
    pub is_project: bool,
}

/// Lightweight searchable index entry for a single symbol in a `.kicad_sym` library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SymbolSummary {
    pub lib_nickname: String,
    pub name: String,
    pub lib_id: String,
    pub reference: String,
    pub value: String,
    pub footprint: String,
    pub description: String,
    pub keywords: String,
    pub datasheet: String,
    /// Of all units, in the first body style.
    pub pin_count: usize,
    pub unit_count: u32,
    /// Patterns for the names of footprints that suit it, and footprints that it names.
    pub filters: Vec<String>,
    pub associated: Vec<String>,
    /// The symbol that this one is made from.
    extends: String,
    pub is_power: bool,
    pub source_file: PathBuf,
}

/// A pin ready for live vector preview rendering.
#[derive(Debug, Clone, PartialEq)]
pub struct PreviewPin {
    pub at: [f64; 2],
    pub end: [f64; 2],
    pub name: String,
    pub number: String,
    pub pin_type: String,
}

/// Extracted 2D vector geometry for rendering a symbol preview in mm (Y-down screen coords).
#[derive(Debug, Clone, PartialEq)]
pub struct SymbolPreviewGeometry {
    pub lines: Vec<([f64; 2], [f64; 2])>,
    pub rects: Vec<([f64; 2], [f64; 2])>,
    pub circles: Vec<([f64; 2], f64)>,
    pub pins: Vec<PreviewPin>,
    /// `[min_x, min_y, max_x, max_y]` in mm.
    pub bounds: [f64; 4],
}

impl Default for SymbolPreviewGeometry {
    fn default() -> Self {
        Self {
            lines: Vec::new(),
            rects: Vec::new(),
            circles: Vec::new(),
            pins: Vec::new(),
            bounds: [-5.0, -5.0, 5.0, 5.0],
        }
    }
}

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HostPlatform {
    Linux,
    MacOs,
    Windows,
}

impl HostPlatform {
    pub(crate) const fn current() -> Self {
        #[cfg(target_os = "macos")]
        {
            Self::MacOs
        }
        #[cfg(windows)]
        {
            Self::Windows
        }
        #[cfg(not(any(target_os = "macos", windows)))]
        {
            Self::Linux
        }
    }
}

/// Numeric-aware version sort key so `"10.99"` > `"10.0"` > `"9.0"`.
fn version_sort_key(path: &Path) -> (Vec<u32>, String) {
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let nums: Vec<u32> = name
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse::<u32>().ok())
        .collect();
    (nums, name)
}

fn push_unique_dir(out: &mut Vec<PathBuf>, dir: PathBuf) {
    if !dir.as_os_str().is_empty() && !out.contains(&dir) {
        out.push(dir);
    }
}

/// Collect `root/<ver>/<rel>` subdirectories sorted newest version first.
fn push_versioned_subdirs(out: &mut Vec<PathBuf>, root: &Path, rel: &str) {
    let Ok(rd) = std::fs::read_dir(root) else {
        return;
    };
    let mut versions: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    versions.sort_by(|a, b| version_sort_key(b).cmp(&version_sort_key(a)));
    for ver in versions {
        let candidate = if rel.is_empty() { ver } else { ver.join(rel) };
        if candidate.is_dir() {
            push_unique_dir(out, candidate);
        }
    }
}

/// The KiCads that Backplane installed, wherever its home is: the newest first across all of its folders, as
/// Backplane itself picks them, and those without a `kicad-cli`, which are not whole, at the end.
pub(crate) fn managed_runtimes(platform: HostPlatform, env_get: &dyn Fn(&str) -> Option<String>) -> Vec<PathBuf> {
    let var = |k: &str| env_get(k).filter(|s| !s.trim().is_empty()).map(PathBuf::from);
    let home = var("HOME").or_else(|| var("USERPROFILE"));
    let mut roots: Vec<PathBuf> = vec![];
    // Its usual home only counts when no other is named.
    roots.extend(var("BACKPLANE_HOME").or_else(|| Some(home.as_ref()?.join(".backplane-gpui-fresh/home"))).map(|h| h.join("kicad")));
    match platform {
        HostPlatform::Linux => roots.extend(var("XDG_DATA_HOME").or_else(|| Some(home?.join(".local/share"))).map(|d| d.join("backplane/kicad"))),
        HostPlatform::MacOs => roots.extend(home.map(|h| h.join("Library/Application Support/Backplane/kicad"))),
        HostPlatform::Windows => roots.extend(var("LOCALAPPDATA").map(|d| d.join("Backplane/kicad"))),
    }
    let mut found: Vec<PathBuf> = vec![];
    for dir in roots.iter().filter_map(|r| std::fs::read_dir(r).ok()).flat_map(|d| d.flatten()).map(|e| e.path()).filter(|p| p.is_dir() && !hidden(p)) {
        push_unique_dir(&mut found, dir);
    }
    found.sort_by_cached_key(|p| (runtime_cli(p).is_some(), version_sort_key(p)));
    found.reverse();
    found
}
/// One that is still being unpacked has a dot before its name.
fn hidden(path: &Path) -> bool {
    path.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.'))
}
fn runtime_cli(runtime: &Path) -> Option<PathBuf> {
    ["kicad-cli", "kicad-cli.exe"].map(|n| runtime.join("bin").join(n)).into_iter().find(|p| p.is_file())
}
/// The `kicad-cli` of the newest KiCad that Backplane installed.
pub(crate) fn managed_cli() -> Option<PathBuf> {
    managed_runtimes(HostPlatform::current(), &|k| std::env::var(k).ok()).iter().find_map(|r| runtime_cli(r))
}

/// Collect `root/<ver>/<file>` files sorted newest version first.
fn collect_versioned_files(root: &Path, file: &str) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut versions: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    versions.sort_by(|a, b| version_sort_key(b).cmp(&version_sort_key(a)));
    versions
        .into_iter()
        .map(|ver| ver.join(file))
        .filter(|p| p.is_file())
        .collect()
}

/// Global user `sym-lib-table` or `fp-lib-table` files for the given platform, newest version first.
pub(crate) fn global_lib_tables(
    file: &str,
    platform: HostPlatform,
    env_get: &dyn Fn(&str) -> Option<String>,
) -> Vec<PathBuf> {
    if let Some(root) = env_get("KICAD_CONFIG_HOME").filter(|v| !v.is_empty()) {
        return collect_versioned_files(Path::new(&root), file);
    }
    let mut tables = Vec::new();
    match platform {
        HostPlatform::Linux => {
            if let Some(xdg) = env_get("XDG_CONFIG_HOME").filter(|s| !s.trim().is_empty()) {
                tables.extend(collect_versioned_files(
                    &PathBuf::from(xdg).join("kicad"),
                    file,
                ));
            }
            if let Some(home) = env_get("HOME").filter(|s| !s.trim().is_empty()) {
                tables.extend(collect_versioned_files(
                    &PathBuf::from(home).join(".config/kicad"),
                    file,
                ));
            }
        }
        HostPlatform::MacOs => {
            if let Some(home) = env_get("HOME").filter(|s| !s.trim().is_empty()) {
                tables.extend(collect_versioned_files(
                    &PathBuf::from(home).join("Library/Preferences/kicad"),
                    file,
                ));
            }
        }
        HostPlatform::Windows => {
            if let Some(appdata) = env_get("APPDATA").filter(|s| !s.trim().is_empty()) {
                tables.extend(collect_versioned_files(
                    &PathBuf::from(appdata).join("kicad"),
                    file,
                ));
            } else if let Some(profile) = env_get("USERPROFILE").filter(|s| !s.trim().is_empty()) {
                tables.extend(collect_versioned_files(
                    &PathBuf::from(profile).join("AppData/Roaming/kicad"),
                    file,
                ));
            }
        }
    }
    tables
}

/// KiCad's own libraries, shared by symbol and footprint discovery.
/// Starts with explicit env overrides and the KiCad that runs the checks (`KICAD_CLI` / `BACKPLANE_KICAD_CLI`),
/// then bundled runtimes beside `current_exe()`, user/Backplane homes, and OS-standard installs.
pub(crate) fn library_folders(kind: &str) -> Vec<PathBuf> {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    library_folders_for(
        kind,
        HostPlatform::current(),
        &|k| std::env::var(k).ok(),
        exe_dir.as_deref(),
    )
}

pub(crate) fn library_folders_for(
    kind: &str,
    platform: HostPlatform,
    env_get: &dyn Fn(&str) -> Option<String>,
    exe_dir: Option<&Path>,
) -> Vec<PathBuf> {
    let name = format!("{}s", kind.to_ascii_lowercase());
    let share_rel = format!("share/kicad/{name}");
    let mut dirs: Vec<PathBuf> = Vec::new();

    // 1. Explicit KiCad library directory environment variables.
    for var in [
        format!("KICAD10_{kind}_DIR"),
        format!("KICAD9_{kind}_DIR"),
        format!("KICAD_{kind}_DIR"),
    ] {
        if let Some(v) = env_get(&var).filter(|s| !s.trim().is_empty()) {
            push_unique_dir(&mut dirs, PathBuf::from(v));
        }
    }

    // 2. The KiCad that runs the checks (`KICAD_CLI` / `BACKPLANE_KICAD_CLI`).
    for var in ["KICAD_CLI", "BACKPLANE_KICAD_CLI"] {
        if let Some(v) = env_get(var).filter(|s| !s.trim().is_empty()) {
            let p = PathBuf::from(v);
            if let Some(root) = p.parent().and_then(Path::parent) {
                // Linux/Windows: <prefix>/bin/kicad-cli -> <prefix>/share/kicad/<name>
                push_unique_dir(&mut dirs, root.join(&share_rel));
                // macOS app bundle: KiCad.app/Contents/MacOS/kicad-cli -> Contents/SharedSupport/<name>
                push_unique_dir(&mut dirs, root.join("SharedSupport").join(&name));
            }
        }
    }

    for var in ["BACKPLANE_KICAD_DIR", "KICAD_DATA_DIR"] {
        if let Some(v) = env_get(var).filter(|s| !s.trim().is_empty()) {
            let base = PathBuf::from(v);
            push_unique_dir(&mut dirs, base.join(&name));
            push_unique_dir(&mut dirs, base.join(&share_rel));
        }
    }

    // 3. Bundled KiCad runtime beside the current executable (desktop packages & macOS .app).
    if let Some(exe) = exe_dir {
        let mut bases = vec![exe.to_path_buf()];
        if let Some(parent) = exe.parent() {
            bases.push(parent.to_path_buf());
            if let Some(grand) = parent.parent() {
                bases.push(grand.to_path_buf());
            }
        }
        for base in bases {
            for rel in [
                share_rel.as_str(),
                &format!("kicad/share/kicad/{name}"),
                &format!("Resources/kicad/{name}"),
                &format!("Resources/share/kicad/{name}"),
                &format!("SharedSupport/{name}"),
            ] {
                let candidate = base.join(rel);
                if candidate.is_dir() {
                    push_unique_dir(&mut dirs, candidate);
                }
            }
            push_versioned_subdirs(&mut dirs, &base.join("kicad"), &share_rel);
        }
    }

    // 4. Backplane's own runtimes, then what is in the person's home.
    for runtime in managed_runtimes(platform, env_get) {
        let dir = runtime.join(&share_rel);
        if dir.is_dir() {
            push_unique_dir(&mut dirs, dir);
        }
    }
    let home = env_get("HOME")
        .or_else(|| env_get("USERPROFILE"))
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from);
    if let Some(ref home_path) = home {
        push_unique_dir(
            &mut dirs,
            home_path.join(format!("Documents/KiCad/kicad-{name}")),
        );
        push_versioned_subdirs(&mut dirs, &home_path.join("Documents/KiCad"), &name);
        match platform {
            HostPlatform::Linux => {}
            HostPlatform::MacOs => {
                push_unique_dir(
                    &mut dirs,
                    home_path.join(format!("Library/Application Support/kicad/{name}")),
                );
                push_unique_dir(
                    &mut dirs,
                    home_path.join(format!(
                        "Applications/KiCad/KiCad.app/Contents/SharedSupport/{name}"
                    )),
                );
                push_unique_dir(
                    &mut dirs,
                    home_path.join(format!(
                        "Applications/KiCad.app/Contents/SharedSupport/{name}"
                    )),
                );
            }
            HostPlatform::Windows => {}
        }
    }

    // 5. Platform-standard KiCad installation directories.
    match platform {
        HostPlatform::Linux => {
            push_unique_dir(&mut dirs, PathBuf::from("/usr/share/kicad").join(&name));
            push_unique_dir(&mut dirs, PathBuf::from("/usr/local/share/kicad").join(&name));
            push_unique_dir(&mut dirs, PathBuf::from("/app/share/kicad").join(&name));
        }
        HostPlatform::MacOs => {
            push_unique_dir(
                &mut dirs,
                PathBuf::from("/Applications/KiCad/KiCad.app/Contents/SharedSupport").join(&name),
            );
            push_unique_dir(
                &mut dirs,
                PathBuf::from("/Applications/KiCad.app/Contents/SharedSupport").join(&name),
            );
            push_unique_dir(
                &mut dirs,
                PathBuf::from("/Library/Application Support/kicad").join(&name),
            );
        }
        HostPlatform::Windows => {
            let mut roots: Vec<PathBuf> = Vec::new();
            for var in ["ProgramFiles", "PROGRAMFILES", "ProgramFiles(x86)"] {
                if let Some(v) = env_get(var).filter(|s| !s.trim().is_empty()) {
                    push_unique_dir(&mut roots, PathBuf::from(v).join("KiCad"));
                }
            }
            if let Some(local) = env_get("LOCALAPPDATA").filter(|s| !s.trim().is_empty()) {
                let local_path = PathBuf::from(local);
                push_unique_dir(&mut roots, local_path.join("Programs/KiCad"));
            }
            push_unique_dir(&mut roots, PathBuf::from("C:/Program Files/KiCad"));
            for root in roots {
                push_versioned_subdirs(&mut dirs, &root, &share_rel);
                for version in ["10.99", "10.0", "9.0", "8.0"] {
                    push_unique_dir(&mut dirs, root.join(version).join(&share_rel));
                }
            }
        }
    }

    dirs
}

/// Resolve `${VAR}` and `$(VAR)` placeholders in a `sym-lib-table` URI.
fn resolve_sym_table_uri(
    raw_uri: &str,
    project_dir: Option<&Path>,
    stock_sym_dir: Option<&Path>,
    env_get: &dyn Fn(&str) -> Option<String>,
) -> Option<PathBuf> {
    super::lib_tables::resolve(raw_uri, project_dir, stock_sym_dir, true, env_get)
}

/// A library kept as a folder with a file for each symbol, as KiCad's own are now.
fn is_unpacked(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "kicad_symdir") && path.is_dir()
}
fn is_library(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "kicad_sym") || is_unpacked(path)
}
/// The files of an unpacked library, in order.
fn unpacked_files(folder: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "kicad_sym")).collect();
    files.sort();
    files
}
/// A library to look `name` up in. Of an unpacked one only that symbol is read, and those it is derived from.
pub(crate) fn read_library(path: &Path, name: &str) -> Result<sexpr::Sexpr, String> {
    let read = |file: &Path| -> Result<sexpr::Sexpr, String> {
        let text = std::fs::read_to_string(file).map_err(|e| format!("Cannot read {}: {e}", file.display()))?;
        sexpr::parse(&text).map_err(|e| e.to_string())
    };
    if !path.is_dir() {
        return read(path);
    }
    let one = |name: &str| -> Option<sexpr::Sexpr> {
        let within = |file: &Path| read(file).ok()?.all("symbol").find(|s| s.arg(0) == name).cloned();
        let named = (!name.contains(['/', '\\'])).then(|| path.join(format!("{name}.kicad_sym")));
        // A few files are not called as their symbol is.
        named.as_deref().and_then(within).or_else(|| unpacked_files(path).iter().find_map(|f| within(f)))
    };
    let mut found: Vec<sexpr::Sexpr> = vec![];
    let mut next = Some(name.to_owned());
    while let Some(name) = next.filter(|n| !found.iter().any(|s| s.arg(0) == *n)) {
        let symbol = one(&name).ok_or_else(|| format!("Symbol {name} not found in {}", path.display()))?;
        next = symbol.get("extends").map(|e| e.arg(0));
        found.push(symbol);
    }
    Ok(sexpr::list("kicad_symbol_lib", found))
}

/// Discover project-local and installed global KiCad libraries, each a `.kicad_sym` file or a `.kicad_symdir` folder.
pub fn discover_libraries(project_dir: Option<&Path>) -> Vec<SymbolLibrarySource> {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    discover_libraries_for(
        project_dir,
        HostPlatform::current(),
        &|k| std::env::var(k).ok(),
        exe_dir.as_deref(),
    )
}

fn discover_libraries_for(
    project_dir: Option<&Path>,
    platform: HostPlatform,
    env_get: &dyn Fn(&str) -> Option<String>,
    exe_dir: Option<&Path>,
) -> Vec<SymbolLibrarySource> {
    let mut out = Vec::new();
    let mut seen_paths = BTreeSet::new();
    let mut seen_nicks = BTreeSet::new();

    fn push_lib(
        out: &mut Vec<SymbolLibrarySource>,
        seen_paths: &mut BTreeSet<PathBuf>,
        nickname: String,
        path: PathBuf,
        is_project: bool,
    ) {
        if path.is_file() || is_unpacked(&path) {
            // Only automatic folder discovery deduplicates by path. Explicit
            // aliases may share a file, including disabled and enabled rows.
            seen_paths.insert(path.clone());
            out.push(SymbolLibrarySource {
                nickname,
                path,
                is_project,
            });
        }
    }

    let search_dirs = library_folders_for("SYMBOL", platform, env_get, exe_dir);
    let primary_stock_dir = search_dirs.iter().find(|d| d.is_dir()).map(PathBuf::as_path);

    if let Some(dir) = project_dir {
        // 1. Project sym-lib-table
        let table_path = dir.join("sym-lib-table");
        if let Ok(text) = std::fs::read_to_string(&table_path) {
            if let Ok(root) = sexpr::parse(&text) {
                for lib in root.all("lib") {
                    let Some(name) = lib.get("name").map(|n| n.arg(0)) else {
                        continue;
                    };
                    let Some(raw_uri) = lib.get("uri").map(|u| u.arg(0)) else {
                        continue;
                    };
                    if let Some(full) =
                        resolve_sym_table_uri(&raw_uri, Some(dir), primary_stock_dir, env_get)
                    {
                        if lib.flag("disabled") {
                            seen_paths.insert(full);
                            seen_nicks.insert(name);
                        } else if seen_nicks.insert(name.clone()) {
                            push_lib(&mut out, &mut seen_paths, name, full, true);
                        }
                    }
                }
            }
        }
        // 2. Libraries right in the project directory
        if let Ok(rd) = std::fs::read_dir(dir) {
            let mut locals: Vec<PathBuf> = rd
                .flatten()
                .map(|e| e.path())
                .filter(|p| is_library(p))
                .collect();
            locals.sort();
            for p in locals {
                let nick = p
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                if !seen_paths.contains(&p) && seen_nicks.insert(nick.clone()) {
                    push_lib(&mut out, &mut seen_paths, nick, p, true);
                }
            }
        }
    }

    // 3. User global sym-lib-table (honoring custom global libraries & KiCad variables)

    for table_path in global_lib_tables("sym-lib-table", platform, env_get) {
        let Ok(text) = std::fs::read_to_string(&table_path) else {
            continue;
        };
        let Ok(root) = sexpr::parse(&text) else {
            continue;
        };
        for lib in root.all("lib") {
            let Some(name) = lib.get("name").map(|n| n.arg(0)) else {
                continue;
            };
            let Some(raw_uri) = lib.get("uri").map(|u| u.arg(0)) else {
                continue;
            };
            if let Some(full) = resolve_sym_table_uri(&raw_uri, project_dir, primary_stock_dir, env_get) {
                if lib.flag("disabled") {
                    seen_nicks.insert(name);
                    seen_paths.insert(full);
                    continue;
                }
                if (full.is_file() || is_unpacked(&full)) && seen_nicks.insert(name.clone()) {
                    push_lib(&mut out, &mut seen_paths, name, full, false);
                }
            }
        }
    }

    // 4. Global KiCad symbol directories (env vars, KICAD_CLI runtime, bundled, standard installs)
    for dir in search_dirs {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut files: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| is_library(p))
            .collect();
        files.sort();
        for p in files {
            let nick = p
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            if !seen_paths.contains(&p) && seen_nicks.insert(nick.clone()) {
                push_lib(&mut out, &mut seen_paths, nick, p, false);
            }
        }
    }

    out
}

/// The symbols of these libraries, read four files at a time.
pub fn scan(libraries: &[SymbolLibrarySource]) -> Vec<SymbolSummary> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let work = || {
        let mut out = vec![];
        while let Some(lib) = libraries.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
            out.extend(scan_library_file(&lib.nickname, &lib.path));
        }
        out
    };
    std::thread::scope(|s| {
        let threads: Vec<_> = (0..libraries.len().min(4)).map(|_| s.spawn(work)).collect();
        threads.into_iter().flat_map(|t| t.join().unwrap_or_default()).collect()
    })
}

/// Fast single-pass scanner over a `.kicad_sym` file to index all top-level symbols
/// without constructing a full S-expression AST for thousands of graphic strokes.
pub fn scan_library_file(nickname: &str, path: &Path) -> Vec<SymbolSummary> {
    if path.is_dir() {
        // All in one, as symbols take pins and units from others in the library.
        let text: String = unpacked_files(path).iter().filter_map(|f| std::fs::read_to_string(f).ok()).collect();
        return scan_library_str(nickname, path, &text);
    }
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    scan_library_str(nickname, path, &text)
}

pub fn scan_library_str(nickname: &str, path: &Path, text: &str) -> Vec<SymbolSummary> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    let mut depth: i32 = 0;
    let mut current: Option<SymbolSummary> = None;
    let mut other_style = false;

    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                i += 1;
                while i < bytes.len() && bytes[i] != b'"' {
                    i += if bytes[i] == b'\\' { 2 } else { 1 };
                }
                if i < bytes.len() {
                    i += 1;
                }
            }
            b'(' => {
                depth += 1;
                i += 1;
                while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                let kw_start = i;
                while i < bytes.len()
                    && !bytes[i].is_ascii_whitespace()
                    && !matches!(bytes[i], b'(' | b')' | b'"')
                {
                    i += 1;
                }
                let kw = &text[kw_start..i];
                if depth == 2 && kw == "symbol" {
                    if let Some(prev) = current.take() {
                        out.push(prev);
                    }
                    if let Some((name, next_i)) = read_quoted(text, i) {
                        i = next_i;
                        let is_power = nickname.eq_ignore_ascii_case("power");
                        current = Some(SymbolSummary {
                            lib_nickname: nickname.to_string(),
                            lib_id: format!("{nickname}:{name}"),
                            value: name.clone(),
                            name,
                            reference: "U".to_string(),
                            footprint: String::new(),
                            description: String::new(),
                            keywords: String::new(),
                            datasheet: String::new(),
                            pin_count: 0,
                            unit_count: 1,
                            filters: vec![],
                            associated: vec![],
                            extends: String::new(),
                            is_power,
                            source_file: path.to_path_buf(),
                        });
                    }
                } else if let Some(sym) = current.as_mut() {
                    if depth == 3 && kw == "extends" {
                        if let Some((base, after)) = read_quoted(text, i) {
                            (sym.extends, i) = (base, after);
                        }
                    } else if depth == 3 && kw == "power" {
                        sym.is_power = true;
                    } else if depth == 3 && kw == "property" {
                        if let Some((prop_k, after_k)) = read_quoted(text, i) {
                            if let Some((prop_v, after_v)) = read_quoted(text, after_k) {
                                i = after_v;
                                match prop_k.as_str() {
                                    "Reference" => {
                                        if prop_v.starts_with('#') {
                                            sym.is_power = true;
                                        }
                                        sym.reference = prop_v;
                                    }
                                    "Value" => sym.value = prop_v,
                                    "Footprint" => sym.footprint = prop_v,
                                    "Datasheet" => sym.datasheet = prop_v,
                                    "Description" | "ki_description" => {
                                        if sym.description.is_empty() || prop_k == "Description" {
                                            sym.description = prop_v;
                                        }
                                    }
                                    "ki_keywords" => sym.keywords = prop_v,
                                    "ki_fp_filters" => sym.filters = prop_v.split_whitespace().map(String::from).collect(),
                                    _ => {}
                                }
                            }
                        }
                    } else if depth == 3 && kw == "symbol" {
                        if let Some((sub_name, after_sub)) = read_quoted(text, i) {
                            i = after_sub;
                            let mut parts = sub_name.rsplitn(3, '_');
                            other_style = parts.next().is_some_and(|s| !matches!(s, "0" | "1"));
                            if let Some(unit_n) = parts.next().and_then(|s| s.parse::<u32>().ok()) {
                                if unit_n > sym.unit_count {
                                    sym.unit_count = unit_n;
                                }
                            }
                        }
                    } else if depth == 4 && kw == "footprint" {
                        if let Some((id, after)) = read_quoted(text, i) {
                            sym.associated.push(id);
                            i = after;
                        }
                    } else if depth == 4 && kw == "pin" && !other_style {
                        sym.pin_count += 1;
                    }
                }
            }
            b')' => {
                if depth == 2 {
                    if let Some(done) = current.take() {
                        out.push(done);
                    }
                }
                depth -= 1;
                i += 1;
            }
            _ => i += 1,
        }
    }

    if let Some(done) = current.take() {
        out.push(done);
    }
    // A derived symbol has the pins and units of its base, and what it does not say itself.
    let names: std::collections::HashMap<String, usize> = out.iter().enumerate().map(|(i, s)| (s.name.clone(), i)).collect();
    for i in 0..out.len() {
        let mut from = i;
        for _ in 0..8 {
            let Some(&base) = names.get(&out[from].extends).filter(|_| !out[from].extends.is_empty()) else { break };
            if base == i {
                break;
            }
            from = base;
            let base = out[from].clone();
            let s = &mut out[i];
            (s.pin_count, s.unit_count, s.is_power) = (base.pin_count, base.unit_count, s.is_power || base.is_power);
            for (own, its) in [(&mut s.reference, base.reference), (&mut s.value, base.value), (&mut s.footprint, base.footprint), (&mut s.datasheet, base.datasheet), (&mut s.description, base.description), (&mut s.keywords, base.keywords)] {
                if own.is_empty() {
                    *own = its;
                }
            }
            if s.filters.is_empty() {
                s.filters = base.filters;
            }
            if s.associated.is_empty() {
                s.associated = base.associated;
            }
        }
    }
    out
}

fn read_quoted(text: &str, mut i: usize) -> Option<(String, usize)> {
    let bytes = text.as_bytes();
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    if i >= bytes.len() || bytes[i] != b'"' {
        return None;
    }
    i += 1;
    let mut out = Vec::new();
    while i < bytes.len() && bytes[i] != b'"' {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i += 1;
            out.push(match bytes[i] {
                b'n' => b'\n',
                b'r' => b'\r',
                b't' => b'\t',
                other => other,
            });
        } else {
            out.push(bytes[i]);
        }
        i += 1;
    }
    if i < bytes.len() {
        i += 1;
    }
    Some((String::from_utf8_lossy(&out).into_owned(), i))
}

/// Extract vector geometry for one symbol from a `.kicad_sym` file (resolving `extends` if present).
pub fn extract_preview_geometry(
    path: &Path,
    symbol_name: &str,
    unit: u32,
) -> Result<SymbolPreviewGeometry, String> {
    preview_geometry(&read_library(path, symbol_name)?, symbol_name, unit)
}

fn preview_geometry(root: &sexpr::Sexpr, symbol_name: &str, unit: u32) -> Result<SymbolPreviewGeometry, String> {
    let mut sym = root
        .all("symbol")
        .find(|s| s.arg(0) == symbol_name)
        .ok_or_else(|| format!("Symbol {symbol_name} not found"))?;

    // Resolve single-level or multi-level `extends` inheritance.
    let mut hops = 0;
    while let Some(ext) = sym.get("extends") {
        let base_name = ext.arg(0);
        if let Some(base) = root.all("symbol").find(|s| s.arg(0) == base_name) {
            sym = base;
            hops += 1;
            if hops > 8 {
                break;
            }
        } else {
            break;
        }
    }

    let mut geom = SymbolPreviewGeometry {
        lines: Vec::new(),
        rects: Vec::new(),
        circles: Vec::new(),
        pins: Vec::new(),
        bounds: [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY],
    };

    let include_pt = |bounds: &mut [f64; 4], p: [f64; 2]| {
        bounds[0] = bounds[0].min(p[0]);
        bounds[1] = bounds[1].min(p[1]);
        bounds[2] = bounds[2].max(p[0]);
        bounds[3] = bounds[3].max(p[1]);
    };

    // KiCad symbol coordinates are Y-up; screen canvas is Y-down.
    let flip = |p: [f64; 2]| [p[0], -p[1]];

    for sub in sym.all("symbol") {
        let sub_name = sub.arg(0);
        let mut parts = sub_name.rsplitn(3, '_');
        let style = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
        let u = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
        if (u != 0 && u != unit) || (style != 0 && style != 1) {
            continue;
        }

        for r in sub.all("rectangle") {
            if let (Some(a), Some(b)) = (r.xy("start"), r.xy("end")) {
                let a = flip(a);
                let b = flip(b);
                include_pt(&mut geom.bounds, a);
                include_pt(&mut geom.bounds, b);
                geom.rects.push((a, b));
            }
        }
        for c in sub.all("circle") {
            if let (Some(center), Some(radius)) =
                (c.xy("center"), c.get("radius").and_then(|r| r.num(0)))
            {
                let c_pt = flip(center);
                include_pt(&mut geom.bounds, [c_pt[0] - radius, c_pt[1] - radius]);
                include_pt(&mut geom.bounds, [c_pt[0] + radius, c_pt[1] + radius]);
                geom.circles.push((c_pt, radius));
            }
        }
        for poly in sub.all("polyline") {
            if let Some(pts_node) = poly.get("pts") {
                let pts: Vec<[f64; 2]> = pts_node
                    .all("xy")
                    .filter_map(|xy| Some(flip([xy.num(0)?, xy.num(1)?])))
                    .collect();
                for pair in pts.windows(2) {
                    include_pt(&mut geom.bounds, pair[0]);
                    include_pt(&mut geom.bounds, pair[1]);
                    geom.lines.push((pair[0], pair[1]));
                }
            }
        }
        for pin in sub.all("pin") {
            let Some(at_raw) = pin.xy("at") else {
                continue;
            };
            let angle = pin.get("at").and_then(|a| a.num(2)).unwrap_or(0.0);
            let len = pin.get("length").and_then(|l| l.num(0)).unwrap_or(2.54);
            let (s, c) = angle.to_radians().sin_cos();
            let at = flip(at_raw);
            let end = [at[0] + len * c, at[1] - len * s];
            include_pt(&mut geom.bounds, at);
            include_pt(&mut geom.bounds, end);
            geom.pins.push(PreviewPin {
                at,
                end,
                name: pin.get("name").map(|n| n.arg(0)).unwrap_or_default(),
                number: pin.get("number").map(|n| n.arg(0)).unwrap_or_default(),
                pin_type: pin.arg(0),
            });
        }
    }

    if !geom.bounds[0].is_finite() {
        geom.bounds = [-5.0, -5.0, 5.0, 5.0];
    }
    Ok(geom)
}

/// Interactive state for the Place Symbol / Place Power browser modal.
#[derive(Debug, Clone, Default)]
pub struct SymbolBrowserState {
    pub is_open: bool,
    pub power_only: bool,
    pub query: String,
    pub selected_idx: usize,
    pub selected_unit: u32,
    pub libraries: Vec<SymbolLibrarySource>,
    pub symbols: Vec<SymbolSummary>,
    pub preview: Option<SymbolPreviewGeometry>,
    pub preview_lib_id: Option<String>,
    /// Libraries are still being read in the background.
    pub reading: bool,
    /// The parts to give another symbol, as they are called, instead of placing a new one.
    pub change: Option<String>,
    /// Place only the unit chosen, not the others after it.
    pub one_unit: bool,
}

impl SymbolBrowserState {
    /// Index the project's own libraries anew, as they may have been edited, and the commonest of
    /// KiCad's. Gives the rest, for `scan` to read in the background and `add` to add.
    pub fn load_libraries(&mut self, project_dir: Option<&Path>) -> Vec<SymbolLibrarySource> {
        self.libraries = discover_libraries(project_dir);
        let known: BTreeSet<_> = self.symbols.iter().map(|s| (s.source_file.clone(), s.lib_nickname.clone())).collect();
        let (now, rest): (Vec<_>, Vec<_>) = self.libraries.iter().cloned().partition(|l| l.is_project || matches!(l.nickname.as_str(), "Device" | "power"));
        let now: Vec<_> = now.into_iter().filter(|l| l.is_project || !known.contains(&(l.path.clone(), l.nickname.clone()))).collect();
        // Also those of another project that was open before.
        let listed: BTreeSet<_> = self.libraries.iter().filter(|l| !l.is_project).map(|l| (&l.path, &l.nickname)).collect();
        self.symbols.retain(|s| listed.contains(&(&s.source_file, &s.lib_nickname)));
        self.add(scan(&now));
        if std::mem::replace(&mut self.reading, true) {
            return vec![];
        }
        let rest: Vec<_> = rest.into_iter().filter(|l| !known.contains(&(l.path.clone(), l.nickname.clone()))).collect();
        self.reading = !rest.is_empty();
        rest
    }
    pub fn add(&mut self, symbols: Vec<SymbolSummary>) {
        // What is chosen stays chosen while the list grows.
        let chosen = self.selected_symbol().map(|s| s.lib_id.clone());
        // A background scan can finish after a table was changed and reopened.
        let allowed: BTreeSet<_> = self.libraries.iter().map(|l| (&l.path, &l.nickname)).collect();
        self.symbols.extend(symbols.into_iter().filter(|s| allowed.contains(&(&s.source_file, &s.lib_nickname))));
        let again = chosen.and_then(|id| self.filtered(200).iter().position(|s| s.lib_id == id));
        self.selected_idx = again.unwrap_or(0);
        self.refresh_preview();
    }

    pub fn open(&mut self, power_only: bool) {
        self.is_open = true;
        self.power_only = power_only;
        self.change = None;
        self.query.clear();
        self.selected_idx = 0;
        self.selected_unit = 1;
        self.refresh_preview();
    }

    pub fn close(&mut self) {
        self.is_open = false;
    }

    pub fn set_query(&mut self, query: String) {
        self.query = query;
        self.selected_idx = 0;
        self.selected_unit = 1;
        self.refresh_preview();
    }

    pub fn filtered(&self, limit: usize) -> Vec<&SymbolSummary> {
        let needle = self.query.trim().to_ascii_lowercase();
        let mut scored: Vec<(u8, &SymbolSummary)> = self
            .symbols
            .iter()
            .filter(|s| !self.power_only || s.is_power)
            .filter_map(|s| {
                if needle.is_empty() {
                    return Some((2, s));
                }
                let name_l = s.name.to_ascii_lowercase();
                let lib_id_l = s.lib_id.to_ascii_lowercase();
                if name_l == needle || lib_id_l == needle {
                    Some((0, s))
                } else if name_l.starts_with(&needle) {
                    Some((1, s))
                } else if lib_id_l.contains(&needle) {
                    Some((2, s))
                } else if s.description.to_ascii_lowercase().contains(&needle)
                    || s.keywords.to_ascii_lowercase().contains(&needle)
                    || s.footprint.to_ascii_lowercase().contains(&needle)
                {
                    Some((3, s))
                } else {
                    None
                }
            })
            .collect();

        scored.sort_by(|(ra, a), (rb, b)| ra.cmp(rb).then_with(|| a.lib_id.cmp(&b.lib_id)));
        scored.into_iter().take(limit).map(|(_, s)| s).collect()
    }

    pub fn selected_symbol(&self) -> Option<&SymbolSummary> {
        let matches = self.filtered(200);
        matches.get(self.selected_idx).copied()
    }

    pub fn next_unit(&mut self) {
        let most = self.selected_symbol().map_or(1, |s| s.unit_count);
        self.selected_unit = self.selected_unit % most + 1;
        self.preview_lib_id = None;
        self.refresh_preview();
    }
    pub fn select_index(&mut self, idx: usize) {
        self.selected_idx = idx;
        self.selected_unit = 1;
        self.refresh_preview();
    }

    pub fn refresh_preview(&mut self) {
        let Some(sym) = self.selected_symbol().cloned() else {
            self.preview = None;
            self.preview_lib_id = None;
            return;
        };
        if self.preview_lib_id.as_deref() == Some(sym.lib_id.as_str()) && self.preview.is_some() {
            return;
        }
        self.preview = extract_preview_geometry(&sym.source_file, &sym.name, self.selected_unit).ok();
        self.preview_lib_id = Some(sym.lib_id);
    }
}

/// Actions emitted by the Symbol Browser modal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SymbolBrowserAction {
    Close,
    SetQuery(String),
    TogglePowerOnly,
    SelectIndex(usize),
    SelectUnit(u32),
    AllUnits,
    PlaceSymbol {
        lib_id: String,
        unit: u32,
        source_file: PathBuf,
    },
    QuickPower(String),
}

pub type SymbolBrowserCallback = Rc<dyn Fn(SymbolBrowserAction, &mut Window, &mut App)>;

/// Render a live vector preview of `SymbolPreviewGeometry` using GPUI `PathBuilder`.
fn render_preview_canvas(geom: Option<SymbolPreviewGeometry>, theme: &Theme) -> impl IntoElement {
    let body_color = rgb(0xe05252);
    let pin_color = rgb(0x4ec9b0);
    let bg_color = theme.canvas_bg();
    let grid_color = theme.line();

    canvas(
        |_, _, _| (),
        move |bounds: Bounds<Pixels>, _, window: &mut Window, _cx| {
            window.with_content_mask(Some(ContentMask { bounds }), |w| {
                w.paint_quad(gpui::fill(bounds, bg_color));

                let bx = f32::from(bounds.origin.x) as f64;
                let by = f32::from(bounds.origin.y) as f64;
                let bw = f32::from(bounds.size.width) as f64;
                let bh = f32::from(bounds.size.height) as f64;

                // Subtle crosshair at center
                let mut axis = PathBuilder::stroke(px(1.0));
                axis.move_to(point(px((bx + bw * 0.5) as f32), px(by as f32)));
                axis.line_to(point(px((bx + bw * 0.5) as f32), px((by + bh) as f32)));
                axis.move_to(point(px(bx as f32), px((by + bh * 0.5) as f32)));
                axis.line_to(point(px((bx + bw) as f32), px((by + bh * 0.5) as f32)));
                if let Ok(path) = axis.build() {
                    w.paint_path(path, grid_color);
                }

                let Some(ref g) = geom else {
                    return;
                };
                let [min_x, min_y, max_x, max_y] = g.bounds;
                let span_x = (max_x - min_x).max(4.0);
                let span_y = (max_y - min_y).max(4.0);
                let pad = 20.0;
                let scale = ((bw - pad * 2.0) / span_x)
                    .min((bh - pad * 2.0) / span_y)
                    .clamp(2.0, 28.0);
                let cx_w = (min_x + max_x) * 0.5;
                let cy_w = (min_y + max_y) * 0.5;
                let to_px = |p: [f64; 2]| {
                    point(
                        px((bx + bw * 0.5 + (p[0] - cx_w) * scale) as f32),
                        px((by + bh * 0.5 + (p[1] - cy_w) * scale) as f32),
                    )
                };

                // Body lines & rects
                let mut body = PathBuilder::stroke(px(1.6));
                for &(a, b) in &g.lines {
                    body.move_to(to_px(a));
                    body.line_to(to_px(b));
                }
                for &(a, b) in &g.rects {
                    let p0 = to_px([a[0], a[1]]);
                    let p1 = to_px([b[0], a[1]]);
                    let p2 = to_px([b[0], b[1]]);
                    let p3 = to_px([a[0], b[1]]);
                    body.move_to(p0);
                    body.line_to(p1);
                    body.line_to(p2);
                    body.line_to(p3);
                    body.line_to(p0);
                }
                for &(c, r) in &g.circles {
                    let segs = 24;
                    for s in 0..=segs {
                        let ang = (s as f64) * std::f64::consts::TAU / (segs as f64);
                        let pt = to_px([c[0] + r * ang.cos(), c[1] + r * ang.sin()]);
                        if s == 0 {
                            body.move_to(pt);
                        } else {
                            body.line_to(pt);
                        }
                    }
                }
                if let Ok(path) = body.build() {
                    w.paint_path(path, body_color);
                }

                // Pins
                let mut pins = PathBuilder::stroke(px(1.5));
                for pin in &g.pins {
                    pins.move_to(to_px(pin.at));
                    pins.line_to(to_px(pin.end));
                    // Small diamond/dot at wire connection end
                    let tip = to_px(pin.at);
                    let r = px(2.5);
                    pins.move_to(point(tip.x - r, tip.y));
                    pins.line_to(point(tip.x, tip.y - r));
                    pins.line_to(point(tip.x + r, tip.y));
                    pins.line_to(point(tip.x, tip.y + r));
                    pins.line_to(point(tip.x - r, tip.y));
                }
                if let Ok(path) = pins.build() {
                    w.paint_path(path, pin_color);
                }
            });
        },
    )
    .w_full()
    .h(px(188.0))
}

/// Render the Place Symbol / Place Power modal overlay.
pub fn render_symbol_browser(
    state: &SymbolBrowserState,
    [picture, footprints]: [gpui::AnyElement; 2],
    theme: &Theme,
    on_action: &SymbolBrowserCallback,
) -> impl IntoElement {
    let matches = state.filtered(80);
    let selected = state.selected_symbol();
    let cb_close = on_action.clone();
    let cb_power_toggle = on_action.clone();

    let mut list = div()
        .id("symbol-browser-list-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .flex()
        .flex_col();

    if matches.is_empty() {
        list = list.child(
            div()
                .px_3()
                .py_3()
                .text_size(px(11.0))
                .text_color(theme.faint())
                .child("No symbols matching query."),
        );
    } else {
        for (idx, sym) in matches.iter().enumerate() {
            let is_sel = idx == state.selected_idx;
            let cb_sel = on_action.clone();
            list = list.child(
                div()
                    .flex()
                    .flex_col()
                    .px_2()
                    .py(px(4.0))
                    .cursor_pointer()
                    .bg(if is_sel { theme.active() } else { theme.panel() })
                    .border_b_1()
                    .border_color(theme.bg())
                    .hover(|s| s.bg(theme.hover()))
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cb_sel(SymbolBrowserAction::SelectIndex(idx), window, cx);
                    })
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(if is_sel { theme.text() } else { theme.dim() })
                                    .child(SharedString::from(sym.lib_id.clone())),
                            )
                            .child(
                                div()
                                    .text_size(px(9.0))
                                    .text_color(theme.faint())
                                    .child(SharedString::from(format!("{} pins", sym.pin_count))),
                            ),
                    )
                    .when(!sym.description.is_empty(), |el| {
                        el.child(
                            div()
                                .text_size(px(9.0))
                                .text_color(theme.faint())
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .child(SharedString::from(sym.description.clone())),
                        )
                    }),
            );
        }
    }

    let mut quick_power_bar = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .gap_1()
        .px_2()
        .py_1()
        .bg(theme.bg())
        .border_b_1()
        .border_color(theme.line());
    for &rail in QUICK_POWER_RAILS {
        let cb = on_action.clone();
        quick_power_bar = quick_power_bar.child(
            div()
                .px(px(6.0))
                .py(px(2.0))
                .bg(theme.raise())
                .border_1()
                .border_color(theme.line())
                .cursor_pointer()
                .text_size(px(10.0))
                .text_color(theme.warn())
                .hover(|s| s.bg(theme.hover()).text_color(theme.text()))
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cb(SymbolBrowserAction::QuickPower(rail.to_string()), window, cx);
                })
                .child(rail),
        );
    }

    let meta_row = |k: &'static str, v: String| {
        div()
            .flex()
            .flex_row()
            .justify_between()
            .gap_2()
            .text_size(px(10.0))
            .child(div().text_color(theme.faint()).child(k))
            .child(
                div()
                    .text_color(theme.text())
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(SharedString::from(if v.is_empty() { "—".to_string() } else { v })),
            )
    };

    let place_footer = if let Some(sym) = selected {
        let lib_id = sym.lib_id.clone();
        let source_file = sym.source_file.clone();
        let unit = state.selected_unit;
        let cb_place = on_action.clone();
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .pt_2()
            .child(
                div()
                    .text_size(px(10.0))
                    .text_color(theme.dim())
                    .flex()
                    .items_center()
                    .gap_1()
                    .when(sym.unit_count > 1 && state.change.is_none(), |d| {
                        let units = (1..=sym.unit_count.min(12)).map(|u| {
                            let (cb, on) = (on_action.clone(), u == state.selected_unit);
                            div()
                                .px(px(6.0))
                                .py(px(2.0))
                                .cursor_pointer()
                                .bg(if on { theme.active() } else { theme.raise() })
                                .border_1()
                                .border_color(if on { theme.accent() } else { theme.line() })
                                .text_color(if on { theme.text() } else { theme.dim() })
                                .on_mouse_down(MouseButton::Left, move |_, window, cx| cb(SymbolBrowserAction::SelectUnit(u), window, cx))
                                .child(crate::engine::unit_letter(u))
                        });
                        let (cb, on) = (on_action.clone(), !state.one_unit);
                        d.child("Unit").children(units).child(
                            div()
                                .ml_2()
                                .flex()
                                .items_center()
                                .gap_1()
                                .cursor_pointer()
                                .text_color(if on { theme.text() } else { theme.dim() })
                                .on_mouse_down(MouseButton::Left, move |_, window, cx| cb(SymbolBrowserAction::AllUnits, window, cx))
                                .child(
                                    div().w(px(13.)).h(px(13.)).flex().items_center().justify_center().border_1()
                                        .border_color(if on { theme.accent() } else { theme.dim() })
                                        .when(on, |d| d.bg(theme.accent()).child(icon(Icon::Check).size(px(10.)).text_color(theme.on_accent()))),
                                )
                                .child("Then the other units"),
                        )
                    }),
            )
            .child(
                div()
                    .px_3()
                    .py_1()
                    .bg(theme.accent())
                    .cursor_pointer()
                    .text_size(px(11.0))
                    .text_color(theme.on_accent())
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cb_place(
                            SymbolBrowserAction::PlaceSymbol {
                                lib_id: lib_id.clone(),
                                unit,
                                source_file: source_file.clone(),
                            },
                            window,
                            cx,
                        );
                    })
                    .child(if state.change.is_some() { "Change (Enter)" } else { "Place Symbol (Enter)" }),
            )
    } else {
        div()
    };

    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(theme.overlay_backdrop())
        .child(
            div()
                .w(px(940.0))
                .h(px(600.0))
                .max_w(gpui::relative(0.98))
                .max_h(gpui::relative(0.96))
                .flex()
                .flex_col()
                .bg(theme.panel())
                .border_1()
                .border_color(theme.rule())
                // Header
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .px_3()
                        .py_2()
                        .bg(theme.raise())
                        .border_b_1()
                        .border_color(theme.line())
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_3()
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap_2()
                                        .text_size(px(12.0))
                                        .text_color(theme.text())
                                        .child(
                                            icon(if state.power_only {
                                                Icon::PlacePower
                                            } else {
                                                Icon::PlaceSymbol
                                            })
                                            .size(px(15.0))
                                            .text_color(theme.accent()),
                                        )
                                        .child(match &state.change {
                                            Some(parts) => format!("Change {parts} to"),
                                            None if state.power_only => "Place Power Symbol (P)".into(),
                                            None => "Choose Symbol (A)".into(),
                                        })
                                        .when(state.reading, |d| {
                                            d.child(div().text_color(theme.faint()).child("Reading KiCad's libraries…"))
                                        }),
                                )
                                .child(
                                    div()
                                        .px_2()
                                        .py(px(2.0))
                                        .cursor_pointer()
                                        .bg(if state.power_only {
                                            theme.active()
                                        } else {
                                            theme.panel()
                                        })
                                        .border_1()
                                        .border_color(if state.power_only {
                                            theme.accent()
                                        } else {
                                            theme.line()
                                        })
                                        .text_size(px(10.0))
                                        .text_color(theme.text())
                                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                            cb_power_toggle(
                                                SymbolBrowserAction::TogglePowerOnly,
                                                window,
                                                cx,
                                            );
                                        })
                                        .child("Power Only"),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.0))
                                        .text_color(theme.faint())
                                        .child(SharedString::from(format!(
                                            "{} libs · {} symbols",
                                            state.libraries.len(),
                                            state.symbols.len()
                                        ))),
                                ),
                        )
                        .child(
                            div()
                                .px_2()
                                .py(px(2.0))
                                .cursor_pointer()
                                .text_size(px(11.0))
                                .text_color(theme.dim())
                                .hover(|s| s.text_color(theme.text()))
                                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                    cb_close(SymbolBrowserAction::Close, window, cx);
                                })
                                .child("Esc"),
                        ),
                )
                // Search display bar
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .py(px(6.0))
                        .bg(theme.bg())
                        .border_b_1()
                        .border_color(theme.line())
                        .text_size(px(11.0))
                        .text_color(if state.query.is_empty() {
                            theme.faint()
                        } else {
                            theme.text()
                        })
                        .child(icon(Icon::Search).size(px(13.0)).text_color(theme.faint()))
                        .child(SharedString::from(if state.query.is_empty() {
                            "Type to filter by name, library, description, or footprint…".to_string()
                        } else {
                            format!("Filter: {}", state.query)
                        })),
                )
                // Quick Power chips when in power mode
                .when(state.power_only, |el| el.child(quick_power_bar))
                // Split body: list left, live vector preview + metadata right
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_row()
                        .child(
                            div()
                                .w(px(340.0))
                                .h_full()
                                .flex()
                                .flex_col()
                                .border_r_1()
                                .border_color(theme.line())
                                .child(list),
                        )
                        .child(
                            div()
                                .flex_1()
                                .h_full()
                                .flex()
                                .flex_col()
                                .min_w_0()
                                .p_3()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .flex()
                                        .flex_col()
                                        .gap_2()
                                        .child(
                                            div()
                                                .flex()
                                                .gap_2()
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .border_1()
                                                        .border_color(theme.line())
                                                        .child(render_preview_canvas(state.preview.clone(), theme)),
                                                )
                                                .child(div().flex_1().h(px(190.0)).border_1().border_color(theme.line()).child(picture)),
                                        )
                                        .when_some(selected, |el, sym| {
                                            el.child(
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .gap_1()
                                                    .child(meta_row("Symbol", sym.lib_id.clone()))
                                                    .child(meta_row(
                                                        "Reference",
                                                        sym.reference.clone(),
                                                    ))
                                                    .child(meta_row("Value", sym.value.clone()))
                                                    .child(meta_row(
                                                        "Description",
                                                        sym.description.clone(),
                                                    ))
                                                    .child(meta_row(
                                                        "Datasheet",
                                                        sym.datasheet.clone(),
                                                    )),
                                            )
                                        }),
                                )
                                .child(div().flex_1().min_h_0().child(footprints))
                                .child(place_footer),
                        ),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_SYM_LIB: &str = r##"(kicad_symbol_lib (version 20241209) (generator "test")
  (symbol "R" (in_bom yes) (on_board yes)
    (property "Reference" "R" (at 2.032 0 90))
    (property "Value" "R" (at 0 0 90))
    (property "Footprint" "Resistor_SMD:R_0603" (at 0 0 0))
    (property "Description" "Resistor" (at 0 0 0))
    (symbol "R_0_1"
      (rectangle (start -1.016 -2.54) (end 1.016 2.54))
    )
    (symbol "R_1_1"
      (pin passive line (at 0 3.81 270) (length 1.27) (name "~") (number "1"))
      (pin passive line (at 0 -3.81 90) (length 1.27) (name "~") (number "2"))
    )
  )
  (symbol "R_Small" (extends "R")
    (property "Reference" "R" (at 0 0 0))
    (property "Value" "R_Small" (at 0 0 0))
    (property "Description" "Resistor, small symbol" (at 0 0 0))
  )
  (symbol "GND" (power) (in_bom yes) (on_board yes)
    (property "Reference" "#PWR" (at 0 -6.35 0))
    (property "Value" "GND" (at 0 -3.81 0))
    (symbol "GND_0_1"
      (polyline (pts (xy 0 0) (xy 0 -1.27) (xy 1.27 -1.27) (xy 0 -2.54) (xy -1.27 -1.27) (xy 0 -1.27)))
    )
    (symbol "GND_1_1"
      (pin power_in line (at 0 0 270) (length 0) (name "~") (number "1"))
    )
  )
)"##;

    #[test]
    fn disabled_alias_does_not_hide_enabled_alias_or_reappear_by_folder_name() {
        let dir = tempfile::tempdir().unwrap();
        let lib = dir.path().join("Parts.kicad_symdir");
        std::fs::create_dir(&lib).unwrap();
        std::fs::write(dir.path().join("sym-lib-table"), r#"(sym_lib_table
            (lib (name "Off") (uri "${KIPRJMOD}/Parts.kicad_symdir") (disabled))
            (lib (name "On") (uri "${KIPRJMOD}/Parts.kicad_symdir")))"#).unwrap();
        let libs = discover_libraries_for(Some(dir.path()), HostPlatform::Linux, &|_| None, None);
        let local: Vec<_> = libs.iter().filter(|l| l.is_project).map(|l| l.nickname.as_str()).collect();
        assert_eq!(local, ["On"]);
    }

    #[test]
    fn fast_scanner_indexes_symbols_power_and_pins() {
        let syms = scan_library_str("Device", Path::new("Device.kicad_sym"), SAMPLE_SYM_LIB);
        assert_eq!(syms.len(), 3);
        assert_eq!(syms[0].lib_id, "Device:R");
        assert_eq!(syms[0].pin_count, 2);
        assert_eq!(syms[0].footprint, "Resistor_SMD:R_0603");
        assert!(!syms[0].is_power);

        assert_eq!(syms[2].lib_id, "Device:GND");
        assert!(syms[2].is_power);
        assert_eq!(syms[2].reference, "#PWR");
    }

    #[test]
    fn preview_geometry_resolves_extends_and_extracts_shapes() {
        let geom = preview_geometry(&sexpr::parse(SAMPLE_SYM_LIB).unwrap(), "R_Small", 1).unwrap();
        assert_eq!(geom.rects.len(), 1);
        assert_eq!(geom.pins.len(), 2);
        assert!(geom.bounds[0] < geom.bounds[2]);
        assert!(geom.bounds[1] < geom.bounds[3]);
    }

    #[test]
    fn browser_search_ranks_exact_and_filters_power() {
        let mut state = SymbolBrowserState::default();
        state.symbols = scan_library_str("Device", Path::new("Device.kicad_sym"), SAMPLE_SYM_LIB);
        state.set_query("R".into());
        let matches = state.filtered(10);
        assert_eq!(matches[0].name, "R");

        state.open(true);
        let power = state.filtered(10);
        assert_eq!(power.len(), 1);
        assert_eq!(power[0].name, "GND");
    }

    fn scratch_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "kb-sym-discover-{tag}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn windows_discovery_finds_program_files_localappdata_and_appdata_table() {
        let root = scratch_dir("win");
        let pf = root.join("ProgramFiles");
        let local = root.join("LocalAppData");
        let appdata = root.join("AppDataRoaming");
        let userprofile = root.join("UserProfile");

        let v9 = pf.join("KiCad/9.0/share/kicad/symbols");
        let v10 = pf.join("KiCad/10.99/share/kicad/symbols");
        let user_local = local.join("Programs/KiCad/10.0/share/kicad/symbols");
        let custom_dir = userprofile.join("MyLibs");
        let cfg = appdata.join("kicad/10.99");
        for d in [&v9, &v10, &user_local, &custom_dir, &cfg] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(v9.join("Device.kicad_sym"), SAMPLE_SYM_LIB).unwrap();
        std::fs::write(v10.join("Device.kicad_sym"), SAMPLE_SYM_LIB).unwrap();
        std::fs::write(v10.join("Power.kicad_sym"), SAMPLE_SYM_LIB).unwrap();
        std::fs::write(user_local.join("UserOnly.kicad_sym"), SAMPLE_SYM_LIB).unwrap();
        std::fs::write(custom_dir.join("CustomWin.kicad_sym"), SAMPLE_SYM_LIB).unwrap();
        std::fs::write(
            cfg.join("sym-lib-table"),
            format!(
                "(sym_lib_table\n  (lib (name \"CustomWin\") (type \"KiCad\") (uri \"{}\") (options \"\") (descr \"\"))\n  (lib (name \"TableStock\") (type \"KiCad\") (uri \"${{KICAD10_SYMBOL_DIR}}/Power.kicad_sym\") (options \"\") (descr \"\"))\n)\n",
                custom_dir
                    .join("CustomWin.kicad_sym")
                    .to_string_lossy()
                    .replace('\\', "/")
            ),
        )
        .unwrap();

        let env = |k: &str| -> Option<String> {
            match k {
                "ProgramFiles" => Some(pf.to_string_lossy().into_owned()),
                "LOCALAPPDATA" => Some(local.to_string_lossy().into_owned()),
                "APPDATA" => Some(appdata.to_string_lossy().into_owned()),
                "USERPROFILE" => Some(userprofile.to_string_lossy().into_owned()),
                _ => None,
            }
        };

        let libs = discover_libraries_for(None, HostPlatform::Windows, &env, None);
        let by_nick: std::collections::BTreeMap<String, PathBuf> =
            libs.into_iter().map(|l| (l.nickname, l.path)).collect();
        // Numeric version sort picks 10.99 over 9.0.
        assert_eq!(by_nick.get("Device"), Some(&v10.join("Device.kicad_sym")));
        assert_eq!(
            by_nick.get("UserOnly"),
            Some(&user_local.join("UserOnly.kicad_sym"))
        );
        assert_eq!(
            by_nick.get("CustomWin"),
            Some(&custom_dir.join("CustomWin.kicad_sym"))
        );
        assert_eq!(
            by_nick.get("TableStock"),
            Some(&v10.join("Power.kicad_sym"))
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn macos_discovery_finds_app_bundle_preferences_and_bundled_exe() {
        let root = scratch_dir("mac");
        let home = root.join("home");
        let exe_dir = root.join("Backplane.app/Contents/MacOS");
        let bundled = root.join("Backplane.app/Contents/Resources/kicad/symbols");
        let user_app = home.join("Applications/KiCad/KiCad.app/Contents/SharedSupport/symbols");
        let prefs = home.join("Library/Preferences/kicad/10.0");
        let extra = home.join("ExtraSyms");
        for d in [&exe_dir, &bundled, &user_app, &prefs, &extra] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(bundled.join("Bundled.kicad_sym"), SAMPLE_SYM_LIB).unwrap();
        std::fs::write(user_app.join("MacStock.kicad_sym"), SAMPLE_SYM_LIB).unwrap();
        std::fs::write(extra.join("MacPref.kicad_sym"), SAMPLE_SYM_LIB).unwrap();
        std::fs::write(
            prefs.join("sym-lib-table"),
            format!(
                "(sym_lib_table\n  (lib (name \"MacPref\") (type \"KiCad\") (uri \"{}\") (options \"\") (descr \"\"))\n)\n",
                extra
                    .join("MacPref.kicad_sym")
                    .to_string_lossy()
                    .replace('\\', "/")
            ),
        )
        .unwrap();

        let env = |k: &str| -> Option<String> {
            match k {
                "HOME" => Some(home.to_string_lossy().into_owned()),
                _ => None,
            }
        };

        let libs = discover_libraries_for(None, HostPlatform::MacOs, &env, Some(&exe_dir));
        let nicks: BTreeSet<String> = libs.into_iter().map(|l| l.nickname).collect();
        assert!(nicks.contains("Bundled"), "missing bundled macOS app symbols");
        assert!(nicks.contains("MacStock"), "missing ~/Applications KiCad symbols");
        assert!(nicks.contains("MacPref"), "missing ~/Library/Preferences sym-lib-table entry");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn shared_library_folders_prioritizes_kicad_cli_across_platforms() {
        let mac_env = |k: &str| match k {
            "KICAD_CLI" => Some("/opt/KiCad.app/Contents/MacOS/kicad-cli".into()),
            _ => None,
        };
        let mac_fp = library_folders_for("FOOTPRINT", HostPlatform::MacOs, &mac_env, None);
        let mac_sym = library_folders_for("SYMBOL", HostPlatform::MacOs, &mac_env, None);
        assert!(
            mac_fp[..2].contains(&PathBuf::from(
                "/opt/KiCad.app/Contents/SharedSupport/footprints"
            ))
        );
        assert!(
            mac_sym[..2].contains(&PathBuf::from(
                "/opt/KiCad.app/Contents/SharedSupport/symbols"
            ))
        );

        let win_env = |k: &str| match k {
            "BACKPLANE_KICAD_CLI" => Some("D:/Tools/KiCad/bin/kicad-cli.exe".into()),
            "ProgramFiles" => Some("C:/Program Files".into()),
            _ => None,
        };
        let win_fp = library_folders_for("FOOTPRINT", HostPlatform::Windows, &win_env, None);
        assert_eq!(
            win_fp[0],
            PathBuf::from("D:/Tools/KiCad/share/kicad/footprints")
        );
    }

    #[test]
    fn the_newest_whole_runtime_of_backplane_is_taken_wherever_it_is() {
        let root = std::env::temp_dir().join(format!("kb-managed-{}", std::process::id()));
        let install = |at: &str, whole: bool| {
            let dir = root.join(at);
            std::fs::create_dir_all(dir.join("share/kicad/symbols")).unwrap();
            if whole {
                std::fs::create_dir_all(dir.join("bin")).unwrap();
                std::fs::write(dir.join("bin/kicad-cli"), "").unwrap();
            }
            dir
        };
        let old = install("custom/kicad/10.99.0-bp.9", true);
        let new = install("local/Backplane/kicad/10.99.0-bp.17.4", true);
        let partial = install("custom/kicad/10.99.0-bp.18", false);
        install("custom/kicad/.10.99.0-bp.19", true);
        install("me/.backplane-gpui-fresh/home/kicad/10.99.0-bp.20", true);
        let env = |k: &str| match k {
            "BACKPLANE_HOME" => Some(root.join("custom").to_string_lossy().into_owned()),
            "LOCALAPPDATA" => Some(root.join("local").to_string_lossy().into_owned()),
            "HOME" => Some(root.join("me").to_string_lossy().into_owned()),
            _ => None,
        };
        assert_eq!(managed_runtimes(HostPlatform::Windows, &env), [new.clone(), old.clone(), partial.clone()]);
        assert_eq!(managed_runtimes(HostPlatform::Linux, &env), [old, partial]);
        assert_eq!(library_folders_for("SYMBOL", HostPlatform::Windows, &env, None)[0], new.join("share/kicad/symbols"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// As the libraries that come with KiCad 10.99 are.
    #[test]
    fn a_library_can_be_a_folder_of_symbols() {
        let root = std::env::temp_dir().join(format!("kb-symdir-{}", std::process::id()));
        let lib = root.join("symbols/Port.kicad_symdir");
        std::fs::create_dir_all(&lib).unwrap();
        let file = |name: &str, body: &str| std::fs::write(lib.join(name), format!("(kicad_symbol_lib (version 20251024) {body})\n")).unwrap();
        file("Base.kicad_sym", r#"(symbol "Base" (property "Reference" "U") (property "Footprint" "P:SO-8") (property "Description" "±12 V, 120 Ω") (symbol "Base_1_1" (pin input line (at 0 0 0) (length 2.54) (name "A") (number "1"))))"#);
        file("Mid.kicad_sym", r#"(symbol "Mid" (extends "Base") (property "Value" "Mid") (property "Footprint" "") (property "Description" "Middle"))"#);
        // Named otherwise than its symbol, as one of KiCad's is.
        file("top.kicad_sym", r#"(symbol "TOP" (extends "Mid") (property "Value" "TOP"))"#);
        file("Loop.kicad_sym", r#"(symbol "Loop" (extends "Loop"))"#);
        let dir = root.join("symbols").to_string_lossy().into_owned();
        let libs = discover_libraries_for(None, HostPlatform::Linux, &|k| (k == "KICAD10_SYMBOL_DIR").then(|| dir.clone()), None);
        assert_eq!(libs.iter().find(|l| l.nickname == "Port").map(|l| &l.path), Some(&lib));
        let all = scan_library_file("Port", &lib);
        assert_eq!(all.len(), 4);
        let top = all.iter().find(|s| s.lib_id == "Port:TOP").unwrap();
        assert_eq!((top.pin_count, &top.source_file), (1, &lib));
        assert_eq!((top.footprint.as_str(), top.description.as_str()), ("P:SO-8", "Middle"), "what is left empty is as in the base");
        assert_eq!(all.iter().find(|s| s.name == "Base").unwrap().description, "±12 V, 120 Ω");
        assert_eq!(extract_preview_geometry(&lib, "TOP", 1).unwrap().pins.len(), 1);
        assert_eq!(read_library(&lib, "TOP").unwrap().all("symbol").map(|s| s.arg(0)).collect::<Vec<_>>(), ["TOP", "Mid", "Base"]);
        assert!(read_library(&lib, "Loop").is_ok() && read_library(&lib, "None").is_err() && read_library(&lib, "../symbols/x").is_err());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
