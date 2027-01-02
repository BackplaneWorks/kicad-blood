//! KiCad's local history of a project: a git repository of its own in `.history`, which KiCad and this editor
//! both add to and read. The names, titles, tags, lock and settings are KiCad's (`common/local_history.cpp`).
use git2::{Commit, IndexEntry, IndexTime, Oid, Repository, Signature, Sort};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{Read, Seek, Write},
    path::{Component, Path, PathBuf},
    time::Duration,
};

type R<T> = Result<T, String>;
const UNANSWERED: &str = "refs/tags/Save_unanswered_restore";
const PUT_BY: &str = "refs/tags/Save_declined_";
/// A file's name in such a tag.
fn plain(of: &str) -> Option<String> {
    let mut parts = of.split('-');
    let mut all = parts.next()?.as_bytes().to_vec();
    for part in parts {
        all.push(u8::from_str_radix(part.get(..2)?, 16).ok()?);
        all.extend(part.get(2..)?.bytes());
    }
    String::from_utf8(all).ok()
}
fn why(e: git2::Error) -> String {
    format!("Local history: {}", e.message())
}

/// What KiCad's preferences say about backups.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub on: bool,
    /// Backups are archives, and an autosave is a file beside its own.
    pub archives: bool,
    /// They live in KiCad's settings folder and not with the project.
    pub in_settings: bool,
    /// In bytes. 0 is no limit.
    pub limit: u64,
    /// How long unsaved changes wait for an autosave. Zero is never.
    pub after: Duration,
}
impl Default for Settings {
    fn default() -> Self {
        Self { on: true, archives: false, in_settings: false, limit: 104_857_600, after: Duration::from_secs(5) }
    }
}
impl Settings {
    pub fn read(folder: Option<&Path>) -> Self {
        let text = folder.and_then(|f| fs::read_to_string(f.join("kicad_common.json")).ok());
        let all: serde_json::Value = text.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        let (backup, plain) = (&all["auto_backup"], Self::default());
        Self {
            on: backup["enabled"].as_bool().unwrap_or(plain.on),
            archives: backup["format"].as_i64() == Some(1),
            in_settings: backup["location"].as_i64() == Some(1),
            limit: backup["limit_total_size"].as_u64().unwrap_or(plain.limit),
            after: all["system"]["local_history_debounce"].as_u64().map_or(plain.after, Duration::from_secs),
        }
    }
}

