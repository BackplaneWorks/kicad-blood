//! One board snapshot feeds the native viewer and the headless export path.
use super::camera::{OrbitCamera, RenderMode, StudioBackdrop};
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    time::Instant,
};

// Keep the same project identity for the saved and unsaved scene paths.
// Strip Windows verbatim drive/UNC prefixes before converting separators:
// the Blood model resolver treats //?/ as a network share.
fn project_source(path: PathBuf) -> PathBuf {
    crate::engine::agents::strip_verbatim_prefix(path)
}

fn model_directory(parent: &Path, windows: bool) -> Result<String> {
    let raw = parent.to_str().context("Project directory is not UTF-8")?;
    let dir = if windows {
        raw.replace('\\', "/")
    } else {
        raw.to_owned()
    };
    let quoted = crate::editors::sexpr::quote(&dir).compact();
    Ok(quoted[1..quoted.len() - 1].to_owned())
}

#[derive(Clone, Debug, PartialEq)]
pub struct Board3dSummary {
    pub source_path: Option<PathBuf>,
    pub highlight: Option<String>,
    text: Arc<str>,
}
impl Board3dSummary {
    pub fn from_kicad_pcb(path: &Path) -> std::io::Result<Self> {
        Self::from_text_named("", &fs::read_to_string(path)?, Some(path.to_owned()))
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
    }
    pub fn from_kicad_mbasm(path: &Path) -> std::io::Result<Self> {
        Self::from_text_named("", &fs::read_to_string(path)?, Some(path.to_owned()))
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
    }
    pub fn is_multiboard_assembly(&self) -> bool {
        self.text.contains("(kicad_mbasm")
    }
    pub fn from_text(text: &str) -> Result<Self, String> {
        Self::from_text_named("", text, None)
    }
    pub fn from_text_named(
        _name: &str,
        text: &str,
        source_path: Option<PathBuf>,
    ) -> Result<Self, String> {
        if !text.contains("(kicad_pcb") && !text.contains("(kicad_mbasm") {
            return Err("Expected a KiCad PCB or Multi-Board Assembly".into());
        }
        Ok(Self {
            source_path,
            text: text.into(),
            highlight: None,
        })
    }
}

#[derive(Clone, Debug)]
pub struct SexcrandrBridge {
    pub binary: Option<PathBuf>,
}
impl SexcrandrBridge {
    pub fn discover() -> Self {
        let exe = format!("backplane-sexcrandr{}", env::consts::EXE_SUFFIX);
        let binary = env::var_os("BACKPLANE_SEXCRANDR")
            .or_else(|| env::var_os("BACKPLANE_SEXCRANDR_BIN"))
            .map(PathBuf::from)
            .or_else(|| env::current_exe().ok().map(|p| p.with_file_name(exe)))
            .filter(|p| p.is_absolute() && p.is_file());
        Self { binary }
    }
    pub fn is_available(&self) -> bool {
        self.binary.is_some()
    }
    pub(super) fn command(&self) -> Result<Command> {
        let bin = self.binary.as_ref().context(
            "Place backplane-sexcrandr and its support folders beside the app, then retry. For a custom installation, set BACKPLANE_SEXCRANDR to the executable’s absolute path and restart the app.",
        )?;
        let mut cmd = Command::new(bin);
        no_console(&mut cmd);
        cmd.env(
            "SEXCRANDR_ASSETS_DIR",
            bin.with_file_name("sexcrandr-assets"),
        )
        .env_remove("BACKPLANE_SEXCRANDR_EMBED")
        .env_remove("BACKPLANE_STUDIO_LIVE")
        .env_remove("BACKPLANE_STUDIO_COPY");
        Ok(cmd)
    }
}

// Match the host's packaged runtime layouts. Do not let the Python helper
// discover a classic kicad-cli from a project directory or the user's PATH.
fn blood_exporter(renderer: &Path) -> Result<PathBuf> {
    if let Some(path) = env::var_os("KICAD_BLOOD_CLI") {
        let path = std::path::absolute(path)?;
        ensure!(path.is_file(), "Missing Blood exporter {}", path.display());
        return Ok(path);
    }
    let root = env::var_os("BACKPLANE_KICAD_BLOOD").map(PathBuf::from);
    let lib = env::var_os("KICAD_BLOOD_LIB").and_then(|p| std::path::absolute(p).ok());
    let mut dirs = runtime_dirs(
        root.as_deref(),
        lib.as_deref(),
        &env::current_exe()?,
        renderer,
    );
    if let Some(path) = env::var_os("PATH") {
        dirs.extend(env::split_paths(&path).filter(|p| p.is_absolute()));
    }
    find_exporter(dirs).context(
        "Install blood-kicad-cli beside the editor or set KICAD_BLOOD_CLI to its absolute path.",
    )
}

fn runtime_dirs(
    root: Option<&Path>,
    lib: Option<&Path>,
    exe: &Path,
    renderer: &Path,
) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(root) = root.filter(|r| r.is_absolute()) {
        dirs.extend(["build", "bin", "lib", ""].map(|d| root.join(d)));
    }
    if let Some(dir) = lib.and_then(Path::parent) {
        dirs.push(dir.to_owned());
    }
    for dir in [exe, renderer].into_iter().filter_map(Path::parent) {
        dirs.extend([dir.join("kicad-blood"), dir.to_owned()]);
    }
    dirs
}

fn find_exporter(dirs: Vec<PathBuf>) -> Option<PathBuf> {
    let name = format!("blood-kicad-cli{}", env::consts::EXE_SUFFIX);
    dirs.into_iter()
        .map(|d| d.join(&name))
        .find(|p| p.is_file())
}

fn step_mesher(cli: &Path, renderer: &Path) -> Result<PathBuf> {
    if let Some(path) = env::var_os("BACKPLANE_STEP2GLB") {
        let path = std::path::absolute(path)?;
        ensure!(path.is_file(), "Missing STEP mesher {}", path.display());
        return Ok(path);
    }
    let name = format!("backplane-step2glb{}", env::consts::EXE_SUFFIX);
    let mut dirs = Vec::new();
    for base in [Some(cli), Some(renderer), env::current_exe().ok().as_deref()]
        .into_iter()
        .flatten()
    {
        if let Some(dir) = base.parent() {
            dirs.push(dir.to_owned());
        }
    }
    if let Some(path) = env::var_os("PATH") {
        dirs.extend(env::split_paths(&path).filter(|p| p.is_absolute()));
    }
    dirs.into_iter()
        .map(|d| d.join(&name))
        .find(|p| p.is_file())
        .context("Install backplane-step2glb beside the editor or set BACKPLANE_STEP2GLB.")
}

/// The STEP mesher for a CLI that is started without the viewer, looked for in the same places.
pub fn mesher_for(cli: &Path) -> Option<PathBuf> {
    let renderer = SexcrandrBridge::discover().binary;
    step_mesher(cli, renderer.as_deref().unwrap_or(cli)).ok()
}

/// Resolve relative `(schematic ...)` and `(board_instance ... (pcb ...))` paths against
/// `base_dir` so an unsaved `.kicad_mbasm` written to a temp directory finds its child boards.
fn materialize_assembly_text(text: &str, base_dir: &Path) -> String {
    let Ok(mut root) = crate::editors::sexpr::parse(text) else {
        return text.to_owned();
    };
    let resolve_field = |node: &mut crate::editors::sexpr::Sexpr, key: &str| {
        for item in node.items_mut() {
            if item.key() == key {
                let raw = item.arg(0);
                if !raw.is_empty() && !Path::new(&raw).is_absolute() {
                    let abs = project_source(base_dir.join(&raw));
                    let formatted = if cfg!(windows) {
                        abs.to_string_lossy().replace('\\', "/")
                    } else {
                        abs.to_string_lossy().into_owned()
                    };
                    if let Some(slot) = item.items_mut().get_mut(1) {
                        *slot = crate::editors::sexpr::quote(&formatted);
                    }
                }
            }
        }
    };
    resolve_field(&mut root, "schematic");
    for item in root.items_mut() {
        if item.key() == "board_instance" {
            resolve_field(item, "pcb");
        }
    }
    root.to_file()
}