/// A project, by its `.kicad_pro`.
#[derive(Clone, Debug, PartialEq)]
pub struct Project {
    pub file: PathBuf,
}
impl Project {
    /// The project that a board or sheet is in. The nearest one, for projects can be within others.
    pub fn of(document: &Path) -> Option<Self> {
        let own = document.with_extension("kicad_pro");
        if own.is_file() {
            return Some(Self { file: own });
        }
        document.ancestors().skip(1).find_map(|dir| {
            let mut found: Vec<PathBuf> = fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "kicad_pro")).collect();
            found.sort();
            found.into_iter().next().map(|file| Self { file })
        })
    }
    pub fn dir(&self) -> &Path {
        self.file.parent().unwrap_or(Path::new("."))
    }
    /// How the repository calls a file: from the project's folder, with forward slashes everywhere.
    pub fn name(&self, file: &Path) -> Option<String> {
        let inside = file.strip_prefix(self.dir()).ok()?;
        let parts = inside.components().map(|c| match c {
            Component::Normal(p) => p.to_str(),
            _ => None,
        });
        parts.collect::<Option<Vec<_>>>().filter(|p| !p.is_empty()).map(|p| p.join("/"))
    }
    /// The file that the repository calls so. None when that is no name within the project.
    pub fn place(&self, name: &str) -> Option<PathBuf> {
        let inside = Path::new(name);
        (!name.is_empty() && inside.components().all(|c| matches!(c, Component::Normal(_)))).then(|| self.dir().join(inside))
    }
    /// The boards and sheets that have a recovery file, or one that was declined, when backups are archives.
    pub fn kept(&self, settings: &Settings, folder: Option<&Path>) -> Vec<PathBuf> {
        fn walk(dir: &Path, depth: usize, see: &mut impl FnMut(&Path)) {
            for e in fs::read_dir(dir).into_iter().flatten().flatten() {
                let Ok(kind) = e.file_type() else { continue };
                let name = e.file_name().to_string_lossy().into_owned();
                if kind.is_file() {
                    see(&e.path());
                } else if kind.is_dir() && depth < 16 && !name.starts_with('.') && !name.starts_with("_restore_backup_") && !name.ends_with("-backups") {
                    walk(&e.path(), depth + 1, see);
                }
            }
        }
        let apart = folder.filter(|_| settings.in_settings).map(|f| f.join("autosave").join(self.key()));
        let root = apart.as_deref().unwrap_or(self.dir());
        let mut all = vec![];
        walk(root, 0, &mut |kept| {
            let name = kept.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let declined = name.strip_prefix("_declined-").and_then(|n| n.strip_suffix(".bak"));
            let own = declined.or_else(|| if apart.is_some() { Some(name.as_str()) } else { name.strip_prefix("_autosave-") });
            let Some(own) = own.filter(|n| n.ends_with(".kicad_pcb") || n.ends_with(".kicad_sch")) else { return };
            if let Ok(inside) = kept.with_file_name(own).strip_prefix(root) { all.push(self.dir().join(inside)) }
        });
        all.sort();
        all.dedup();
        all
    }
    fn key(&self) -> String {
        use sha2::{Digest, Sha256};
        let hash = Sha256::digest(self.file.to_string_lossy().as_bytes());
        let hex: String = hash.iter().take(6).map(|b| format!("{b:02x}")).collect();
        format!("{}-{hex}", self.file.file_stem().unwrap_or_default().to_string_lossy())
    }
    pub fn history(&self, settings: &Settings, folder: Option<&Path>) -> PathBuf {
        match folder.filter(|_| settings.in_settings) {
            Some(folder) => folder.join("local_history").join(self.key()),
            None => self.dir().join(".history"),
        }
    }
    /// Where the autosave of a file is when backups are archives.
    pub fn autosave(&self, file: &Path, settings: &Settings, folder: Option<&Path>) -> Option<PathBuf> {
        let name = self.name(file)?;
        Some(match folder.filter(|_| settings.in_settings) {
            Some(folder) => folder.join("autosave").join(self.key()).join(name),
            None => file.with_file_name(format!("_autosave-{}", file.file_name()?.to_string_lossy())),
        })
    }
}

/// Holds other editors off the repository, KiCad's too, until it is dropped.
struct Lock {
    path: PathBuf,
    file: Option<File>,
}
impl Lock {
    fn take(history: &Path) -> R<Self> {
        let name = history.file_name().unwrap_or_default().to_string_lossy();
        let path = history.with_file_name(format!("~{name}.repo.lck"));
        let open = || File::options().read(true).write(true).create(true).truncate(false).open(&path);
        let mut file = open().map_err(|e| format!("Local history: {}: {e}", path.display()))?;
        file.try_lock().map_err(|_| "Local history is in use by another editor".to_owned())?;
        let mut before = String::new();
        let _ = file.read_to_string(&mut before);
        // Nobody holds it, but on a shared disk that is only known about this machine.
        let (user, host) = (user(), host());
        if let Ok(owner) = serde_json::from_str::<serde_json::Value>(&before) {
            let other = |key: &str, own: &str| owner[key].as_str().is_some_and(|o| !o.is_empty() && o != own);
            if other("hostname", &host) || other("username", &user) {
                return Err("Local history is in use on another machine or by another person".into());
            }
        }
        let token: String = std::iter::repeat_with(|| format!("{:016x}", std::hash::BuildHasher::hash_one(&std::hash::RandomState::new(), 0))).take(2).collect();
        let text = serde_json::json!({ "username": user, "hostname": host, "token": token }).to_string();
        let wrote = file.set_len(0).and_then(|()| file.rewind()).and_then(|()| file.write_all(text.as_bytes())).and_then(|()| file.flush());
        wrote.map_err(|e| format!("Local history: {}: {e}", path.display()))?;
        Ok(Self { path, file: Some(file) })
    }
}
impl Drop for Lock {
    fn drop(&mut self) {
        if cfg!(windows) {
            // An open file cannot be removed there.
            self.file = None;
        }
        let _ = fs::remove_file(&self.path);
    }
}
fn user() -> String {
    ["USER", "USERNAME", "LOGNAME"].iter().find_map(|k| std::env::var(k).ok()).unwrap_or_default()
}
fn host() -> String {
    #[cfg(unix)]
    {
        let mut name = [0u8; 256];
        // SAFETY: the buffer is ours and its length is given, less one for the end.
        if unsafe { libc::gethostname(name.as_mut_ptr().cast(), name.len() - 1) } == 0 {
            return name.split(|b| *b == 0).next().map(|n| String::from_utf8_lossy(n).into_owned()).unwrap_or_default();
        }
        String::new()
    }
    #[cfg(not(unix))]
    std::env::var("COMPUTERNAME").unwrap_or_default()
}

/// A version of the project.
#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    pub id: Oid,
    /// The first line of its message, up to a colon.
    pub title: String,
    /// Seconds since 1970.
    pub at: i64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Made {
    Snapshot,
    /// All of it is in the last one.
    Nothing,
}

pub struct History {
    folder: PathBuf,
    project: Project,
}
impl History {
    pub fn new(folder: PathBuf, project: Project) -> Self {
        Self { folder, project }
    }
    fn open(&self) -> R<Repository> {
        Repository::open(&self.folder).map_err(why)
    }
    fn open_or_make(&self) -> R<Repository> {
        fs::create_dir_all(&self.folder).map_err(|e| format!("Local history: {}: {e}", self.folder.display()))?;
        if let Ok(repo) = Repository::open(&self.folder) {
            return Ok(repo);
        }
        let repo = Repository::init(&self.folder).map_err(why)?;
        for (name, text) in [
            (".gitignore", "# KiCad local history exclusions. Edit to add your own rules.\nfp-info-cache\n*-backups/\n"),
            ("README.txt", README),
        ] {
            let path = self.folder.join(name);
            if !path.exists() {
                let _ = fs::write(path, text);
            }
        }
        Ok(repo)
    }

    /// Adds a version with these files as given, and all others as they were. `saved` is the kind of document
    /// that was saved, for its tags; without it this is an autosave.
    pub fn record(&self, files: &[(String, Vec<u8>)], title: &str, saved: Option<&str>) -> R<Made> {
        fs::create_dir_all(&self.folder).map_err(|e| format!("Local history: {}: {e}", self.folder.display()))?;
        let _lock = Lock::take(&self.folder)?;
        let repo = self.open_or_make()?;
        repo.set_workdir(self.project.dir(), false).map_err(why)?;
        let made = self.add(&repo, files, title, saved.is_some())?;
        if let Some(kind) = saved {
            tag(&repo, kind)?;
        }
        Ok(made)
    }
    fn add(&self, repo: &Repository, files: &[(String, Vec<u8>)], title: &str, saved: bool) -> R<Made> {
        let mut index = repo.index().map_err(why)?;
        for (name, text) in files {
            let entry = IndexEntry {
                ctime: IndexTime::new(0, 0),
                mtime: IndexTime::new(0, 0),
                dev: 0,
                ino: 0,
                mode: 0o100_644,
                uid: 0,
                gid: 0,
                file_size: 0,
                id: Oid::zero(),
                flags: 0,
                flags_extended: 0,
                path: name.clone().into_bytes(),
            };
            index.add_frombuffer(&entry, text).map_err(why)?;
        }
        let tree = repo.find_tree(index.write_tree().map_err(why)?).map_err(why)?;
        let head = head(repo)?;
        if let Some(head) = &head {
            if head.tree_id() == tree.id() {
                // The save is to be seen among the versions, also when an autosave had all of it.
                if saved && head.message().map(str::trim) != Some(title) {
                    head.amend(Some("HEAD"), None, None, None, Some(title), None).map_err(why)?;
                }
                return Ok(Made::Nothing);
            }
        } else if !saved && files.iter().all(|(name, text)| fs::read(self.project.dir().join(name)).is_ok_and(|disk| disk == *text)) {
            // An autosave of what is on the disk is no first version.
            return Ok(Made::Nothing);
        }
        let by = Signature::now("KiCad", "noreply@kicad.org").map_err(why)?;
        let parents: Vec<&Commit> = head.iter().collect();
        repo.commit(Some("HEAD"), &by, &by, title, &tree, &parents).map_err(why)?;
        index.write().map_err(why)?;
        Ok(Made::Snapshot)
    }