/// Extract `[size_x, size_z]`, `[center_x, center_z]`, and `[y_bot, y_top]` in mm from a binary
/// glTF 2.0 (`.glb`) file's `POSITION` accessors, normalizing `backplane-step2glb`'s
/// `asset.extras` (`unit: "mm"`, `up: "Z"`) into SexyRendr's metres Y-up convention by wrapping
/// the scene root nodes with a transform node while preserving the BIN chunk byte-for-byte.
/// Idempotent on GLBs already wrapped by this function; returns an error on truncated/invalid GLBs
/// or failed rewrites.
fn normalize_glb_and_bounds_mm(glb_path: &Path) -> Result<([f64; 2], [f64; 2], [f64; 2])> {
    let bytes = fs::read(glb_path).with_context(|| format!("Reading GLB {}", glb_path.display()))?;
    ensure!(
        bytes.len() >= 20 && &bytes[0..4] == b"glTF",
        "Invalid or truncated GLB header in {}",
        glb_path.display()
    );
    let version = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
    let declared_len = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
    let json_len = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    ensure!(
        version == 2
            && &bytes[16..20] == b"JSON"
            && declared_len <= bytes.len()
            && 20 + json_len <= declared_len,
        "Truncated or malformed GLB in {}",
        glb_path.display()
    );
    let bin_tail = &bytes[20 + json_len..declared_len];
    if !bin_tail.is_empty() {
        ensure!(
            bin_tail.len() >= 8 && &bin_tail[4..8] == b"BIN\0",
            "Malformed GLB BIN chunk in {}",
            glb_path.display()
        );
        let bin_len = u32::from_le_bytes(bin_tail[0..4].try_into().unwrap()) as usize;
        ensure!(
            8 + bin_len <= bin_tail.len(),
            "Truncated GLB BIN chunk in {}",
            glb_path.display()
        );
    }
    let mut doc: Value = serde_json::from_slice(&bytes[20..20 + json_len])
        .with_context(|| format!("Parsing GLB JSON in {}", glb_path.display()))?;
    let scene_idx = doc["scene"].as_u64().unwrap_or(0) as usize;
    let root_children = doc["scenes"]
        .as_array()
        .and_then(|s| s.get(scene_idx))
        .and_then(|s| s["nodes"].as_array())
        .cloned()
        .unwrap_or_default();
    let existing_wrapper = root_children
        .first()
        .filter(|_| root_children.len() == 1)
        .and_then(Value::as_u64)
        .and_then(|idx| doc["nodes"].as_array()?.get(idx as usize))
        .filter(|n| n["name"].as_str() == Some("sexcrandr_unit_root"));
    let (is_mm, is_z_up, already_wrapped) = if let Some(wrapper) = existing_wrapper {
        (
            wrapper.get("scale").is_some(),
            wrapper.get("rotation").is_some(),
            true,
        )
    } else {
        (
            doc["asset"]["extras"]["unit"]
                .as_str()
                .is_some_and(|u| u.eq_ignore_ascii_case("mm")),
            doc["asset"]["extras"]["up"]
                .as_str()
                .is_some_and(|u| u.eq_ignore_ascii_case("z")),
            false,
        )
    };
    let accessors = doc["accessors"]
        .as_array()
        .context("GLB has no accessors")?;
    let mut indices = Vec::new();
    if let Some(meshes) = doc["meshes"].as_array() {
        for mesh in meshes {
            for prim in mesh["primitives"].as_array().into_iter().flatten() {
                if let Some(idx) = prim["attributes"]["POSITION"].as_u64() {
                    indices.push(idx as usize);
                }
            }
        }
    }
    if indices.is_empty() {
        for (i, acc) in accessors.iter().enumerate() {
            if acc["type"].as_str() == Some("VEC3") {
                indices.push(i);
            }
        }
    }
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    let mut any = false;
    for idx in indices {
        let Some(acc) = accessors.get(idx) else {
            continue;
        };
        let (Some(min), Some(max)) = (acc["min"].as_array(), acc["max"].as_array()) else {
            continue;
        };
        if min.len() < 3 || max.len() < 3 {
            continue;
        }
        for axis in 0..3 {
            let (Some(a), Some(b)) = (min[axis].as_f64(), max[axis].as_f64()) else {
                continue;
            };
            lo[axis] = lo[axis].min(a);
            hi[axis] = hi[axis].max(b);
            any = true;
        }
    }
    ensure!(
        any && lo.iter().chain(hi.iter()).all(|v| v.is_finite()),
        "GLB contains no valid POSITION bounds in {}",
        glb_path.display()
    );
    let to_mm = if is_mm { 1.0 } else { 1000.0 };
    let (min_x, max_x, min_y, max_y, min_z, max_z) = if is_z_up {
        // Z-up (STEP/step2glb) -> Y-up (glTF/SexyRendr): (x, y, z) -> (x, z, -y).
        (
            lo[0] * to_mm,
            hi[0] * to_mm,
            lo[2] * to_mm,
            hi[2] * to_mm,
            -hi[1] * to_mm,
            -lo[1] * to_mm,
        )
    } else {
        (
            lo[0] * to_mm,
            hi[0] * to_mm,
            lo[1] * to_mm,
            hi[1] * to_mm,
            lo[2] * to_mm,
            hi[2] * to_mm,
        )
    };
    if !already_wrapped && (is_mm || is_z_up) && !root_children.is_empty() {
        let mut wrapper = serde_json::Map::new();
        wrapper.insert("name".into(), Value::String("sexcrandr_unit_root".into()));
        wrapper.insert("children".into(), Value::Array(root_children));
        if is_z_up {
            let s = std::f64::consts::FRAC_1_SQRT_2;
            wrapper.insert("rotation".into(), serde_json::json!([-s, 0.0, 0.0, s]));
        }
        if is_mm {
            wrapper.insert("scale".into(), serde_json::json!([0.001, 0.001, 0.001]));
        }
        let nodes = doc["nodes"]
            .as_array_mut()
            .context("GLB has no nodes array")?;
        let wrapper_idx = nodes.len();
        nodes.push(Value::Object(wrapper));
        if let Some(scene) = doc["scenes"].as_array_mut().and_then(|s| s.get_mut(scene_idx)) {
            scene["nodes"] = serde_json::json!([wrapper_idx]);
        }
        if let Some(extras) = doc["asset"]["extras"].as_object_mut() {
            extras.insert("unit".into(), Value::String("m".into()));
            extras.insert("up".into(), Value::String("Y".into()));
        }
        let mut new_json = serde_json::to_vec(&doc)?;
        while new_json.len() % 4 != 0 {
            new_json.push(b' ');
        }
        let total = (20 + new_json.len() + bin_tail.len()) as u32;
        let mut out = Vec::with_capacity(total as usize);
        out.extend_from_slice(b"glTF");
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&total.to_le_bytes());
        out.extend_from_slice(&(new_json.len() as u32).to_le_bytes());
        out.extend_from_slice(b"JSON");
        out.extend_from_slice(&new_json);
        out.extend_from_slice(bin_tail);
        let tmp = glb_path.with_extension("glb.tmp");
        fs::write(&tmp, out).with_context(|| format!("Writing normalized GLB {}", tmp.display()))?;
        fs::rename(&tmp, glb_path)
            .with_context(|| format!("Replacing GLB {}", glb_path.display()))?;
    }
    let size = [(max_x - min_x).max(1.0), (max_z - min_z).max(1.0)];
    let center = [(min_x + max_x) * 0.5, (min_z + max_z) * 0.5];
    let y = [min_y, max_y];
    Ok((size, center, y))
}