    /// All versions, the newest first.
    pub fn snapshots(&self) -> R<Vec<Snapshot>> {
        if !self.folder.is_dir() {
            return Ok(vec![]);
        }
        let repo = self.open()?;
        chain(&repo)?.into_iter().map(|id| {
            let commit = repo.find_commit(id).map_err(why)?;
            let line = commit.message().unwrap_or_default().lines().next().unwrap_or_default();
            Ok(Snapshot { id, title: line.split(':').next().unwrap_or_default().trim().to_owned(), at: commit.time().seconds() })
        }).collect()
    }
    /// The newest version.
    pub fn newest(&self) -> Option<Oid> {
        self.open().ok()?.head().ok()?.target()
    }
    /// One for each version of the files that end in `ending`, the newest of those that are alike in a row. The
    /// file that is asked about has to be in it.
    pub fn versions(&self, ending: &str, file: &str) -> R<Vec<Snapshot>> {
        let all = self.snapshots()?;
        if all.is_empty() {
            return Ok(all);
        }
        let repo = self.open()?;
        let mut before = None;
        let mut kept = vec![];
        for s in all {
            let print = print(&repo, s.id, ending)?;
            if print.is_empty() || before.as_ref() == Some(&print) {
                continue;
            }
            if print.iter().any(|(name, _)| name == file) {
                kept.push(s);
            }
            before = Some(print);
        }
        Ok(kept)
    }
    /// The files that are in a version.
    pub fn names(&self, id: Oid) -> R<Vec<String>> {
        Ok(print(&self.open()?, id, "")?.into_iter().map(|p| p.0).collect())
    }
    pub fn file(&self, id: Oid, name: &str) -> R<Option<Vec<u8>>> {
        let repo = self.open()?;
        let tree = repo.find_commit(id).and_then(|c| c.tree()).map_err(why)?;
        match tree.get_path(Path::new(name)) {
            Ok(entry) => Ok(Some(repo.find_blob(entry.id()).map_err(why)?.content().to_vec())),
            Err(e) if e.code() == git2::ErrorCode::NotFound => Ok(None),
            Err(e) => Err(why(e)),
        }
    }
    /// The version that was made when documents of `kind` were last saved.
    pub fn last_save(&self, kind: &str) -> Option<Oid> {
        self.open().ok()?.refname_to_id(&format!("refs/tags/Last_Save_{kind}")).ok()
    }
    /// The version with changes that a person was not asked about yet, or has not answered. The hub sets it too.
    pub fn unanswered(&self) -> Option<Oid> {
        self.open().ok()?.refname_to_id(UNANSWERED).ok()
    }
    /// The files have what was asked about.
    pub fn end_unanswered(&self) -> R<()> {
        let _lock = Lock::take(&self.folder)?;
        match self.open()?.find_reference(UNANSWERED) {
            Ok(mut tag) => tag.delete().map_err(why),
            Err(_) => Ok(()),
        }
    }
    pub fn set_unanswered(&self, id: Oid) -> R<()> {
        let _lock = Lock::take(&self.folder)?;
        self.open()?.reference(UNANSWERED, id, true, "").map(drop).map_err(why)
    }