fn write_neutral_textures(dir: &Path) -> Result<()> {
    use image::ImageEncoder;
    let encode = |path: PathBuf, rgba: [u8; 4]| -> Result<()> {
        let mut buf = Vec::new();
        image::codecs::png::PngEncoder::new(&mut buf).write_image(
            &rgba,
            1,
            1,
            image::ExtendedColorType::Rgba8,
        )?;
        fs::write(path, buf)?;
        Ok(())
    };
    for name in ["top_basecolor.png", "bot_basecolor.png"] {
        encode(dir.join(name), [128, 128, 128, 255])?;
    }
    for name in ["top_surface.png", "bot_surface.png"] {
        encode(dir.join(name), [0, 128, 0, 255])?;
    }
    for name in ["top_normal.png", "bot_normal.png"] {
        encode(dir.join(name), [128, 128, 255, 255])?;
    }
    Ok(())
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AssemblyCollisionReport {
    pub clean: bool,
    pub summary: String,
    pub collisions: Vec<String>,
    pub pin_alignment: Option<String>,
    pub solid_notes: Vec<String>,
}

/// Run `blood-kicad-cli multiboard export-step --check-collisions` on a `.kicad_mbasm` assembly
/// (supporting unsaved editor buffers via a resolved temp copy).
pub fn check_assembly_collisions(
    board: &Board3dSummary,
    bridge: &SexcrandrBridge,
) -> Result<AssemblyCollisionReport> {
    ensure!(
        board.is_multiboard_assembly(),
        "Expected a .kicad_mbasm multi-board assembly"
    );
    let bin = bridge.command()?.get_program().to_owned();
    let exporter = blood_exporter(Path::new(&bin))?;
    check_assembly_collisions_with(board, &exporter)
}

fn check_assembly_collisions_with(
    board: &Board3dSummary,
    exporter: &Path,
) -> Result<AssemblyCollisionReport> {
    let dir = tempfile::Builder::new().prefix("kicad-mb-chk-").tempdir()?;
    let source = board
        .source_path
        .as_deref()
        .unwrap_or(Path::new("assembly.kicad_mbasm"));
    let source = project_source(std::path::absolute(source)?);
    let saved =
        board.source_path.is_some() && matches_source(&source, &board.text).unwrap_or(false);
    let input = if saved {
        source.clone()
    } else {
        let base = source.parent().unwrap_or(Path::new("."));
        let tmp = dir.path().join("assembly.kicad_mbasm");
        fs::write(&tmp, materialize_assembly_text(&board.text, base))?;
        tmp
    };
    let mut cmd = Command::new(exporter);
    no_console(&mut cmd);
    cmd.env_remove("BLOOD_KICAD_BRIDGE")
        .env("BLOOD_KICAD_NO_BRIDGE", "1")
        .args(["multiboard", "export-step", "--check-collisions"])
        .arg(&input);
    let out = cmd.output().context("Starting multi-board collision check")?;
    let code = out.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    ensure!(
        code == 0 || code == 5,
        "Multi-board collision check failed: {}",
        stderr.trim()
    );
    let mut report = AssemblyCollisionReport {
        clean: code == 0,
        ..Default::default()
    };
    for line in stdout.lines().chain(stderr.lines()) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with("3D Interference Check") && report.summary.is_empty() {
            report.summary = trimmed.to_owned();
        } else if trimmed.starts_with("COLLISION:") {
            report.collisions.push(trimmed.to_owned());
        } else if trimmed.starts_with("3D Mated Pin Alignment:") {
            report.pin_alignment = Some(trimmed.to_owned());
        } else if trimmed.starts_with("OCCT Solid Check:") || trimmed.starts_with("Assembly collision:") {
            report.solid_notes.push(trimmed.to_owned());
        }
    }
    if report.summary.is_empty() {
        report.summary = if report.clean {
            "No collisions detected".into()
        } else {
            format!("{} collision(s) detected", report.collisions.len().max(report.solid_notes.len()))
        };
    }
    Ok(report)
}

fn configure_exporter(cmd: &mut Command, cli: &Path, renderer: &Path) {
    // Desktop can ship the mesher beside Studio, outside the Blood subdirectory.
    if env::var_os("BACKPLANE_STEP2GLB").is_none() {
        let name = format!("backplane-step2glb{}", env::consts::EXE_SUFFIX);
        if let Some(path) = [cli.with_file_name(&name), renderer.with_file_name(&name)]
            .into_iter()
            .find(|p| p.is_file())
        {
            cmd.env("BACKPLANE_STEP2GLB", path);
        }
    }
    cmd.env_remove("BLOOD_KICAD_BRIDGE")
        .env("BACKPLANE_KICAD_CLI", cli)
        .env("KICAD_CLI", cli)
        .arg("--kicad-cli")
        .arg(cli);
}

fn bundled_python(renderer: &Path) -> PathBuf {
    renderer
        .with_file_name("sexcrandr-venv")
        .join(if cfg!(windows) {
            "Scripts/python.exe"
        } else {
            "bin/python"
        })
}

fn prepare_command(renderer: &Path, override_path: Option<PathBuf>) -> Command {
    if let Some(path) = override_path {
        return Command::new(path);
    }
    let python = bundled_python(renderer);
    if python.is_file() {
        return Command::new(python);
    }
    let mut probe = Command::new("uv");
    no_console(&mut probe);
    if probe
        .arg("--version")
        .output()
        .is_ok_and(|out| out.status.success())
    {
        let mut uv = Command::new("uv");
        uv.args([
            "run",
            "--no-project",
            "--with",
            "numpy",
            "--with",
            "pillow",
            "--with",
            "pymupdf",
            "python",
        ]);
        return uv;
    }
    Command::new(if cfg!(windows) {
        "python.exe"
    } else {
        "python3"
    })
}

// CREATE_NO_WINDOW suppresses the spawned process's console, not its SDL window.
fn no_console(_cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        _cmd.creation_flags(0x08000000);
    }
}

/// The renderer reads scene assets lazily. Keep the private directory alive through reload.
pub(super) struct Scene {
    pub manifest: PathBuf,
    pub bridge: SexcrandrBridge,
    pub dir: Arc<tempfile::TempDir>,
    pub snapshot: Option<Arc<PrivateScene>>,
}

// Owned only by this pane and its in-flight loads. The unmarked assets must
// outlive every locator manifest which points into this directory.
pub(super) struct PrivateScene {
    cache: CachedScene,
    manifest: PathBuf,
    pub dir: Arc<tempfile::TempDir>,
}

// Reopening the same saved PCB should not start Python. The companion reports
// the inputs it hashed, including model candidates which did not exist yet.
struct CachedScene {
    source: PathBuf,
    helper: PathBuf,
    exporter: PathBuf,
    text: Arc<str>,
    info: Value,
}

static SCENES: std::sync::Mutex<Vec<Arc<CachedScene>>> = std::sync::Mutex::new(Vec::new());

fn remember(scenes: &mut Vec<Arc<CachedScene>>, entry: Arc<CachedScene>) {
    scenes.retain(|old| old.source != entry.source);
    scenes.push(entry);
    while scenes.len() > 4
        || (scenes.len() > 1
            && scenes.iter().map(|e| e.text.len()).sum::<usize>() > 96 * 1024 * 1024)
    {
        scenes.remove(0);
    }
}

fn stage(line: &str) -> Option<&'static str> {
    let (step, message) = line.strip_prefix("SEXCRANDR_STAGE:")?.split_once(':')?;
    Some(match step {
        "1/5" => "1 of 5 · Building board geometry…",
        "2/5" => "2 of 5 · Preparing components…",
        "3/5" => "3 of 5 · Mapping copper, solder mask and silkscreen…",
        "4/5" if message.contains("cached") => "Loading cached scene…",
        "4/5" => "4 of 5 · Finishing solder joints…",
        _ => return None,
    })
}