    /// Keeps `name` as it is in a version, which the person did not want back for now. KiCad's own trimming keeps every
    /// version with a tag that starts like this, and so does ours. It writes them anew, so only the tag finds them.
    pub fn put_by(&self, v: &Snapshot, name: &str) -> R<()> {
        let _lock = Lock::take(&self.folder)?;
        let of = name.bytes().fold(String::new(), |s, b| if b.is_ascii_alphanumeric() { s + &char::from(b).to_string() } else { format!("{s}-{b:02x}") });
        self.open()?.reference(&format!("{PUT_BY}{}_{of}", v.at), v.id, true, "").map(drop).map_err(why)
    }
    /// What was put by, the newest first: the version and the file's name.
    pub fn all_put_by(&self) -> R<Vec<(Snapshot, String)>> {
        let mut all: Vec<(Snapshot, String)> = self.tags_put_by()?.into_iter().map(|t| (t.1, t.2)).collect();
        all.sort_by_key(|(v, name)| (std::cmp::Reverse(v.at), name.clone()));
        Ok(all)
    }
    fn tags_put_by(&self) -> R<Vec<(String, Snapshot, String)>> {
        let versions = self.snapshots()?;
        if versions.is_empty() {
            return Ok(vec![]);
        }
        let repo = self.open()?;
        let tags = repo.references_glob(&format!("{PUT_BY}*")).map_err(why)?;
        Ok(tags.flatten().filter_map(|t| {
            let name = plain(t.name()?.strip_prefix(PUT_BY)?.split_once('_')?.1)?;
            Some((t.name()?.to_owned(), versions.iter().find(|v| Some(v.id) == t.target())?.clone(), name))
        }).collect())
    }
    /// Lets go of what was put by: all of it, or what the file `name` has by now. It stays until the next trimming.
    pub fn let_go(&self, of: Option<(&str, &[u8])>) -> R<()> {
        for (tag, v, name) in self.tags_put_by()? {
            if let Some((file, text)) = of && (file != name || self.file(v.id, file)?.as_deref() != Some(text)) {
                continue;
            }
            let _lock = Lock::take(&self.folder)?;
            self.open()?.find_reference(&tag).and_then(|mut t| t.delete()).map_err(why)?;
        }
        Ok(())
    }

    /// Brings the repository under `limit` bytes: packed, and if that is not enough without its oldest versions,
    /// down to three quarters, so that this is not needed again at once.
    pub fn trim(&self, limit: u64) -> R<()> {
        if limit == 0 || size(&self.folder) <= limit {
            return Ok(());
        }
        let _lock = Lock::take(&self.folder)?;
        let mut keep = chain(&self.open()?)?.len();
        self.rebuild(keep)?;
        let aim = limit / 4 * 3;
        loop {
            let now = size(&self.folder);
            if now <= aim || keep <= 1 {
                return Ok(());
            }
            // About as much as is too much, and at least one.
            keep = ((keep as u128 * aim as u128 / now as u128) as usize).clamp(1, keep - 1);
            self.rebuild(keep)?;
        }
    }
    /// The newest `keep` versions and those with what was put by in a single pack, and nothing else.
    fn rebuild(&self, keep: usize) -> R<()> {
        let repo = self.open()?;
        let all = chain(&repo)?;
        let Some(&newest) = all.first() else { return Ok(()) };
        let mut now: HashMap<Oid, Oid> = all.iter().map(|id| (*id, *id)).collect();
        if keep < all.len() {
            now.clear();
            let mut by = vec![];
            for kind in [PUT_BY, UNANSWERED] {
                by.extend(repo.references_glob(&format!("{kind}*")).map_err(why)?.flatten().filter_map(|t| t.target()));
            }
            let mut parent: Option<Oid> = None;
            for id in all.iter().enumerate().filter(|(i, id)| *i < keep || by.contains(id)).map(|(_, id)| id).rev() {
                let old = repo.find_commit(*id).map_err(why)?;
                let before = parent.map(|p| repo.find_commit(p)).transpose().map_err(why)?;
                let tree = old.tree().map_err(why)?;
                let new = repo.commit(None, &old.author(), &old.committer(), old.message().unwrap_or_default(), &tree, &before.iter().collect::<Vec<_>>()).map_err(why)?;
                now.insert(*id, new);
                parent = Some(new);
            }
        }
        let mut pack = repo.packbuilder().map_err(why)?;
        for id in now.values() {
            pack.insert_commit(*id).map_err(why)?;
        }
        let packs = repo.path().join("objects").join("pack");
        fs::create_dir_all(&packs).map_err(|e| e.to_string())?;
        pack.write(&packs, 0).map_err(why)?;
        let name = pack.name().ok_or("Local history: the pack has no name")?.to_owned();
        drop(pack);
        // Only now that all of them are there again does anything point to them.
        let branch = repo.find_reference("HEAD").and_then(|h| h.resolve()).map_err(why)?.name().unwrap_or("HEAD").to_owned();
        repo.reference(&branch, now[&newest], true, "trim").map_err(why)?;
        for tag in repo.references_glob("refs/tags/*").map_err(why)?.flatten().collect::<Vec<_>>() {
            let (Some(full), Some(at)) = (tag.name().map(str::to_owned), tag.target()) else { continue };
            match now.get(&at) {
                Some(new) if *new != at => drop(repo.reference(&full, *new, true, "trim").map_err(why)?),
                Some(_) => {}
                None => repo.find_reference(&full).and_then(|mut t| t.delete()).map_err(why)?,
            }
        }
        // What the branch was before names versions that are gone.
        let _ = fs::remove_dir_all(repo.path().join("logs"));
        let objects = repo.path().join("objects");
        // The packs are in use until then.
        drop(repo);
        for old in fs::read_dir(&packs).into_iter().flatten().flatten().map(|e| e.path()) {
            if !old.file_stem().unwrap_or_default().to_string_lossy().ends_with(&name) {
                let _ = fs::remove_file(old);
            }
        }
        for loose in fs::read_dir(&objects).into_iter().flatten().flatten().map(|e| e.path()) {
            let name = loose.file_name().unwrap_or_default().to_string_lossy().into_owned();
            if name.len() == 2 && name.bytes().all(|b| b.is_ascii_hexdigit()) {
                let _ = fs::remove_dir_all(loose);
            }
        }
        Ok(())
    }
}

fn head(repo: &Repository) -> R<Option<Commit<'_>>> {
    match repo.refname_to_id("HEAD") {
        Ok(id) => repo.find_commit(id).map(Some).map_err(why),
        Err(e) if e.code() == git2::ErrorCode::NotFound => Ok(None),
        Err(e) => Err(why(e)),
    }
}
/// All versions by their time, the newest first, and never one before those that follow it.
fn chain(repo: &Repository) -> R<Vec<Oid>> {
    if head(repo)?.is_none() {
        return Ok(vec![]);
    }
    let mut walk = repo.revwalk().map_err(why)?;
    walk.set_sorting(Sort::TIME | Sort::TOPOLOGICAL).map_err(why)?;
    walk.push_head().map_err(why)?;
    walk.collect::<Result<_, _>>().map_err(why)
}
/// `Save_pcb_3`, and `Last_Save_pcb` along with it.
fn tag(repo: &Repository, kind: &str) -> R<()> {
    let Some(head) = head(repo)? else { return Ok(()) };
    let next = (1..).find(|i| repo.refname_to_id(&format!("refs/tags/Save_{kind}_{i}")).is_err()).unwrap_or(1);
    repo.tag_lightweight(&format!("Save_{kind}_{next}"), head.as_object(), false).map_err(why)?;
    repo.tag_lightweight(&format!("Last_Save_{kind}"), head.as_object(), true).map_err(why)?;
    Ok(())
}
fn print(repo: &Repository, id: Oid, ending: &str) -> R<Vec<(String, Oid)>> {
    let tree = repo.find_commit(id).and_then(|c| c.tree()).map_err(why)?;
    let mut all = vec![];
    tree.walk(git2::TreeWalkMode::PreOrder, |dir, entry| {
        if entry.kind() == Some(git2::ObjectType::Blob) && let Some(name) = entry.name().filter(|n| n.ends_with(ending)) {
            all.push((format!("{dir}{name}"), entry.id()));
        }
        git2::TreeWalkResult::Ok
    }).map_err(why)?;
    all.sort();
    Ok(all)
}
fn size(folder: &Path) -> u64 {
    fs::read_dir(folder).into_iter().flatten().flatten().map(|e| match e.file_type() {
        Ok(t) if t.is_dir() => size(&e.path()),
        Ok(t) if t.is_file() => e.metadata().map_or(0, |m| m.len()),
        _ => 0,
    }).sum()
}