impl CachedScene {
    fn valid(&self) -> bool {
        let Some(inputs) = self.info["inputs"].as_object() else {
            return false;
        };
        if inputs.is_empty() {
            return false;
        }
        for (path, stamp) in inputs {
            match fs::metadata(path) {
                Ok(meta) => {
                    let Some(time) = meta
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    else {
                        return false;
                    };
                    if stamp[0].as_u64() != Some(meta.len())
                        || stamp[1].as_u64() != Some(time.as_nanos() as u64)
                    {
                        return false;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound && stamp.is_null() => (),
                _ => return false,
            }
        }
        let Some(scene) = self.info["scene_json"].as_str().map(Path::new) else {
            return false;
        };
        let Some(parent) = scene.parent() else {
            return false;
        };
        scene.is_file()
            && self.info["assets"].as_array().is_some_and(|assets| {
                !assets.is_empty()
                    && assets
                        .iter()
                        .all(|v| v.as_str().is_some_and(|name| parent.join(name).is_file()))
            })
    }
}

// Compare the editor snapshot without allocating another full PCB. Most unsaved
// edits change the length, so they need only the metadata check.
fn matches_source(path: &Path, text: &str) -> std::io::Result<bool> {
    use std::io::Read;
    let mut file = fs::File::open(path)?;
    if file.metadata()?.len() != text.len() as u64 {
        return Ok(false);
    }
    let mut buf = vec![0; 128 * 1024];
    for chunk in text.as_bytes().chunks(buf.len()) {
        file.read_exact(&mut buf[..chunk.len()])?;
        if &buf[..chunk.len()] != chunk {
            return Ok(false);
        }
    }
    Ok(file.read(&mut buf[..1])? == 0)
}

impl Scene {
    pub fn prepare(board: &Board3dSummary, bridge: SexcrandrBridge) -> Result<Self> {
        Self::prepare_with_progress(board, bridge, None, |_| {})
    }

    pub fn prepare_with_progress(
        board: &Board3dSummary,
        bridge: SexcrandrBridge,
        previous: Option<Arc<PrivateScene>>,
        progress: impl Fn(&'static str) + Send,
    ) -> Result<Self> {
        if board.is_multiboard_assembly() {
            let bin = bridge.command()?.get_program().to_owned();
            let exporter = blood_exporter(Path::new(&bin))?;
            let mesher = step_mesher(&exporter, Path::new(&bin))?;
            return Self::prepare_multiboard_assembly_with(
                board, bridge, &exporter, &mesher, progress,
            );
        }
        let dir = Arc::new(tempfile::Builder::new().prefix("kicad-studio-").tempdir()?);
        let bin = bridge.command()?.get_program().to_owned();
        let helper = env::var_os("BACKPLANE_SEXCRANDR_PREP")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                Path::new(&bin)
                    .with_file_name("sexcrandr-py")
                    .join("cli.py")
            });
        ensure!(
            helper.is_file(),
            "Missing SexyRendr scene helper {}",
            helper.display()
        );
        let source = board
            .source_path
            .as_deref()
            .unwrap_or(Path::new("board.kicad_pcb"));
        let source = project_source(std::path::absolute(source)?);
        // Saved boards can reuse the companion's model-aware, content-addressed cache.
        let saved =
            board.source_path.is_some() && matches_source(&source, &board.text).unwrap_or(false);
        let exporter = blood_exporter(Path::new(&bin))?;
        if !saved && let Some(snapshot) = previous {
            let cache = &snapshot.cache;
            if cache.source == source
                && cache.helper == helper
                && cache.exporter == exporter
                && cache.text == board.text
                && cache.valid()
            {
                return Self::from_snapshot(snapshot, bridge, board.highlight.as_deref());
            }
        }
        let pcb = if saved {
            source.clone()
        } else {
            dir.path().join("board.kicad_pcb")
        };
        // Never save the editor's working document to prepare an unsaved revision.
        if !saved {
            let parent = model_directory(
                source.parent().context("Missing project directory")?,
                cfg!(windows),
            )?;
            if board.text.contains("${KIPRJMOD}") {
                fs::write(&pcb, board.text.replace("${KIPRJMOD}", &parent))?;
            } else {
                fs::write(&pcb, board.text.as_bytes())?;
            }
        }
        let cached = SCENES
            .lock()
            .ok()
            .and_then(|slot| slot.iter().find(|e| e.source == source).cloned());
        let hit = cached.filter(|entry| {
            saved
                && entry.source == source
                && entry.helper == helper
                && entry.exporter == exporter
                && entry.text == board.text
                && entry.valid()
        });
        let reused = hit.is_some();
        let info = if let Some(entry) = hit {
            entry.info.clone()
        } else {
            let mut cmd = prepare_command(
                Path::new(&bin),
                env::var_os("BACKPLANE_SEXCRANDR_PYTHON").map(PathBuf::from),
            );
            no_console(&mut cmd);
            cmd.current_dir(dir.path())
                .env("PYTHONDONTWRITEBYTECODE", "1")
                .arg(&helper)
                .arg("prepare")
                .arg("--pcb")
                .arg(&pcb);
            configure_exporter(&mut cmd, &exporter, Path::new(&bin));
            use std::{
                io::{BufRead, BufReader},
                process::Stdio,
            };
            let mut child = cmd
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .context("Starting SexyRendr scene preparation")?;
            let stderr = child.stderr.take().unwrap();
            // Read both pipes concurrently. Ignore unrelated diagnostics on success.
            let (out, detail) = std::thread::scope(|scope| {
                let reader = scope.spawn(move || {
                    let mut detail = None;
                    for line in BufReader::new(stderr).split(b'\n').map_while(Result::ok) {
                        let line = String::from_utf8_lossy(&line);
                        if let Some(message) = stage(&line) {
                            progress(message);
                        } else if !line.trim().is_empty() {
                            detail = Some(line.into_owned());
                        }
                    }
                    detail
                });
                (child.wait_with_output(), reader.join().unwrap_or_default())
            });
            let out = out?;
            ensure!(
                out.status.success(),
                "{}",
                detail.as_deref().unwrap_or("Scene preparation failed")
            );
            serde_json::from_slice::<Value>(&out.stdout)?
        };
        let manifest = PathBuf::from(
            info["scene_json"]
                .as_str()
                .context("Missing scene manifest")?,
        )
        .canonicalize()?;
        if saved {
            ensure!(
                // A cache hit already checked both the bytes and the input stamps.
                // Recheck after the external helper, which may take many seconds.
                reused || matches_source(&source, &board.text)?,
                "Board changed during scene preparation"
            );
            ensure!(
                manifest.starts_with(
                    source
                        .canonicalize()?
                        .parent()
                        .unwrap()
                        .join(".kicad-mcp/sexcrandr")
                ),
                "Unexpected cache path"
            );
            if let Ok(mut slot) = SCENES.lock() {
                remember(
                    &mut slot,
                    Arc::new(CachedScene {
                        source,
                        helper,
                        exporter,
                        text: board.text.clone(),
                        info,
                    }),
                );
            }
            if let Some(reference) = &board.highlight {
                // Copy only the texture being marked. Keep the shared cache immutable,
                // including when two panes cross-probe different parts of the same PCB.
                let data: Value = serde_json::from_slice(&fs::read(&manifest)?)?;
                let manifest =
                    probe_scene(data, manifest.parent().unwrap(), dir.path(), reference)?;
                return Ok(Self {
                    manifest,
                    bridge,
                    snapshot: None,
                    dir,
                });
            }
            return Ok(Self {
                manifest,
                bridge,
                snapshot: None,
                dir,
            });
        }
        ensure!(
            manifest.starts_with(dir.path().canonicalize()?),
            "Invalid scene directory"
        );
        let mut data: Value = serde_json::from_slice(&fs::read(&manifest)?)?;
        // The native load command preserves the live camera when pcb_file is stable.
        data["pcb_file"] = Value::String(source.to_string_lossy().into_owned());
        fs::write(&manifest, serde_json::to_vec(&data)?)?;
        let snapshot = Arc::new(PrivateScene {
            cache: CachedScene {
                source,
                helper,
                exporter,
                text: board.text.clone(),
                info,
            },
            manifest,
            dir,
        });
        Self::from_snapshot(snapshot, bridge, board.highlight.as_deref())
    }

    fn prepare_multiboard_assembly_with(
        board: &Board3dSummary,
        bridge: SexcrandrBridge,
        exporter: &Path,
        mesher: &Path,
        progress: impl Fn(&'static str) + Send,
    ) -> Result<Self> {
        let dir = Arc::new(tempfile::Builder::new().prefix("kicad-mb3d-").tempdir()?);
        let source = board
            .source_path
            .as_deref()
            .unwrap_or(Path::new("assembly.kicad_mbasm"));
        let source = project_source(std::path::absolute(source)?);
        let saved =
            board.source_path.is_some() && matches_source(&source, &board.text).unwrap_or(false);
        let input = if saved {
            source.clone()
        } else {
            let base = source.parent().unwrap_or(Path::new("."));
            let tmp = dir.path().join("assembly.kicad_mbasm");
            fs::write(&tmp, materialize_assembly_text(&board.text, base))?;
            tmp
        };

        progress("1 of 3 · Exporting multi-board STEP assembly…");
        let step_path = dir.path().join("assembly.step");
        let mut export = Command::new(exporter);
        no_console(&mut export);
        export
            .env_remove("BLOOD_KICAD_BRIDGE")
            .env("BLOOD_KICAD_NO_BRIDGE", "1")
            .args(["multiboard", "export-step", "-o"])
            .arg(&step_path)
            .arg(&input);
        let export_out = export
            .output()
            .context("Starting multi-board STEP export")?;
        ensure!(
            export_out.status.success() && step_path.is_file(),
            "Multi-board STEP export failed: {}",
            String::from_utf8_lossy(&export_out.stderr).trim()
        );

        progress("2 of 3 · Meshing 3D assembly geometry…");
        let glb_path = dir.path().join("components.glb");
        let mut mesh = Command::new(mesher);
        no_console(&mut mesh);
        mesh.arg(&step_path)
            .arg(&glb_path)
            .args(["--linear", "0.002", "--relative", "--angular", "0.2"]);
        let mesh_out = mesh.output().context("Starting STEP-to-GLB mesher")?;
        ensure!(
            mesh_out.status.success() && glb_path.is_file(),
            "Multi-board STEP meshing failed: {}",
            String::from_utf8_lossy(&mesh_out.stderr).trim()
        );

        progress("3 of 3 · Building 3D scene manifest…");
        let (size, center, y) = normalize_glb_and_bounds_mm(&glb_path)?;
        write_neutral_textures(dir.path())?;
        let manifest = dir.path().join("scene.json");
        let doc = serde_json::json!({
            "schema_version": 1,
            "pcb_file": source.to_string_lossy(),
            "board_size_mm": size,
            "board_center_mm": center,
            "board_y_mm": y,
            "layer_count": 0,
            "components": [],
            "assets": {
                "board_glb": "board.glb",
                "components_glb": "components.glb",
                "solder_glb": "solder.glb",
                "top_basecolor": "top_basecolor.png",
                "bot_basecolor": "bot_basecolor.png",
                "top_surface": "top_surface.png",
                "bot_surface": "bot_surface.png",
                "top_normal": "top_normal.png",
                "bot_normal": "bot_normal.png",
            }
        });
        fs::write(&manifest, serde_json::to_vec_pretty(&doc)?)?;
        Ok(Self {
            manifest,
            bridge,
            dir,
            snapshot: None,
        })
    }

    fn from_snapshot(
        snapshot: Arc<PrivateScene>,
        bridge: SexcrandrBridge,
        reference: Option<&str>,
    ) -> Result<Self> {
        let (manifest, dir) = if let Some(reference) = reference {
            let dir = Arc::new(
                tempfile::Builder::new()
                    .prefix("kicad-locator-")
                    .tempdir()?,
            );
            let data = serde_json::from_slice(&fs::read(&snapshot.manifest)?)?;
            let manifest = probe_scene(
                data,
                snapshot.manifest.parent().unwrap(),
                dir.path(),
                reference,
            )?;
            (manifest, dir)
        } else {
            (snapshot.manifest.clone(), snapshot.dir.clone())
        };
        Ok(Self {
            manifest,
            bridge,
            dir,
            snapshot: Some(snapshot),
        })
    }
}

fn probe_scene(mut data: Value, cache: &Path, dir: &Path, reference: &str) -> Result<PathBuf> {
    let Some(part) = data["components"]
        .as_array()
        .and_then(|a| a.iter().find(|c| c["ref"] == reference))
    else {
        return Ok(cache.join("scene.json"));
    };
    let face = if part["layer"] == "B.Cu" {
        "bot_basecolor"
    } else {
        "top_basecolor"
    };
    for (key, name) in data["assets"]
        .as_object_mut()
        .context("Missing scene assets")?
    {
        let file = name.as_str().context("Invalid asset name")?;
        ensure!(
            Path::new(file).file_name().and_then(|p| p.to_str()) == Some(file),
            "Invalid scene asset path"
        );
        let src = cache.join(file).canonicalize()?;
        ensure!(src.starts_with(cache), "Scene asset outside cache");
        if key == face {
            let dest = dir.join(format!("{face}.png"));
            fs::copy(src, &dest)?;
            *name = Value::String(dest.to_string_lossy().into_owned());
        } else {
            *name = Value::String(src.to_string_lossy().into_owned());
        }
    }
    highlight(&data, dir, reference)?;
    let manifest = dir.join("scene.json");
    fs::write(&manifest, serde_json::to_vec(&data)?)?;
    Ok(manifest)
}

// Draw a locator on the private board texture, so it follows the real board through
// rotation, perspective and flip. The source PCB and shared assets remain unchanged.
fn highlight(scene: &Value, dir: &Path, reference: &str) -> Result<()> {
    let Some(part) = scene["components"]
        .as_array()
        .and_then(|a| a.iter().find(|c| c["ref"] == reference))
    else {
        return Ok(());
    };
    let Some(bb) = part["bbox_mm"].as_array().filter(|b| b.len() == 4) else {
        return Ok(());
    };
    let side = if part["layer"] == "B.Cu" {
        "bot"
    } else {
        "top"
    };
    let path = dir.join(format!("{side}_basecolor.png"));
    let mut img = image::open(&path)?.into_rgba8();
    let scale = scene["textures"]["mm_per_px"]
        .as_f64()
        .context("Missing texture scale")?;
    ensure!(scale.is_finite() && scale > 0., "Invalid texture scale");
    let mut edges = [0; 4];
    for i in 0..4 {
        let delta = bb[i].as_f64().context("Invalid component bounds")?
            - scene["board_bbox_mm"][i % 2]
                .as_f64()
                .context("Invalid board bounds")?;
        edges[i] = ((delta + if i < 2 { -0.42 } else { 0.42 }) / scale)
            .round()
            .clamp(-100000., 100000.) as i32;
    }
    let [l, t, r, b] = edges;
    let stroke = (0.2 / scale).ceil().clamp(1., 128.) as i32;
    for y in t.max(0)..=b.min(img.height() as i32 - 1) {
        for x in l.max(0)..=r.min(img.width() as i32 - 1) {
            if (x - l).min(r - x).min(y - t).min(b - y) < stroke {
                img.put_pixel(x as u32, y as u32, image::Rgba([255, 170, 0, 255]));
            }
        }
    }
    img.save(path)?;
    Ok(())
}

/// Request parameters for rendering a 3D frame.
#[derive(Debug, Clone)]
pub struct RenderRequest {
    pub width: u32,
    pub height: u32,
    pub camera: OrbitCamera,
    pub studio: StudioBackdrop,
    pub mode: RenderMode,
    pub samples: u32,
    pub scene_json: Option<PathBuf>,
}

/// Metadata returned by programmatic 3D PNG capture (for 10x IPC and Export -> 3D Render).
#[derive(Debug, Clone)]
pub struct CaptureReport {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub elapsed_ms: f64,
    pub backend: &'static str,
}

pub fn capture_3d_png(
    board: &Board3dSummary,
    bridge: &SexcrandrBridge,
    req: &RenderRequest,
    out: &Path,
) -> Result<CaptureReport, String> {
    (|| -> Result<_> {
        let start = Instant::now();
        ensure!(req.width > 0 && req.height > 0, "Invalid PNG dimensions");
        let prepared;
        let scene = match &req.scene_json {
            Some(p) => p,
            None => {
                prepared = Scene::prepare(board, bridge.clone())?;
                &prepared.manifest
            }
        };
        let tmp = tempfile::tempdir()?;
        let png = tmp.path().join("capture.png");
        let mut cmd = bridge.command()?;
        cmd.arg("--scene")
            .arg(scene)
            .args(["--headless", "--out"])
            .arg(&png)
            .args([
                "--width",
                &req.width.to_string(),
                "--height",
                &req.height.to_string(),
                "--studio",
                req.studio.cli_name(),
                "--samples",
                &req.samples.clamp(1, 256).to_string(),
            ]);
        if let Some(shot) = req.camera.shot {
            cmd.args(["--shot", shot.cli_name()]);
        } else {
            cmd.args([
                "--yaw",
                &req.camera.yaw_deg.to_string(),
                "--pitch",
                &req.camera.pitch_deg.to_string(),
            ]);
        }
        if req.mode == RenderMode::SexcrandrPathTrace {
            cmd.args(["--pathtrace", "--oidn"]);
        }
        let result = cmd.output()?;
        ensure!(
            result.status.success(),
            "SexyRendr failed: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        let (width, height) = image::image_dimensions(&png)?;
        if let Some(dir) = out.parent() {
            fs::create_dir_all(dir)?;
        }
        fs::copy(png, out)?;
        Ok(CaptureReport {
            path: out.into(),
            width,
            height,
            elapsed_ms: start.elapsed().as_secs_f64() * 1000.,
            backend: "SexyRendr",
        })
    })()
    .map_err(|e| format!("{e:#}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn multiboard_summary_accepts_kicad_mbasm_and_resolves_relative_paths() {
        let raw = r#"(kicad_mbasm
  (version 20261208)
  (name "stack")
  (schematic "system.kicad_mbsch")
  (board_instance "main"
    (pcb "motherboard/main.kicad_pcb")
    (translation 0 0 0)
    (rotation 0 0 0))
)"#;
        let summary =
            Board3dSummary::from_text_named("stack", raw, Some(PathBuf::from("/proj/stack.kicad_mbasm")))
                .unwrap();
        assert!(summary.is_multiboard_assembly());
        let materialized = materialize_assembly_text(raw, Path::new("/proj"));
        assert!(materialized.contains("/proj/system.kicad_mbsch"));
        assert!(materialized.contains("/proj/motherboard/main.kicad_pcb"));
    }

    #[test]
    fn glb_bounds_mm_handles_standard_metres_and_step2glb_mm_z_up() {
        let dir = tempfile::tempdir().unwrap();
        let write_glb = |path: &Path, doc: Value| {
            let mut json_bytes = doc.to_string().into_bytes();
            while json_bytes.len() % 4 != 0 {
                json_bytes.push(b' ');
            }
            let total = (20 + json_bytes.len()) as u32;
            let mut out = Vec::with_capacity(total as usize);
            out.extend_from_slice(b"glTF");
            out.extend_from_slice(&2u32.to_le_bytes());
            out.extend_from_slice(&total.to_le_bytes());
            out.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
            out.extend_from_slice(b"JSON");
            out.extend_from_slice(&json_bytes);
            fs::write(path, out).unwrap();
        };

        // 1. Standard glTF (metres, Y-up)
        let std_glb = dir.path().join("std.glb");
        write_glb(
            &std_glb,
            serde_json::json!({
                "asset": {"version": "2.0"},
                "meshes": [{"primitives": [{"attributes": {"POSITION": 0}}]}],
                "accessors": [{
                    "type": "VEC3",
                    "min": [-0.04, 0.0, -0.025],
                    "max": [0.06, 0.012, 0.025]
                }],
                "nodes": [{"mesh": 0}],
                "scenes": [{"nodes": [0]}],
                "scene": 0
            }),
        );
        let (size, center, y) = normalize_glb_and_bounds_mm(&std_glb).unwrap();
        assert!((size[0] - 100.0).abs() < 1e-6);
        assert!((size[1] - 50.0).abs() < 1e-6);
        assert!((center[0] - 10.0).abs() < 1e-6);
        assert!((center[1] - 0.0).abs() < 1e-6);
        assert!((y[0] - 0.0).abs() < 1e-6);
        assert!((y[1] - 12.0).abs() < 1e-6);

        // 2. backplane-step2glb output (raw mm, Z-up with asset.extras)
        let mm_glb = dir.path().join("step2glb.glb");
        write_glb(
            &mm_glb,
            serde_json::json!({
                "asset": {"version": "2.0", "extras": {"unit": "mm", "up": "Z"}},
                "meshes": [{"primitives": [{"attributes": {"POSITION": 0}}]}],
                "accessors": [{
                    "type": "VEC3",
                    "min": [0.0, 0.0, 0.0],
                    "max": [100.0, 80.0, 1.6]
                }],
                "nodes": [{"name": "plate", "mesh": 0}],
                "scenes": [{"nodes": [0]}],
                "scene": 0
            }),
        );
        let (size, center, y) = normalize_glb_and_bounds_mm(&mm_glb).unwrap();
        assert!((size[0] - 100.0).abs() < 1e-6);
        assert!((size[1] - 80.0).abs() < 1e-6);
        assert!((center[0] - 50.0).abs() < 1e-6);
        assert!((center[1] - (-40.0)).abs() < 1e-6);
        assert!((y[0] - 0.0).abs() < 1e-6);
        assert!((y[1] - 1.6).abs() < 1e-6);

        // Verify GLB root node was wrapped with -90 deg X rotation and 0.001 scale.
        let bytes = fs::read(&mm_glb).unwrap();
        let json_len = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
        let patched: Value = serde_json::from_slice(&bytes[20..20 + json_len]).unwrap();
        assert_eq!(patched["scenes"][0]["nodes"], serde_json::json!([1]));
        assert_eq!(patched["nodes"][1]["children"], serde_json::json!([0]));
        assert_eq!(patched["nodes"][1]["scale"], serde_json::json!([0.001, 0.001, 0.001]));
        assert_eq!(patched["asset"]["extras"]["unit"], "m");
        assert_eq!(patched["asset"]["extras"]["up"], "Y");

        // Re-running on an already-normalized GLB is idempotent (same mm bounds, no second wrapper).
        let (size2, center2, y2) = normalize_glb_and_bounds_mm(&mm_glb).unwrap();
        assert!((size2[0] - 100.0).abs() < 1e-6);
        assert!((size2[1] - 80.0).abs() < 1e-6);
        assert!((center2[0] - 50.0).abs() < 1e-6);
        assert!((center2[1] - (-40.0)).abs() < 1e-6);
        assert!((y2[0] - 0.0).abs() < 1e-6);
        assert!((y2[1] - 1.6).abs() < 1e-6);
        let bytes2 = fs::read(&mm_glb).unwrap();
        let json_len2 = u32::from_le_bytes(bytes2[12..16].try_into().unwrap()) as usize;
        let patched2: Value = serde_json::from_slice(&bytes2[20..20 + json_len2]).unwrap();
        assert_eq!(patched2["scenes"][0]["nodes"], serde_json::json!([1]));
        assert_eq!(patched2["nodes"].as_array().unwrap().len(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn multiboard_scene_prepare_and_collision_check_with_standin_tools() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let exporter = dir.path().join("blood-kicad-cli");
        let mesher = dir.path().join("backplane-step2glb");
        let renderer = dir.path().join("backplane-sexcrandr");
        fs::write(&renderer, "#!/bin/sh\nexit 0\n").unwrap();
        fs::write(
            &exporter,
            r#"#!/bin/sh
if [ "$1" = "multiboard" ] && [ "$2" = "export-step" ]; then
  if [ "$3" = "--check-collisions" ]; then
    printf '3D Interference Check (stack): 1 component collision(s)\n'
    printf '  COLLISION: main:U1 <-> mez:J1 (clearance=-0.4 mm)\n'
    printf '3D Mated Pin Alignment: 8/8 pins aligned (max lateral error=0.05 mm)\n'
    exit 5
  fi
  if [ "$3" = "-o" ]; then
    printf 'ISO-10303-21;\nEND-ISO-10303-21;\n' > "$4"
    exit 0
  fi
fi
exit 2
"#,
        )
        .unwrap();
        fs::write(
            &mesher,
            r#"#!/bin/sh
python3 - "$2" <<'PY'
import json, struct, sys
j = json.dumps({"asset":{"version":"2.0","extras":{"unit":"mm","up":"Z"}},"meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],"accessors":[{"type":"VEC3","min":[-20.0,-10.0,0.0],"max":[30.0,15.0,8.0]}],"nodes":[{"name":"asm","mesh":0}],"scenes":[{"nodes":[0]}],"scene":0}).encode()
j += b' ' * ((4 - len(j) % 4) % 4)
open(sys.argv[1], "wb").write(b"glTF" + struct.pack("<III", 2, 20 + len(j), len(j)) + b"JSON" + j)
PY
"#,
        )
        .unwrap();
        for p in [&exporter, &mesher, &renderer] {
            fs::set_permissions(p, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let mbasm = dir.path().join("stack.kicad_mbasm");
        let text = r#"(kicad_mbasm (version 20261208) (name "stack") (board_instance "main" (pcb "sub/main.kicad_pcb")))"#;
        let summary = Board3dSummary::from_text_named("stack", text, Some(mbasm)).unwrap();
        let bridge = SexcrandrBridge { binary: Some(renderer) };

        let scene = Scene::prepare_multiboard_assembly_with(
            &summary,
            bridge,
            &exporter,
            &mesher,
            |_| {},
        )
        .unwrap();
        let manifest: Value = serde_json::from_slice(&fs::read(&scene.manifest).unwrap()).unwrap();
        assert_eq!(manifest["assets"]["components_glb"], "components.glb");
        assert!(scene.manifest.with_file_name("components.glb").is_file());
        assert!(scene.manifest.with_file_name("top_basecolor.png").is_file());
        assert!((manifest["board_size_mm"][0].as_f64().unwrap() - 50.0).abs() < 1e-6);
        assert!((manifest["board_size_mm"][1].as_f64().unwrap() - 25.0).abs() < 1e-6);
        assert!((manifest["board_y_mm"][1].as_f64().unwrap() - 8.0).abs() < 1e-6);

        let report = check_assembly_collisions_with(&summary, &exporter).unwrap();
        assert!(!report.clean);
        assert_eq!(report.collisions.len(), 1);
        assert!(report.collisions[0].contains("main:U1 <-> mez:J1"));
        assert_eq!(
            report.pin_alignment.as_deref(),
            Some("3D Mated Pin Alignment: 8/8 pins aligned (max lateral error=0.05 mm)")
        );

        // Truncated GLB from a mesher that exits 0 must fail before creating scene.json.
        let bad_mesher = dir.path().join("bad-step2glb");
        fs::write(&bad_mesher, "#!/bin/sh\nprintf 'glTF\\x02\\x00\\x00\\x00\\x99\\x00\\x00\\x00' > \"$2\"\nexit 0\n").unwrap();
        fs::set_permissions(&bad_mesher, fs::Permissions::from_mode(0o755)).unwrap();
        let bad_bridge = SexcrandrBridge { binary: Some(dir.path().join("backplane-sexcrandr")) };
        let err = Scene::prepare_multiboard_assembly_with(
            &summary,
            bad_bridge,
            &exporter,
            &bad_mesher,
            |_| {},
        )
        .err()
        .expect("truncated GLB must fail scene preparation");
        assert!(
            err.to_string().contains("Invalid or truncated GLB") || err.to_string().contains("Truncated"),
            "unexpected error: {err:#}"
        );
    }

    #[test]
    fn model_paths_keep_local_and_network_roots() {
        for (raw, expected) in [
            (r"\\?\C:\測試 board\3d", "C:/測試 board/3d"),
            (r"\\?\UNC\server\share\Ω", "//server/share/Ω"),
            (r"C:\plain", "C:/plain"),
        ] {
            let dir = project_source(PathBuf::from(raw));
            assert_eq!(model_directory(&dir, true).unwrap(), expected);
        }
        let unix = Path::new(r#"/board/"version"\local"#);
        assert_eq!(
            model_directory(unix, false).unwrap(),
            r#"/board/\"version\"\\local"#
        );
    }

    #[test]
    fn packaged_interpreter_precedes_path_and_respects_override() {
        let root = tempfile::tempdir().unwrap();
        let renderer = root.path().join("Studio Tools/backplane-sexcrandr");
        let bundled = bundled_python(&renderer);
        fs::create_dir_all(bundled.parent().unwrap()).unwrap();
        fs::write(&bundled, []).unwrap();
        assert_eq!(prepare_command(&renderer, None).get_program(), bundled);
        let custom = root.path().join("custom python");
        assert_eq!(
            prepare_command(&renderer, Some(custom.clone())).get_program(),
            custom
        );
    }

    #[test]
    fn packaged_runtime_prefers_configured_blood_and_ignores_classic_cli() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let exe = root.join("app");
        let dirs = || runtime_dirs(Some(root), None, &exe, &exe);
        fs::write(
            root.join(format!("kicad-cli{}", env::consts::EXE_SUFFIX)),
            [],
        )
        .unwrap();
        assert!(find_exporter(dirs()).is_none());
        for sub in ["kicad-blood", "bin", "build"] {
            let dir = root.join(sub);
            fs::create_dir(&dir).unwrap();
            let cli = dir.join(format!("blood-kicad-cli{}", env::consts::EXE_SUFFIX));
            fs::write(&cli, []).unwrap();
            assert_eq!(find_exporter(dirs()), Some(cli));
        }
    }

    #[test]
    fn blood_exporter_overrides_helper_discovery_without_classic_bridge() {
        let path = Path::new("tools with spaces/blood-kicad-cli");
        let mut cmd = Command::new("python");
        cmd.env("BACKPLANE_KICAD_CLI", "classic")
            .env("BLOOD_KICAD_BRIDGE", "classic");
        configure_exporter(&mut cmd, path, Path::new("studio"));
        for name in ["BACKPLANE_KICAD_CLI", "KICAD_CLI"] {
            assert!(
                cmd.get_envs()
                    .any(|(key, value)| key == name && value == Some(path.as_os_str()))
            );
        }
        assert!(
            !cmd.get_envs()
                .any(|(key, value)| key == "BLOOD_KICAD_BRIDGE" && value.is_some())
        );
        assert_eq!(cmd.get_args().last(), Some(path.as_os_str()));
    }

    #[test]
    fn progress_distinguishes_cache_hits_and_diagnostics() {
        assert_eq!(
            stage("SEXCRANDR_STAGE:4/5:Loaded cached PCB scene..."),
            Some("Loading cached scene…")
        );
        assert!(
            stage("SEXCRANDR_STAGE:2/5:Export")
                .unwrap()
                .contains("components")
        );
        assert_eq!(stage("Error: export failed"), None);
    }

    #[test]
    fn cache_evicts_oldest_and_replaces_reopened_board() {
        let mut scenes = vec![];
        for name in ["a", "b", "c", "d", "a", "e"] {
            remember(
                &mut scenes,
                Arc::new(CachedScene {
                    source: name.into(),
                    helper: "cli.py".into(),
                    exporter: "blood-kicad-cli".into(),
                    text: "".into(),
                    info: Value::Null,
                }),
            );
        }
        assert_eq!(scenes.len(), 4);
        assert_eq!(scenes[0].source, Path::new("c"));
        assert_eq!(scenes[2].source, Path::new("a"));
    }
    #[test]
    fn unavailable_never_generates_a_placeholder() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("still.png");
        let board = Board3dSummary::from_text("(kicad_pcb)").unwrap();
        let request = RenderRequest {
            width: 128,
            height: 128,
            camera: Default::default(),
            studio: StudioBackdrop::Dark,
            mode: RenderMode::SexcrandrRealtime,
            samples: 1,
            scene_json: None,
        };
        assert!(
            capture_3d_png(&board, &SexcrandrBridge { binary: None }, &request, &out)
                .unwrap_err()
                .contains("BACKPLANE_SEXCRANDR")
        );
        assert!(!out.exists());
    }
    #[test]
    fn source_match_checks_length_and_late_edits() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("snapshot");
        let mut text = "A".repeat(256 * 1024);
        fs::write(&path, &text).unwrap();
        assert!(matches_source(&path, &text).unwrap());
        text.push('B');
        assert!(!matches_source(&path, &text).unwrap());
        fs::write(&path, &text).unwrap();
        assert!(matches_source(&path, &text).unwrap());
        text.pop();
        text.push('C');
        assert!(!matches_source(&path, &text).unwrap());
    }

    #[test]
    fn scene_cache_invalidates_when_model_appears_or_asset_disappears() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("scene.json");
        let model = dir.path().join("component.step");
        let asset = dir.path().join("top.png");
        fs::write(&file, "{}").unwrap();
        fs::write(&asset, "asset").unwrap();
        let cached = CachedScene {
            source: PathBuf::new(),
            helper: PathBuf::new(),
            exporter: "blood-kicad-cli".into(),
            text: "board".into(),
            info: serde_json::json!({"scene_json":file,"inputs":{(model.to_str().unwrap()):null},"assets":["top.png"]}),
        };
        assert!(cached.valid());
        fs::write(&model, "new model").unwrap();
        assert!(!cached.valid());
        fs::remove_file(model).unwrap();
        fs::remove_file(asset).unwrap();
        assert!(!cached.valid());
    }

    #[test]
    fn probe_leaves_cached_texture_unchanged() {
        let cache = tempfile::tempdir().unwrap();
        let output = tempfile::tempdir().unwrap();
        let file = cache.path().join("top_basecolor.png");
        image::RgbaImage::new(100, 100).save(&file).unwrap();
        let original = fs::read(&file).unwrap();
        let scene = serde_json::json!({"assets":{"top_basecolor":"top_basecolor.png"},"components":[{"ref":"U1","bbox_mm":[12,23,14,24]}],"board_bbox_mm":[10,20,20,30],"textures":{"mm_per_px":0.1}});
        let manifest = probe_scene(
            scene,
            &cache.path().canonicalize().unwrap(),
            output.path(),
            "U1",
        )
        .unwrap();
        let data: Value = serde_json::from_slice(&fs::read(manifest).unwrap()).unwrap();
        assert_ne!(
            fs::read(data["assets"]["top_basecolor"].as_str().unwrap()).unwrap(),
            original
        );
        assert_eq!(fs::read(file).unwrap(), original);
    }
    #[test]
    fn private_locator_keeps_geometry_alive_without_marking_the_original() {
        let dir = Arc::new(tempfile::tempdir().unwrap());
        let root = dir.path().canonicalize().unwrap();
        let manifest = root.join("scene.json");
        let file = root.join("top_basecolor.png");
        image::RgbaImage::new(100, 100).save(&file).unwrap();
        let original = fs::read(&file).unwrap();
        fs::write(
            &manifest,
            serde_json::json!({
                "assets":{"top_basecolor":"top_basecolor.png"},
                "components":[{"ref":"U1","bbox_mm":[12,23,14,24]}],
                "board_bbox_mm":[10,20,20,30],"textures":{"mm_per_px":0.1}
            })
            .to_string(),
        )
        .unwrap();
        let snapshot = Arc::new(PrivateScene {
            cache: CachedScene {
                source: "layout".into(),
                helper: "cli.py".into(),
                exporter: "blood-kicad-cli".into(),
                text: "".into(),
                info: Value::Null,
            },
            manifest: manifest.clone(),
            dir,
        });
        let bridge = SexcrandrBridge { binary: None };
        let marked = Scene::from_snapshot(snapshot, bridge.clone(), Some("U1")).unwrap();
        assert_ne!(marked.manifest, manifest);
        assert_ne!(
            fs::read(marked.dir.path().join("top_basecolor.png")).unwrap(),
            original
        );
        let clear = Scene::from_snapshot(marked.snapshot.clone().unwrap(), bridge, None).unwrap();
        drop(marked);
        assert_eq!(clear.manifest, manifest);
        assert_eq!(fs::read(file).unwrap(), original);
        drop(clear);
        assert!(!root.exists());
    }

    #[test]
    fn locator_uses_mm_and_board_origin() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("top_basecolor.png");
        image::RgbaImage::new(100, 100).save(&file).unwrap();
        let scene = serde_json::json!({"components":[{"ref":"U1","bbox_mm":[12,23,14,24]}],"board_bbox_mm":[10,20,20,30],"textures":{"mm_per_px":0.1}});
        highlight(&scene, dir.path(), "U1").unwrap();
        let img = image::open(file).unwrap().into_rgba8();
        assert_eq!(img.get_pixel(16, 30).0, [255, 170, 0, 255]);
        assert_eq!(img.get_pixel(30, 35).0, [0; 4]);
    }
}

#[cfg(test)]
#[test]
#[ignore = "Requires the SexyRendr bundle, Blood CLI and KB_TEST_BOARD"]
fn studio_reopen_timing() {
    let path = PathBuf::from(env::var_os("KB_TEST_BOARD").unwrap());
    let board = Board3dSummary::from_kicad_pcb(&path).unwrap();
    let bridge = SexcrandrBridge::discover();
    let start = Instant::now();
    let first = Scene::prepare(&board, bridge.clone()).unwrap();
    eprintln!("Initial preparation: {:?}", start.elapsed());
    let mut times = Vec::new();
    for _ in 0..7 {
        let start = Instant::now();
        let next = Scene::prepare(&board, bridge.clone()).unwrap();
        times.push(start.elapsed());
        assert_eq!(first.manifest, next.manifest);
    }
    times.sort();
    eprintln!("Reopen median: {:?}", times[3]);
    assert!(
        SCENES
            .lock()
            .unwrap()
            .iter()
            .any(|s| s.source == path && s.valid())
    );
}

#[cfg(test)]
#[test]
#[ignore = "Requires the SexyRendr bundle, Blood CLI and KB_TEST_BOARD with a component"]
fn studio_unsaved_probe() {
    let path = PathBuf::from(env::var_os("KB_TEST_BOARD").unwrap());
    let mut board = Board3dSummary::from_kicad_pcb(&path).unwrap();
    board.source_path = Some(path.with_file_name("studio-private-test.kicad_pcb"));
    assert!(!board.source_path.as_ref().unwrap().exists());
    let bridge = SexcrandrBridge::discover();
    let start = Instant::now();
    let first = Scene::prepare(&board, bridge.clone()).unwrap();
    eprintln!("Private preparation: {:?}", start.elapsed());
    let data: Value = serde_json::from_slice(&fs::read(&first.manifest).unwrap()).unwrap();
    board.highlight = Some(data["components"][0]["ref"].as_str().unwrap().to_owned());
    let snapshot = first.snapshot.clone().unwrap();
    assert!(snapshot.cache.valid());
    let start = Instant::now();
    let marked =
        Scene::prepare_with_progress(&board, bridge.clone(), first.snapshot.clone(), |_| {})
            .unwrap();
    eprintln!("Private probe: {:?}", start.elapsed());
    assert!(Arc::ptr_eq(marked.snapshot.as_ref().unwrap(), &snapshot));
    assert_ne!(first.manifest, marked.manifest);
    board.highlight = None;
    let start = Instant::now();
    let clear =
        Scene::prepare_with_progress(&board, bridge, marked.snapshot.clone(), |_| {}).unwrap();
    eprintln!("Clear probe: {:?}", start.elapsed());
    assert_eq!(clear.manifest, first.manifest);
    assert!(!board.source_path.unwrap().exists());
}

#[cfg(test)]
#[test]
#[ignore = "Requires the SexyRendr bundle, a GPU and KB_TEST_BOARD"]
fn native_png_capture() {
    let path = PathBuf::from(env::var_os("KB_TEST_BOARD").unwrap());
    let board = Board3dSummary::from_kicad_pcb(&path).unwrap();
    let bridge = SexcrandrBridge::discover();
    let first = Scene::prepare(&board, bridge.clone()).unwrap();
    let start = Instant::now();
    let second = Scene::prepare(&board, bridge).unwrap();
    eprintln!("Scene reopen: {:?}", start.elapsed());
    assert_eq!(first.manifest, second.manifest);
    assert!(
        SCENES
            .lock()
            .unwrap()
            .iter()
            .any(|s| s.source == path && s.valid())
    );
    check_capture(&board, None);
}

#[cfg(test)]
#[test]
#[ignore = "Requires KICAD_BLOOD_CLI, SexyRendr, GPU and a populated KB_TEST_BOARD"]
fn blood_only_scene_capture() {
    let cli = PathBuf::from(env::var_os("KICAD_BLOOD_CLI").unwrap());
    assert!(cli.is_absolute() && cli.is_file());
    let path = PathBuf::from(env::var_os("KB_TEST_BOARD").unwrap());
    let mut board = Board3dSummary::from_kicad_pcb(&path).unwrap();
    // Exercise the unsaved snapshot path, keeping KIPRJMOD but bypassing both
    // the shared disk cache and the in-process saved-board cache.
    let source = path.with_file_name("studio-cold-snapshot.kicad_pcb");
    assert!(!source.exists());
    board.source_path = Some(source);
    let scene = Scene::prepare(&board, SexcrandrBridge::discover()).unwrap();
    let root = scene.manifest.parent().unwrap();
    assert!(root.starts_with(scene.dir.path().canonicalize().unwrap()));
    let data: Value = serde_json::from_slice(&fs::read(&scene.manifest).unwrap()).unwrap();
    assert!(
        data["components"]
            .as_array()
            .is_some_and(|items| !items.is_empty())
    );
    for key in [
        "board_glb",
        "components_glb",
        "solder_glb",
        "top_basecolor",
        "top_surface",
        "top_normal",
        "top_layers",
        "bot_basecolor",
        "bot_surface",
        "bot_normal",
        "bot_layers",
    ] {
        let file = root
            .join(data["assets"][key].as_str().unwrap())
            .canonicalize()
            .unwrap();
        assert!(
            file.starts_with(root) && file.metadata().unwrap().len() > 0,
            "{key}"
        );
    }
    check_capture(&board, Some(scene.manifest.clone()));
}

#[cfg(test)]
fn check_capture(board: &Board3dSummary, scene_json: Option<PathBuf>) {
    let dir = tempfile::tempdir().unwrap();
    let out = env::var_os("KB_TEST_PNG")
        .map(PathBuf::from)
        .unwrap_or_else(|| dir.path().join("studio.png"));
    let request = RenderRequest {
        width: 960,
        height: 640,
        camera: Default::default(),
        studio: StudioBackdrop::Dark,
        mode: RenderMode::SexcrandrRealtime,
        samples: 4,
        scene_json,
    };
    let report = capture_3d_png(board, &SexcrandrBridge::discover(), &request, &out).unwrap();
    assert_eq!((report.width, report.height), (960, 640));
    let img = image::open(out).unwrap().to_rgb8();
    assert!(img.pixels().any(|p| p[0].abs_diff(p[2]) > 30));
}