const README: &str = "KiCad Local History Directory
=============================

This directory contains automatic snapshots of your project files.
KiCad periodically saves copies of your work here, allowing you to
recover from accidental changes or data loss.

You can browse and restore previous versions through KiCad's
File > Local History menu.

To disable this feature:
  Preferences > Common > Project Backup > Enable automatic backups

This directory can be safely deleted if you no longer need the
history, but doing so will permanently remove all saved snapshots.
";

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn project() -> (tempfile::TempDir, History) {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.kicad_pro"), "{}").unwrap();
        let project = Project::of(&dir.path().join("a.kicad_pcb")).unwrap();
        let history = History::new(project.history(&Settings::default(), None), project);
        (dir, history)
    }
    fn files(all: &[(&str, &str)]) -> Vec<(String, Vec<u8>)> {
        all.iter().map(|(n, t)| (n.to_string(), t.as_bytes().to_vec())).collect()
    }
    const PCB: &str = "a.kicad_pcb";

    #[test]
    fn saves_and_autosaves_are_versions_as_kicad_makes_them() {
        let (dir, h) = project();
        fs::write(dir.path().join(PCB), "one").unwrap();
        assert_eq!(h.record(&files(&[(PCB, "one")]), "Autosave", None), Ok(Made::Nothing), "nothing unsaved is no first version");
        assert_eq!(h.snapshots().unwrap(), []);
        assert_eq!(h.record(&files(&[(PCB, "one")]), "PCB Save", Some("pcb")), Ok(Made::Snapshot));
        assert_eq!(h.record(&files(&[(PCB, "two")]), "Autosave", None), Ok(Made::Snapshot));
        assert_ne!(h.last_save("pcb"), Some(h.snapshots().unwrap()[0].id));
        // Saved with nothing new: the autosave becomes the save.
        assert_eq!(h.record(&files(&[(PCB, "two")]), "PCB Save", Some("pcb")), Ok(Made::Nothing));
        let all = h.snapshots().unwrap();
        assert_eq!(all.iter().map(|s| s.title.as_str()).collect::<Vec<_>>(), ["PCB Save", "PCB Save"]);
        assert_eq!(h.last_save("pcb"), Some(all[0].id));
        assert_eq!(h.file(all[1].id, PCB).unwrap().unwrap(), b"one");
        assert_eq!(h.file(all[1].id, "b.kicad_sch"), Ok(None));
        let repo = h.open().unwrap();
        let commit = repo.find_commit(all[0].id).unwrap();
        assert_eq!((commit.author().name(), commit.author().email()), (Some("KiCad"), Some("noreply@kicad.org")));
        assert!(repo.refname_to_id("refs/tags/Save_pcb_2").is_ok());
        assert!(dir.path().join(".history/README.txt").is_file());
        assert!(!dir.path().join("~.history.repo.lck").exists(), "the lock is gone");
        assert_eq!(fs::read_to_string(dir.path().join(PCB)).unwrap(), "one", "the project itself stays");
    }
    #[test]
    fn versions_are_those_of_the_kind_and_of_the_file() {
        let (_dir, h) = project();
        let save = |all: &[(&str, &str)]| h.record(&files(all), "Save", None).unwrap();
        save(&[("a.kicad_sch", "s1")]);
        save(&[(PCB, "1")]);
        save(&[("a.kicad_sch", "s2")]);
        save(&[(PCB, "2")]);
        let of = |ending, file| h.versions(ending, file).unwrap().iter().map(|s| h.file(s.id, file).unwrap().unwrap()).collect::<Vec<_>>();
        assert_eq!(of(".kicad_pcb", PCB), [b"2", b"1"]);
        assert_eq!(of(".kicad_sch", "a.kicad_sch"), [b"s2", b"s1"]);
        assert!(h.versions(".kicad_pcb", "other.kicad_pcb").unwrap().is_empty());
    }
    #[test]
    fn another_editor_is_waited_for_and_a_dead_one_is_not() {
        let (dir, h) = project();
        fs::create_dir_all(&h.folder).unwrap();
        let held = Lock::take(&h.folder).unwrap();
        assert!(h.record(&files(&[(PCB, "1")]), "x", None).unwrap_err().contains("in use"));
        drop(held);
        let lock = dir.path().join("~.history.repo.lck");
        fs::write(&lock, r#"{"username":"someone","hostname":"elsewhere"}"#).unwrap();
        assert!(h.record(&files(&[(PCB, "1")]), "x", None).unwrap_err().contains("another machine"));
        assert!(lock.exists(), "it is still theirs");
        fs::write(&lock, serde_json::json!({ "username": user(), "hostname": host() }).to_string()).unwrap();
        assert_eq!(h.record(&files(&[(PCB, "1")]), "x", None), Ok(Made::Snapshot));
    }
    #[test]
    fn the_oldest_go_when_it_is_too_large() {
        let (_dir, h) = project();
        // Text that does not pack.
        let noise = |seed: u64| {
            let mut x = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
            (0..60_000).map(|_| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; (x >> 24) as u8 }).collect::<Vec<u8>>()
        };
        for i in 0..12 {
            h.record(&[(PCB.into(), noise(i))], &format!("n{i}"), Some("pcb")).unwrap();
        }
        assert!(size(&h.folder) > 700_000);
        h.trim(400_000).unwrap();
        assert!(size(&h.folder) <= 400_000, "{}", size(&h.folder));
        let all = h.snapshots().unwrap();
        assert!((2..=6).contains(&all.len()), "{}", all.len());
        for (i, s) in all.iter().enumerate() {
            assert_eq!(s.title, format!("n{}", 11 - i));
            assert_eq!(h.file(s.id, PCB).unwrap().unwrap(), noise(11 - i as u64));
        }
        assert_eq!(h.last_save("pcb"), Some(all[0].id));
        assert!(h.open().unwrap().refname_to_id("refs/tags/Save_pcb_1").is_err());
        // It goes on from there.
        assert_eq!(h.record(&files(&[(PCB, "new")]), "after", Some("pcb")), Ok(Made::Snapshot));
        assert!(h.open().unwrap().refname_to_id("refs/tags/Save_pcb_1").is_ok());
        assert_eq!(h.snapshots().unwrap().len(), all.len() + 1);
        // Another git finds nothing wrong with it.
        if let Ok(checked) = std::process::Command::new("git").arg("-C").arg(&h.folder).args(["fsck", "--strict", "--full"]).output() {
            assert!(checked.status.success(), "{}", String::from_utf8_lossy(&checked.stderr));
        }
    }
    #[test]
    fn settings_and_places_are_kicads() {
        let folder = tempfile::tempdir().unwrap();
        assert_eq!(Settings::read(Some(folder.path())), Settings::default());
        fs::write(folder.path().join("kicad_common.json"), r#"{"auto_backup":{"enabled":false,"format":1,"location":1,"limit_total_size":9},"system":{"local_history_debounce":0}}"#).unwrap();
        let s = Settings::read(Some(folder.path()));
        assert_eq!(s, Settings { on: false, archives: true, in_settings: true, limit: 9, after: Duration::ZERO });
        let p = Project { file: PathBuf::from("/w/a.kicad_pro") };
        // The first 12 digits of the SHA-256 of the project's full name.
        assert_eq!(p.history(&s, Some(Path::new("/k"))), Path::new("/k/local_history").join(p.key()));
        assert_eq!(p.key().len(), "a-".len() + 12);
        assert_eq!(p.autosave(Path::new("/w/sub/b.kicad_sch"), &Settings::default(), None), Some("/w/sub/_autosave-b.kicad_sch".into()));
        assert_eq!(p.name(Path::new("/w/sub/b.kicad_sch")).as_deref(), Some("sub/b.kicad_sch"));
        assert_eq!(p.name(Path::new("/elsewhere/b.kicad_sch")), None);
    }
}
