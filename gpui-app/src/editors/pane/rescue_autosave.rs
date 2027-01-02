//! Unsaved changes of an earlier session: what was kept automatically and is newer than the saved files. The person
//! is asked about it when a project is opened, before anything of it can be changed, as KiCad asks. Rescue Autosave
//! asks the same later on. What is put back replaces the files, and those are copied to a folder beside them first.
use super::local_history::{ago, history_of, keep_unsaved, now, record, repo::{History, Project, Settings, Snapshot}, settings};
use super::*;
use crate::engine::agents;
use std::sync::{Arc, Mutex};

/// The title of the version that says no to what was kept before it, as in KiCad.
const DECLINED: &str = "Declined restore";
/// So does the title of the version that they were put back in. KiCad may move the tags of both later on.
const RESTORED: &str = "Restored from ";
/// The title of a version that KiCad makes of files which something else has written. It asks nobody about what was kept
/// before, and calls them saved.
const WRITTEN: &str = "Project files newer than history";
/// The ending of a name that says the same when backups are archives. No program takes such a file for a board.
const ASIDE: &str = "bak";

/// A file as it was kept and never saved.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Kept {
    pub file: PathBuf,
    text: Vec<u8>,
    pub at: i64,
    /// What it would replace. None when there is no such file any more.
    disk: Option<Vec<u8>>,
}
/// What can be put back in a project.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Rescue {
    project: Project,
    /// Boards and sheets, and then the settings that were kept with them.
    pub files: Vec<Kept>,
    /// The version that the newest of it is from, when there is a history.
    from: String,
    /// The person wanted the saved files when they were asked.
    declined: bool,
    /// The files were saved after it was kept.
    pub over: bool,
    /// It was kept as KiCad does when backups are archives. They may have changed that since.
    archives: bool,
}
impl Rescue {
    /// Keeps the question, whatever happens to the files before it is answered. Without this the newer of the two counts.
    fn stand(&self, settings: &Settings) {
        if let Some((history, _)) = history_of(&self.project.file, settings).filter(|_| !self.archives)
            && let Some(v) = history.snapshots().ok().and_then(|all| all.into_iter().find(|v| v.id.to_string() == self.from))
        {
            let _ = history.set_unanswered(v.id);
            // An editor that does not ask may save before they answer. Then it can still be had.
            let _ = self.put_by(&history);
        }
    }
    /// Keeps the versions that have it from being trimmed.
    fn put_by(&self, history: &History) -> Result<(), String> {
        let versions = history.snapshots()?;
        for k in &self.files {
            let Some(name) = self.project.name(&k.file) else { continue };
            let has = |v: &&Snapshot| history.file(v.id, &name).is_ok_and(|t| t.as_ref() == Some(&k.text));
            history.put_by(versions.iter().find(has).ok_or_else(|| format!("{name} is not in the history"))?, &name)?;
        }
        Ok(())
    }
    /// Whether the files were written after it was kept.
    fn older(&self) -> bool {
        self.over || self.documents().any(|k| written(&k.file) > Some(k.at))
    }
    /// Takes the files as they are by now, and leaves out what is the same.
    fn refresh(&mut self) {
        for k in &mut self.files {
            let disk = std::fs::read(&k.file).ok();
            self.over |= disk != k.disk;
            k.disk = disk;
        }
        self.files.retain(|k| k.disk.as_ref() != Some(&k.text));
    }
    fn documents(&self) -> impl Iterator<Item = &Kept> {
        self.files.iter().filter(|k| is_document(&k.file))
    }
    /// "a.kicad_pcb and 2 other files".
    fn names(&self) -> String {
        let mut names = self.documents().map(|k| file_name(&k.file));
        let first = names.next().unwrap_or_default();
        match names.count() {
            0 => first,
            1 => format!("{first} and 1 other file"),
            n => format!("{first} and {n} other files"),
        }
    }
    fn at(&self) -> i64 {
        self.documents().map(|k| k.at).max().unwrap_or_default()
    }
}
/// What was found, and what of it cannot be used.
#[derive(Debug, Default)]
pub(super) struct Found {
    pub rescue: Option<Rescue>,
    pub broken: Vec<String>,
}

fn is_document(file: &Path) -> bool {
    file.extension().is_some_and(|e| e == "kicad_pcb" || e == "kicad_sch")
}
fn file_name(file: &Path) -> String {
    file.file_name().unwrap_or_default().to_string_lossy().into_owned()
}
fn failed(file: &Path, e: impl std::fmt::Display) -> String {
    format!("{}: {e}", file.display())
}
/// When the file was last written, in seconds. A command or an API client saves without a version in the history, and
/// what it wrote is not to be replaced by an autosave from before it (as in KiCad 17.5).
fn written(file: &Path) -> Option<i64> {
    let time = std::fs::metadata(file).and_then(|m| m.modified()).ok()?;
    Some(time.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64)
}
/// Whether it can be opened as what its name says.
fn readable(file: &Path, text: &[u8]) -> Result<(), String> {
    let text = std::str::from_utf8(text).map_err(|e| e.to_string())?;
    match file.extension().and_then(|e| e.to_str()) {
        Some(kind @ ("kicad_pcb" | "kicad_sch")) => {
            let root = crate::editors::sexpr::parse(text).map_err(|e| format!("{e:?}"))?;
            if root.key() == kind { Ok(()) } else { Err(format!("it is no {kind} file")) }
        }
        Some("kicad_pro") => serde_json::from_str::<serde_json::Value>(text).map(drop).map_err(|e| e.to_string()),
        _ => Ok(()),
    }
}

/// What was kept of the project of `document` and is newer than its files.
pub(super) fn newer(document: &Path, settings: &Settings) -> Result<Found, String> {
    let Some((_, project)) = history_of(document, settings).filter(|_| settings.on) else { return Ok(Found::default()) };
    let found = |archives: bool| {
        let (files, from, declined) = if archives { in_archives(&project, settings)? } else { in_history(document, &project, settings)? };
        Ok::<_, String>((files, from, declined, archives))
    };
    let own = found(settings.archives)?;
    // What waits for an answer still does when they have changed the format of backups.
    let (mut files, from, declined, archives) = if own.0.iter().any(|k| is_document(&k.file)) { own } else { found(!settings.archives)? };
    let mut broken = vec![];
    files.retain(|k| match readable(&k.file, &k.text) {
        Ok(()) => true,
        Err(why) => {
            broken.push(format!("{} has unsaved changes from {} that cannot be read, so the saved file is open: {why}", file_name(&k.file), ago(k.at, now())));
            false
        }
    });
    files.sort_by_key(|k| (!is_document(&k.file), k.file.clone()));
    let rescue = files.first().is_some_and(|k| is_document(&k.file)).then_some(Rescue { project, files, from, declined, over: false, archives });
    Ok(Found { rescue, broken })
}

/// What the person did not want back for now, in the whole project.
fn put_by(document: &Path, settings: &Settings) -> Result<Option<Rescue>, String> {
    let Some((history, project)) = history_of(document, settings).filter(|_| settings.on) else { return Ok(None) };
    let (mut files, mut from): (Vec<Kept>, _) = (vec![], None);
    for (v, name) in history.all_put_by()? {
        let Some(file) = project.place(&name) else { continue };
        if files.iter().any(|k| k.file == file) {
            continue;
        }
        let (Some(text), disk) = (history.file(v.id, &name)?, std::fs::read(&file).ok()) else { continue };
        if disk.as_ref() == Some(&text) {
            // They have it, whoever put it there.
            let _ = history.let_go(Some((&name, &text)));
            continue;
        }
        if readable(&file, &text).is_err() {
            continue;
        }
        if is_document(&file) {
            from.get_or_insert(v.id.to_string());
        }
        files.push(Kept { file, text, at: v.at, disk });
    }
    files.sort_by_key(|k| (!is_document(&k.file), k.file.clone()));
    Ok(from.map(|from| Rescue { project, files, from, declined: true, over: true, archives: false }))
}
/// What was kept of `document` before something saved over it: the last that is neither the file nor `open`. Nobody is
/// asked about it, for an autosave before a save is mostly of the same work.
fn saved_over(document: &Path, open: Option<&[u8]>, settings: &Settings) -> Result<Option<Rescue>, String> {
    let Some((history, project)) = history_of(document, settings).filter(|_| settings.on) else { return Ok(None) };
    let disk = std::fs::read(document).ok();
    let other = |text: &[u8]| disk.as_deref() != Some(text) && open != Some(text) && readable(document, text).is_ok();
    let (mut found, mut from) = (None, String::new());
    if settings.archives {
        let aside = project.autosave(document, settings, crate::engine::kicad_settings().as_deref()).and_then(|k| aside(&k)).filter(|f| f.is_file());
        if let Some(aside) = aside {
            let text = std::fs::read(&aside).map_err(|e| failed(&aside, e))?;
            found = Some((text, written(&aside).unwrap_or_default())).filter(|f| other(&f.0));
        }
    } else if let Some(name) = project.name(document) {
        for v in history.snapshots()?.iter().filter(|v| v.title == "Autosave") {
            if let Some(text) = history.file(v.id, &name)?.filter(|t| other(t)) {
                (found, from) = (Some((text, v.at)), v.id.to_string());
                break;
            }
        }
    }
    Ok(found.map(|(text, at)| Rescue { project, files: vec![Kept { file: document.to_owned(), text, at, disk }], from, declined: true, over: true, archives: settings.archives }))
}

type States = (Vec<Kept>, String, bool);
fn in_history(document: &Path, project: &Project, settings: &Settings) -> Result<States, String> {
    let Some((history, _)) = history_of(document, settings) else { return Ok(Default::default()) };
    let mut versions = history.snapshots()?;
    // KiCad's trimming puts older versions that have a tag below all others, and not by their time.
    versions.sort_by_key(|v| std::cmp::Reverse(v.at));
    let Some(newest) = versions.first().map(|v| v.id) else { return Ok(Default::default()) };
    let of_all = history.last_save("project");
    // What else writes the file, such as another program, is no answer to a question that stands.
    let asked = history.unanswered().and_then(|id| versions.iter().position(|v| v.id == id));
    // Where a question is open: an answer to it is above it, by its title.
    let asked = asked.filter(|at| !versions[..=*at].iter().any(|v| v.title == DECLINED || v.title.starts_with(RESTORED)));
    let put_by = if asked.is_some() { history.all_put_by()? } else { vec![] };
    let last = |kind: &str| history.last_save(kind);
    let (pcb, sch) = (last("pcb"), last("sch"));
    let (mut files, mut from, mut declined): (_, Option<usize>, _) = (vec![], None, true);
    for name in history.names(newest)? {
        let Some(file) = project.place(&name) else { continue };
        let kind = file.extension().and_then(|e| e.to_str()).unwrap_or_default();
        let ends = |id| match kind {
            "kicad_pcb" => pcb == Some(id),
            "kicad_sch" => sch == Some(id),
            // Settings are kept with either.
            "kicad_pro" | "kicad_dru" => pcb == Some(id) || sch == Some(id),
            _ => true,
        };
        let disk = std::fs::read(&file).ok();
        // The question is about the files that have a tag of it. Any other may have been written after it was kept, before anybody asked.
        let answered = versions.iter().position(|v| ends(v.id) || v.title == DECLINED || v.title.starts_with(RESTORED)).unwrap_or(versions.len());
        let own = put_by.iter().filter(|p| p.1 == name).filter_map(|p| versions[..answered].iter().position(|v| v.id == p.0.id)).collect::<Vec<_>>();
        let stands = !own.is_empty();
        let (mut refused, mut found, mut settled) = (false, None, false);
        let mut saved = None;
        for (i, v) in versions.iter().enumerate() {
            // KiCad says that all is saved without having asked.
            let all_saved = of_all == Some(v.id) && !(stands && asked.is_some_and(|at| i <= at));
            if v.title == DECLINED {
                // What is as the file by now says nothing about what was before.
                found = found.filter(|f: &(Vec<u8>, _, _, _, _)| disk.as_ref() != Some(&f.0));
                refused = true;
            } else if ends(v.id) || all_saved || v.title.starts_with(RESTORED) {
                saved = history.file(v.id, &name)?;
                break;
            } else if !settled {
                let text = history.file(v.id, &name)?;
                match &mut found {
                    // A save of the other kind of document may be on top of it.
                    None => found = text.map(|text| (text, i, refused, v.at, i)),
                    // A version of something else has it along. It is as old as the first that has it.
                    Some(f) if text.as_ref() == Some(&f.0) => (f.3, f.4) = (v.at, i),
                    // It is what something else wrote, and no work of theirs.
                    Some(f) if stands && versions[f.4].title.starts_with(WRITTEN) => found = text.map(|text| (text, i, refused, v.at, i)),
                    Some(_) => settled = true,
                }
            }
        }
        if stands && found.as_ref().is_none_or(|f| disk.as_ref() == Some(&f.0) || versions[f.4].title.starts_with(WRITTEN)) {
            for i in own {
                let v = &versions[i];
                if let Some(text) = history.file(v.id, &name)?.filter(|t| disk.as_ref() != Some(t)) {
                    found = Some((text, i, false, v.at, i));
                    break;
                }
            }
        }
        let Some((text, i, refused, at, _)) = found else { continue };
        // The file is still what was last saved, or something else wrote it: then the newer of the two counts.
        let other = saved != disk;
        if disk.as_ref() == Some(&text) || saved.as_ref() == Some(&text) || (other && (refused || !stands) && written(&file) >= Some(at)) {
            continue;
        }
        if is_document(&file) {
            declined &= refused;
            // By its place: two may be of the same second.
            from = Some(from.map_or(i, |f| f.min(i)));
        }
        files.push(Kept { file, text, at, disk });
    }
    Ok((files, from.map(|i| versions[i].id.to_string()).unwrap_or_default(), declined))
}
/// The same where the recovery file of one that was declined is.
fn aside(kept: &Path) -> Option<PathBuf> {
    let name = kept.file_name()?.to_str()?;
    Some(kept.with_file_name(format!("_declined-{}.{ASIDE}", name.strip_prefix("_autosave-").unwrap_or(name))))
}
fn in_archives(project: &Project, settings: &Settings) -> Result<States, String> {
    let folder = crate::engine::kicad_settings();
    let (mut files, mut declined) = (vec![], true);
    for file in project.kept(settings, folder.as_deref()) {
        let Some(kept) = project.autosave(&file, settings, folder.as_deref()) else { continue };
        let refused = aside(&kept).filter(|_| !kept.is_file());
        let (from, no) = match refused {
            Some(aside) if aside.is_file() => (aside, true),
            _ if kept.is_file() => (kept, false),
            _ => continue,
        };
        let time = |f: &Path| std::fs::metadata(f).and_then(|m| m.modified()).ok();
        let (text, disk) = (std::fs::read(&from).map_err(|e| failed(&from, e))?, std::fs::read(&file).ok());
        if disk.as_ref() == Some(&text) || time(&from) < time(&file) {
            continue;
        }
        declined &= no;
        files.push(Kept { at: written(&from).unwrap_or_default(), file, text, disk });
    }
    Ok((files, String::new(), declined))
}

/// The date of a day since 1970.
fn date(days: i64) -> (i64, i64, i64) {
    // Counted in years from March, so that a leap day is the last one.
    let days = days + 719_468;
    let (era, day) = (days.div_euclid(146_097), days.rem_euclid(146_097));
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    (year + era * 400 + i64::from(month > 9), if month < 10 { month + 3 } else { month - 9 }, day - (153 * month + 2) / 5 + 1)
}
/// `_restore_backup_2027-01-02T10-28-01-602`, as KiCad calls it.
fn backup_folder(project: &Project) -> PathBuf {
    let (seconds, part) = (crate::engine::local_time(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_millis()));
    let ((year, month, day), s) = (date(seconds.div_euclid(86_400)), seconds.rem_euclid(86_400));
    let time = format!("_restore_backup_{year}-{month:02}-{day:02}T{:02}-{:02}-{:02}-{part:03}", s / 3600, s / 60 % 60, s % 60);
    (1..).map(|n| project.dir().join(if n == 1 { time.clone() } else { format!("{time}-{n}") })).find(|d| !d.exists()).unwrap_or_default()
}
/// Copies `text` there and reads it back.
fn copy(text: &[u8], to: &Path) -> Result<(), String> {
    to.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(to, text)).map_err(|e| failed(to, e))?;
    if std::fs::read(to).is_ok_and(|t| t == text) { Ok(()) } else { Err(format!("{} is not what was copied there", to.display())) }
}
/// Puts it in the place of the files, and gives the folder that has them as they were. `open` is what the editor has
/// of them that is not saved. When it fails the files are as before.
fn take_back(rescue: &Rescue, open: &[(PathBuf, String)], settings: &Settings) -> Result<PathBuf, String> {
    let settings = &Settings { archives: rescue.archives, ..settings.clone() };
    let project = &rescue.project;
    if let Some(k) = rescue.files.iter().find(|k| std::fs::read(&k.file).ok() != k.disk) {
        return Err(format!("{} has changed meanwhile, so nothing was replaced", file_name(&k.file)));
    }
    let named = |file: &Path| project.name(file).ok_or_else(|| format!("{} is not in the project", file.display()));
    // Those that stay as they are go along: the folder is the project as it was saved.
    let mut before: Vec<(String, Vec<u8>)> = vec![];
    for file in super::local_history::along(project).iter().chain(rescue.files.iter().map(|k| &k.file)).chain(&["kicad_pcb", "kicad_sch"].map(|e| project.file.with_extension(e))) {
        let name = named(file)?;
        if file.is_file() && !before.iter().any(|b| b.0 == name) {
            before.push((name, std::fs::read(file).map_err(|e| failed(file, e))?));
        }
    }
    let folder = backup_folder(project);
    let kept = (|| {
        for (name, text) in &before {
            copy(text, &folder.join(name))?;
        }
        for (file, text) in open {
            if settings.archives {
                copy(text.as_bytes(), &folder.join("unsaved").join(named(file)?))?;
            } else {
                keep_unsaved(file, text.clone(), settings)?;
            }
        }
        if !settings.archives && let Some((history, _)) = history_of(&project.file, settings) {
            record(&history, &before, "Pre-restore backup", None)?;
        }
        Ok::<_, String>(())
    })();
    if let Err(why) = kept {
        let _ = std::fs::remove_dir_all(&folder);
        return Err(format!("Nothing was replaced, for the files could not be backed up first: {why}"));
    }
    for (i, k) in rescue.files.iter().enumerate() {
        let wrote = k.file.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| crate::engine::persist(&k.file, &k.text));
        if let Err(e) = wrote {
            let undone = rescue.files[..i].iter().all(|k| match &k.disk {
                Some(disk) => crate::engine::persist(&k.file, disk).is_ok(),
                None => std::fs::remove_file(&k.file).is_ok(),
            });
            let state = if undone { "The files are as they were".into() } else { format!("The files as they were are in {}", folder.display()) };
            return Err(format!("{}. {state}", failed(&k.file, e)));
        }
    }
    if settings.archives {
        for k in rescue.documents() {
            done_with(project, &k.file, settings);
        }
    } else if let Some((history, _)) = history_of(&project.file, settings) {
        let now: Vec<_> = rescue.files.iter().map(|k| Ok((named(&k.file)?, k.text.clone()))).collect::<Result<_, String>>()?;
        for (name, text) in &now {
            let _ = history.let_go(Some((name, text)));
        }
        // The files are there by now. Without this version they are only offered once more.
        let _ = record(&history, &now, &format!("{RESTORED}{}", rescue.from), Some("project"));
    }
    Ok(folder)
}
fn done_with(project: &Project, file: &Path, settings: &Settings) {
    if let Some(kept) = project.autosave(file, settings, crate::engine::kicad_settings().as_deref()) {
        let _ = aside(&kept).map(std::fs::remove_file);
        let _ = std::fs::remove_file(kept);
    }
}
/// The person wants the saved files. What was kept stays where it can be found.
fn decline(rescue: &Rescue, settings: &Settings) -> Result<(), String> {
    let settings = &Settings { archives: rescue.archives, ..settings.clone() };
    if settings.archives {
        for k in rescue.documents() {
            let Some(kept) = rescue.project.autosave(&k.file, settings, crate::engine::kicad_settings().as_deref()).filter(|k| k.is_file()) else { continue };
            let Some(to) = aside(&kept) else { continue };
            if let Some(at) = written(&to) {
                // What was declined before that stays too.
                let other = to.with_file_name(format!("_declined-{at}-{}.{ASIDE}", file_name(&k.file)));
                std::fs::rename(&to, other).map_err(|e| failed(&to, e))?;
            }
            std::fs::rename(&kept, to).map_err(|e| failed(&kept, e))?;
        }
        return Ok(());
    }
    let Some((history, project)) = history_of(&rescue.project.file, settings) else { return Ok(()) };
    // First, so that it is never declined and not kept.
    rescue.put_by(&history)?;
    let disk: Vec<_> = rescue.files.iter().filter_map(|k| Some((project.name(&k.file)?, std::fs::read(&k.file).ok()?))).collect();
    record(&history, &disk, DECLINED, Some("project")).map(drop)
}
/// The person gave up what was unsaved in these files, so it is not offered the next time. It stays in the history.
pub(super) fn given_up(files: &[PathBuf], settings: &Settings) {
    for file in files.iter().filter(|f| settings.on && is_document(f)) {
        let Some((history, project)) = history_of(file, settings) else { continue };
        if settings.archives {
            if let Some(kept) = project.autosave(file, settings, crate::engine::kicad_settings().as_deref()) {
                let _ = std::fs::remove_file(kept);
            }
        } else if let (Some(name), Ok(text)) = (project.name(file), std::fs::read(file))
            && history.snapshots().is_ok_and(|all| all.first().is_some_and(|v| history.file(v.id, &name).is_ok_and(|t| t.is_some_and(|t| t != text))))
        {
            let _ = record(&history, &[(name, text)], "Discarded changes", None);
        }
    }
}

/// What becomes of something that can be put back.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Stage {
    /// The question is on the screen, and nothing of the project changes.
    Asked,
    /// It is in the files, which are being read again.
    Taken,
    /// It was declined. A line says that it is still there.
    Left,
    /// The line was closed.
    Hidden,
}
#[derive(Clone)]
pub(super) struct Standing {
    pub rescue: Arc<Rescue>,
    stage: Stage,
    since: Instant,
    /// When it was last seen whether the question was answered elsewhere, and what there was to see.
    seen: (Instant, String),
}
/// For each project that is open. Panes share their documents, so they share this too.
static STANDING: Mutex<Vec<Standing>> = Mutex::new(Vec::new());

fn standing() -> std::sync::MutexGuard<'static, Vec<Standing>> {
    STANDING.lock().unwrap_or_else(|e| e.into_inner())
}
/// Agents are told why they have to wait, for as long as they have to.
fn hold_agents(all: &[Standing]) {
    let why = all.iter().find(|s| matches!(s.stage, Stage::Asked | Stage::Taken)).map(|s| {
        format!("{} has unsaved changes from an earlier session that differ from the saved file. Nothing in this project can be changed or saved until a person answers the question \"{TITLE}\". It is shown over the board or schematic in the editor window on this computer: Restore takes the unsaved changes, and Keep saved files leaves the files as they are", s.rescue.names())
    });
    agents::hold(why);
}
fn put(rescue: Rescue, stage: Stage) {
    let mut all = standing();
    all.retain(|s| s.rescue.project != rescue.project);
    let seen = (Instant::now(), mark(&rescue, &settings()));
    all.push(Standing { rescue: Arc::new(rescue), stage, since: Instant::now(), seen });
    hold_agents(&all);
}
fn set(project: &Project, stage: Option<Stage>) {
    let mut all = standing();
    match stage {
        Some(stage) => all.iter_mut().filter(|s| s.rescue.project == *project).for_each(|s| (s.stage, s.since) = (stage, Instant::now())),
        None => all.retain(|s| s.rescue.project != *project),
    }
    hold_agents(&all);
}
/// Changes with every answer, and takes no time to find out.
fn mark(rescue: &Rescue, settings: &Settings) -> String {
    if !rescue.archives {
        return history_of(&rescue.project.file, settings).and_then(|(h, _)| h.newest()).map(|id| id.to_string()).unwrap_or_default();
    }
    let folder = crate::engine::kicad_settings();
    let kept = |k: &Kept| rescue.project.autosave(&k.file, &Settings { archives: true, ..settings.clone() }, folder.as_deref()).is_some_and(|f| f.is_file());
    rescue.documents().map(|k| if kept(k) { '1' } else { '0' }).collect()
}
/// What became of a question that came up by itself, when another window may have been answered: it still stands with
/// what there is now, or it is over and this can be had again. An error says nothing.
fn elsewhere(rescue: &Rescue, settings: &Settings) -> Result<Result<Rescue, Option<Rescue>>, String> {
    let file = &rescue.files[0].file;
    Ok(match newer(file, settings)?.rescue {
        Some(again) if !again.declined => Ok(again),
        Some(left) => Err(Some(left)),
        None => Err(put_by(file, settings)?),
    })
}
/// Looks for what can be put back, before a document that is not open yet is read. Nobody can have changed it then.
pub(super) fn look(files: &[PathBuf]) {
    for file in files.iter().filter(|f| is_document(f)) {
        let Some(project) = Project::of(file) else { continue };
        if crate::engine::any_open(project.dir()) {
            // They were asked when that was opened.
            continue;
        }
        set(&project, None);
        match newer(file, &settings()) {
            Ok(found) => {
                if !found.broken.is_empty() {
                    super::local_history::tell(found.broken.join("\n"));
                }
                if found.rescue.is_none() && found.broken.is_empty() && let Some((history, _)) = history_of(file, &settings()) {
                    // Else it would come back with the next change.
                    let _ = history.end_unanswered();
                }
                if let Some(rescue) = found.rescue {
                    if !rescue.declined {
                        rescue.stand(&settings());
                    }
                    let stage = if rescue.declined { Stage::Left } else { Stage::Asked };
                    put(rescue, stage);
                } else if let Ok(Some(rescue)) = put_by(file, &settings()) {
                    put(rescue, Stage::Left);
                }
            }
            Err(why) => super::local_history::tell(format!("It could not be seen whether {} has unsaved changes from an earlier session: {why}", file_name(file))),
        }
    }
}
/// A file was saved. What was declined can still be had, for it is not in what was saved.
pub(super) fn saved(files: &[PathBuf]) {
    let mut all = standing();
    for s in all.iter_mut().filter(|s| matches!(s.stage, Stage::Left | Stage::Hidden) && s.rescue.files.iter().any(|k| files.contains(&k.file))) {
        Arc::make_mut(&mut s.rescue).refresh();
    }
    all.retain(|s| s.rescue.documents().next().is_some());
    hold_agents(&all);
}

impl KicadBloodPane {
    pub(super) fn stands(&self) -> Option<Standing> {
        let all = standing();
        if all.is_empty() {
            return None;
        }
        let shown = self.sheets.values().map(|s| s.doc.path()).collect::<Vec<_>>();
        all.iter().find(|s| shown.iter().any(|f| f.starts_with(s.rescue.project.dir()))).cloned()
    }
    /// Whether the person has to answer first.
    pub(super) fn rescue_asked(&self) -> bool {
        self.stands().is_some_and(|s| s.stage == Stage::Asked)
    }
    pub(super) fn rescue_autosave(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        if !matches!(self.mode(), EditorMode::Pcb | EditorMode::Schematic) {
            return Err("Rescue is for a board or a schematic".into());
        }
        self.settle_saves()?;
        let file = self.sheet()?.doc.path().to_owned();
        let settings = settings();
        if !settings.on {
            return Err("Backups are off in KiCad's preferences, so nothing is saved automatically".into());
        }
        // What is unsaved now is no earlier session's, also when it was kept by itself.
        let open = self.open_unsaved(cx);
        let found = newer(&file, &settings)?;
        let left = || self.stands().filter(|s| matches!(s.stage, Stage::Left | Stage::Hidden)).map(|s| (*s.rescue).clone());
        let mine = open.iter().find(|o| o.0 == file).map(|o| o.1.as_bytes());
        let rescue = match found.rescue.or_else(left) {
            Some(rescue) => Some(rescue),
            None => match put_by(&file, &settings)? {
                Some(rescue) => Some(rescue),
                None => saved_over(&file, mine, &settings)?,
            },
        };
        let Some(mut rescue) = rescue else {
            return Err(found.broken.first().cloned().unwrap_or_else(|| format!("{} has no autosave that differs from it", file_name(&file))));
        };
        rescue.files.retain(|k| !open.iter().any(|(f, text)| *f == k.file && text.as_bytes() == k.text));
        if rescue.documents().next().is_none() {
            return Err(format!("The newest autosave of {} is what is open", file_name(&file)));
        }
        self.ask_rescue(rescue, cx);
        Ok(())
    }
    fn ask_rescue(&mut self, mut rescue: Rescue, cx: &mut Context<Self>) {
        rescue.refresh();
        if rescue.documents().next().is_none() {
            set(&rescue.project, None);
            self.message = Some("The files already have those changes".into());
            return self.show_everywhere(cx);
        }
        put(rescue, Stage::Asked);
        self.rescue_pick = None;
        self.show_everywhere(cx);
    }
    fn show_everywhere(&self, cx: &mut Context<Self>) {
        cx.notify();
        for pane in self.other_panes() {
            cx.defer(move |cx| pane.update(cx, |_, cx| cx.notify()));
        }
    }
    /// The open boards and sheets of all panes that have unsaved changes, with their text.
    fn open_unsaved(&mut self, cx: &mut Context<Self>) -> Vec<(PathBuf, String)> {
        let of = |p: &mut Self| -> Vec<(PathBuf, String)> {
            let sheets = p.sheets.values_mut().chain(p.parked_schematics.values_mut());
            sheets.filter_map(|s| if s.doc.unsaved_now() { Some((s.doc.path().to_owned(), s.doc.text().ok()?)) } else { None }).collect()
        };
        let mut all = of(self);
        for pane in self.other_panes() {
            for one in pane.update(cx, |p, _| of(p)) {
                if !all.iter().any(|a| a.0 == one.0) { all.push(one) }
            }
        }
        all
    }
    /// Another window of the program may have the same project, and have been answered. Then agents already work there,
    /// and this one asks no more. `at_once`: an answer is about to be given here.
    fn follow_answer(&mut self, at_once: bool, cx: &mut Context<Self>) {
        // What they asked for themselves is no question of both.
        let Some(s) = self.stands().filter(|s| s.stage == Stage::Asked && !s.rescue.over && !s.rescue.declined) else { return };
        if !at_once && s.seen.0.elapsed() < Duration::from_secs(1) {
            return;
        }
        let settings = settings();
        let now = mark(&s.rescue, &settings);
        if let Some(s) = standing().iter_mut().find(|o| o.rescue.project == s.rescue.project) {
            s.seen = (Instant::now(), now.clone());
        }
        if !at_once && now == s.seen.1 {
            return;
        }
        match elsewhere(&s.rescue, &settings) {
            Ok(Ok(again)) if again == *s.rescue => return,
            Ok(Ok(again)) => put(again, Stage::Asked),
            Ok(Err(left)) => {
                match left {
                    Some(left) => put(left, Stage::Left),
                    None => set(&s.rescue.project, None),
                }
                self.message = Some("It was answered in another window".into());
            }
            Err(_) => return,
        }
        self.show_everywhere(cx);
    }
    /// The person's answer.
    pub(super) fn rescue_answer(&mut self, restore: bool, cx: &mut Context<Self>) {
        self.follow_answer(true, cx);
        let Some(asked) = self.stands().filter(|s| s.stage == Stage::Asked) else { return };
        let (rescue, settings) = (asked.rescue, settings());
        let _turn = crate::engine::person_turn();
        if !restore {
            // What was saved over is no question the next time either.
            let done = if rescue.over { Ok(()) } else { decline(&rescue, &settings) };
            set(&rescue.project, Some(Stage::Left));
            self.message = done.err().map(|e| format!("The saved files are open. You may be asked once more: {e}"));
            return self.show_everywhere(cx);
        }
        // Not in the way any more, but for agents.
        set(&rescue.project, Some(Stage::Taken));
        match self.rescue_agreed(&rescue, &settings, cx) {
            Ok(folder) => self.message = Some(format!("{} is as it was {}. The saved files are in {}", rescue.names(), ago(rescue.at(), now()), folder.display())),
            Err(why) => {
                // They were changed since, so it is looked at anew.
                let file = rescue.files[0].file.clone();
                match newer(&file, &settings).ok().and_then(|f| f.rescue) {
                    Some(again) => put(again, Stage::Asked),
                    None => set(&rescue.project, None),
                }
                self.message = Some(why);
            }
        }
        self.show_everywhere(cx);
    }
    fn rescue_agreed(&mut self, rescue: &Rescue, settings: &Settings, cx: &mut Context<Self>) -> Result<PathBuf, String> {
        self.settle_saves()?;
        let (held, elsewhere) = (self.held(), self.held_elsewhere(cx));
        let of = |p: &Self| p.sheets.values().chain(p.parked_schematics.values()).filter(|s| rescue.files.iter().any(|k| k.file == s.doc.path())).map(|s| (s.doc.path().to_owned(), s.doc.handle(), s.tools.busy())).collect::<Vec<_>>();
        let here = of(self);
        if held || here.iter().any(|(_, doc, busy)| *busy || elsewhere.contains(doc)) {
            return Err("Nothing was replaced. Finish or close what is open over the drawing first, in every pane".into());
        }
        if let Some(sheet) = crate::engine::unsaved_apart()?.iter().find(|f| rescue.files.iter().any(|k| k.file == **f)) {
            return Err(format!("Nothing was replaced. An agent has changed {}. Save or revert the schematic first", file_name(sheet)));
        }
        let open: Vec<_> = self.open_unsaved(cx).into_iter().filter(|(f, _)| rescue.files.iter().any(|k| k.file == *f)).collect();
        let folder = take_back(rescue, &open, settings)?;
        for (file, ..) in &here {
            self.read_back(file.clone(), cx);
        }
        let mut done: Vec<PathBuf> = here.into_iter().map(|h| h.0).collect();
        for pane in self.other_panes() {
            let there: Vec<_> = of(pane.read(cx)).into_iter().map(|h| h.0).filter(|f| !done.contains(f)).collect();
            done.extend(there.iter().cloned());
            // That one looks at this pane too, which is in use until then.
            cx.defer(move |cx| pane.update(cx, |p, cx| there.into_iter().for_each(|f| p.read_back(f, cx))));
        }
        Ok(folder)
    }
    /// Lets agents go on once the files that were put back are what is open.
    pub(super) fn follow_rescue(&mut self, cx: &mut Context<Self>) {
        self.follow_answer(false, cx);
        let Some(s) = self.stands().filter(|s| s.stage == Stage::Taken) else { return };
        let behind = |p: &Self| p.sheets.values().chain(p.parked_schematics.values()).any(|d| rescue_has(&s.rescue, d.doc.path()) && d.doc.outside().is_some());
        let waits = behind(self) || self.other_panes().iter().any(|p| behind(p.read(cx)));
        // One that cannot be read says so itself, and is not waited for.
        if !waits || s.since.elapsed() > Duration::from_secs(30) {
            set(&s.rescue.project, None);
        }
    }
    pub(super) fn rescue_key(&mut self, key: &str, cx: &mut Context<Self>) {
        match key {
            "tab" | "left" | "right" => self.rescue_pick = Some(!self.rescue_pick.unwrap_or(false)),
            "enter" => {
                if let Some(restore) = self.rescue_pick.take() { self.rescue_answer(restore, cx) }
            }
            _ => return,
        }
        cx.notify();
    }
    /// Says that there is something to go back to, for a person who wanted the saved files at first.
    pub(super) fn rescue_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let s = self.stands().filter(|s| s.stage == Stage::Left)?;
        let t = self.theme;
        let (again, project) = (s.rescue.clone(), s.rescue.project.clone());
        Some(
            div().id("rescue-left").occlude().w_full().flex().flex_wrap().items_center().gap_2().px_2().py_1()
                .bg(t.raise()).border_1().border_color(t.warn()).text_color(t.text())
                .child(div().flex_1().min_w(px(180.)).child(format!("Unsaved changes in {} from {} were not restored.", s.rescue.names(), ago(s.rescue.at(), now()))))
                .child(div().id("rescue-again").flex_none().px_2().py(px(2.)).border_1().border_color(t.line()).cursor_pointer().hover(move |d| d.bg(t.hover())).child("Restore them…")
                    .on_click(cx.listener(move |this, _, _, cx| this.ask_rescue((*again).clone(), cx))))
                .child(div().id("rescue-hide").flex_none().p(px(3.)).cursor_pointer().hover(move |d| d.bg(t.hover()))
                    .tooltip(crate::ui::tooltip("Close. They stay in the local history until it is trimmed", None, t))
                    .child(crate::ui::icons::icon(crate::ui::icons::Icon::Close).size(px(13.)).text_color(t.dim()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        set(&project, Some(Stage::Hidden));
                        let settings = settings();
                        if let Some((history, _)) = history_of(&project.file, &settings)
                            && let Err(why) = history.let_go(None)
                        {
                            this.message = Some(why);
                        }
                        this.show_everywhere(cx);
                    })))
                .into_any_element(),
        )
    }
    pub(super) fn rescue_question(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let s = self.stands().filter(|s| s.stage == Stage::Asked)?;
        let t = self.theme;
        let button = |id: &'static str, label: &'static str, restore: bool| {
            let on = self.rescue_pick == Some(restore);
            div().id(id).px_3().py_1().flex_none().cursor_pointer().border_1().border_color(if on { t.accent() } else { t.line() })
                .map(|d| if restore { d.bg(t.accent()).text_color(t.on_accent()) } else { d.bg(t.raise()).text_color(t.text()).hover(move |d| d.bg(t.hover())) })
                .when(on, |d| d.border_color(t.text()))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| this.rescue_answer(restore, cx)))
        };
        let files = s.rescue.documents().map(|k| {
            let name = s.rescue.project.name(&k.file).unwrap_or_else(|| file_name(&k.file));
            div().flex().justify_between().gap_4().px_2().py_1()
                .child(div().min_w_0().truncate().child(name)).child(div().flex_none().text_color(t.dim()).child(match written(&k.file) {
                    Some(at) if at > k.at => format!("kept {}, file written {}", ago(k.at, now()), ago(at, now())),
                    _ => ago(k.at, now()),
                }))
        });
        let choice = "Restore first copies the files as they are now to a folder _restore_backup_… in the project, and then puts these changes in them. Keep saved files changes nothing, and File > Rescue Autosave still finds these changes.";
        let what = if s.rescue.older() {
            "These changes were never saved, and the files were written after them. Restoring them also takes back what was written since:"
        } else {
            "There are unsaved changes from an earlier session that are newer than the saved files:"
        };
        Some(
            div().absolute().inset_0().p(px(28.)).flex().items_center().justify_center().occlude().bg(t.overlay_backdrop()).child(
                div().id("rescue-question").w(px(520.)).max_w_full().max_h_full().flex().flex_col().overflow_hidden().bg(t.panel()).border_1().border_color(t.rule()).text_color(t.text()).text_size(px(12.))
                    .child(div().flex_none().px_3().py_2().bg(t.raise()).border_b_1().border_color(t.line()).child(TITLE))
                    .child(div().p_3().flex().flex_col().gap_3().min_h_0()
                        .child(what)
                        .child(div().id("rescue-files").max_h(px(180.)).overflow_y_scroll().border_1().border_color(t.line()).children(files))
                        .child(choice)
                        .child(div().text_color(t.dim()).child("Agents cannot change the project until you choose."))
                        // Why it did not work, which would be behind this.
                        .children(self.message.clone().map(|m| div().text_color(t.warn()).child(m))))
                    .child(div().flex_none().flex().justify_end().gap_2().px_3().py_2().bg(t.raise()).border_t_1().border_color(t.line())
                        .child(button("rescue-keep", "Keep saved files", false))
                        .child(button("rescue-restore", "Restore", true))),
            ).into_any_element(),
        )
    }
}
/// As KiCad calls it.
pub(super) const TITLE: &str = "Recover Unsaved Changes";
fn rescue_has(rescue: &Rescue, file: &Path) -> bool {
    rescue.files.iter().any(|k| k.file == file)
}

#[cfg(test)]
mod tests {
    use super::super::local_history::keep_saved;
    use super::*;
    use core::prelude::v1::test;

    fn aged(file: &Path, by: u64) {
        let time = std::time::SystemTime::now() - Duration::from_secs(by);
        std::fs::File::options().write(true).open(file).unwrap().set_modified(time).unwrap();
    }
    fn board(what: &str) -> String {
        format!("(kicad_pcb (title \"{what}\"))")
    }
    fn sheet(what: &str) -> String {
        format!("(kicad_sch (title \"{what}\"))")
    }
    fn read(file: &Path) -> String {
        std::fs::read_to_string(file).unwrap()
    }
    struct Made {
        _dir: tempfile::TempDir,
        pcb: PathBuf,
        sch: PathBuf,
        settings: Settings,
    }
    impl Made {
        fn new(archives: bool) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let at = dir.path().canonicalize().unwrap();
            let (pcb, sch) = (at.join("a.kicad_pcb"), at.join("a.kicad_sch"));
            for (file, text) in [(at.join("a.kicad_pro"), "{}".into()), (pcb.clone(), board("saved")), (sch.clone(), sheet("saved"))] {
                std::fs::write(&file, text).unwrap();
                aged(&file, 60);
            }
            Self { _dir: dir, pcb, sch, settings: Settings { archives, ..Default::default() } }
        }
        fn found(&self) -> Found {
            newer(&self.pcb, &self.settings).unwrap()
        }
        fn rescue(&self) -> Rescue {
            self.found().rescue.unwrap()
        }
        fn keep(&self, file: &Path, text: String) {
            keep_unsaved(file, text, &self.settings).unwrap();
        }
        fn history(&self) -> History {
            history_of(&self.pcb, &self.settings).unwrap().0
        }
        fn titles(&self) -> Vec<String> {
            self.history().snapshots().unwrap().into_iter().map(|s| s.title).collect()
        }
    }
    #[test]
    fn what_was_never_saved_comes_back_in_all_files_and_the_saved_ones_are_beside_them() {
        for archives in [false, true] {
            let m = Made::new(archives);
            assert!(m.found().rescue.is_none());
            m.keep(&m.pcb, board("saved"));
            assert!(m.found().rescue.is_none(), "the same as the file");
            m.keep(&m.pcb, board("older"));
            m.keep(&m.pcb, board("lost"));
            m.keep(&m.sch, sheet("lost"));
            // Also when only the other one is opened.
            let rescue = newer(&m.sch, &m.settings).unwrap().rescue.unwrap();
            assert_eq!(rescue, m.rescue());
            assert!(!rescue.declined);
            assert_eq!(rescue.names(), "a.kicad_pcb and 1 other file");
            let folder = take_back(&rescue, &[(m.pcb.clone(), board("open"))], &m.settings).unwrap();
            assert_eq!((read(&m.pcb), read(&m.sch)), (board("lost"), sheet("lost")));
            assert!(folder.file_name().unwrap().to_str().unwrap().starts_with("_restore_backup_20"));
            assert_eq!((read(&folder.join("a.kicad_pcb")), read(&folder.join("a.kicad_sch")), read(&folder.join("a.kicad_pro"))), (board("saved"), sheet("saved"), "{}".into()));
            assert!(m.found().rescue.is_none(), "it is asked once");
            if archives {
                assert_eq!(read(&folder.join("unsaved/a.kicad_pcb")), board("open"));
                continue;
            }
            let titles = m.titles();
            assert!(titles[0].starts_with("Restored from ") && titles[1] == "Pre-restore backup", "{titles:?}");
            let all = m.history();
            assert!(all.snapshots().unwrap().iter().any(|s| all.file(s.id, "a.kicad_pcb").unwrap().unwrap() == board("open").into_bytes()));
        }
    }
    #[test]
    fn a_file_written_after_the_autosave_is_not_replaced() {
        for archives in [false, true] {
            let m = Made::new(archives);
            m.keep(&m.pcb, board("saved"));
            m.keep(&m.pcb, board("autosaved"));
            std::fs::write(&m.pcb, board("saved by a command")).unwrap();
            assert!(m.found().rescue.is_none());
            aged(&m.pcb, 60);
            let rescue = m.rescue();
            assert_eq!(rescue.files[0].text, board("autosaved").into_bytes());
            std::fs::write(&m.pcb, board("written while they were asked")).unwrap();
            assert!(take_back(&rescue, &[], &m.settings).unwrap_err().contains("changed meanwhile"));
            assert_eq!(read(&m.pcb), board("written while they were asked"));
        }
    }
    #[test]
    fn what_was_declined_is_not_asked_about_again_and_can_still_be_had() {
        for archives in [false, true] {
            let m = Made::new(archives);
            m.keep(&m.pcb, board("lost"));
            decline(&m.rescue(), &m.settings).unwrap();
            assert_eq!(read(&m.pcb), board("saved"));
            let left = m.rescue();
            assert!(left.declined && left.files[0].text == board("lost").into_bytes());
            // KiCad has nothing to ask about either.
            if archives {
                assert!(!m.pcb.with_file_name("_autosave-a.kicad_pcb").exists());
            } else {
                assert_eq!(m.titles()[0], "Declined restore");
                assert_eq!(m.history().last_save("project"), Some(m.history().snapshots().unwrap()[0].id));
            }
            // Something newer is asked about.
            m.keep(&m.pcb, board("lost later"));
            let later = m.rescue();
            assert!(!later.declined && later.files[0].text == board("lost later").into_bytes());
            decline(&later, &m.settings).unwrap();
            take_back(&m.rescue(), &[], &m.settings).unwrap();
            assert_eq!(read(&m.pcb), board("lost later"));
            assert!(m.found().rescue.is_none());
        }
    }
    /// Two windows of the program on one project: the second one asks no more, and a late press there changes nothing.
    #[test]
    fn an_answer_in_another_window_counts_here_too() {
        for archives in [false, true] {
            for restore in [false, true] {
                let m = Made::new(archives);
                m.keep(&m.pcb, board("lost"));
                m.rescue().stand(&m.settings);
                let asked = m.rescue();
                let before = mark(&asked, &m.settings);
                assert_eq!(elsewhere(&asked, &m.settings).unwrap().unwrap(), asked, "nobody has answered");
                assert_eq!(mark(&asked, &m.settings), before);
                if restore { drop(take_back(&asked, &[], &m.settings).unwrap()) } else { decline(&asked, &m.settings).unwrap() }
                assert_ne!(mark(&asked, &m.settings), before, "{archives} {restore}");
                let left = elsewhere(&asked, &m.settings).unwrap().unwrap_err();
                assert_eq!(left.map(|l| l.files[0].text.clone()), (!restore).then(|| board("lost").into_bytes()), "{archives} {restore}");
                // An agent goes on in the window that was answered.
                std::fs::write(&m.pcb, board("by an agent")).unwrap();
                keep_saved(&[m.pcb.clone()], &m.settings).unwrap();
                assert!(elsewhere(&asked, &m.settings).unwrap().is_err(), "{archives} {restore}");
            }
        }
    }
    #[test]
    fn another_program_does_not_answer_for_the_person() {
        let m = Made::new(false);
        m.keep(&m.pcb, board("lost"));
        m.rescue().stand(&m.settings);
        std::fs::write(&m.pcb, board("pulled")).unwrap();
        let asked = m.rescue();
        assert!(!asked.declined && !asked.over && asked.files[0].text == board("lost").into_bytes());
        decline(&asked, &m.settings).unwrap();
        assert!(m.found().rescue.is_none() && put_by(&m.pcb, &m.settings).unwrap().is_some());
        std::fs::write(&m.pcb, board("pulled again")).unwrap();
        assert!(m.found().rescue.is_none(), "it is answered");
        std::thread::sleep(Duration::from_millis(1100));
        // The next one is a question of its own, and a save of the same kind of document answers it.
        m.keep(&m.pcb, board("lost later"));
        m.rescue().stand(&m.settings);
        std::fs::write(&m.pcb, board("pulled once more")).unwrap();
        assert!(!m.rescue().declined);
        std::fs::write(&m.pcb, board("lost later")).unwrap();
        assert!(m.found().rescue.is_none(), "the file has it");
        std::fs::write(&m.pcb, board("saved")).unwrap();
        keep_saved(&[m.pcb.clone()], &m.settings).unwrap();
        std::fs::write(&m.pcb, board("pulled")).unwrap();
        assert!(m.found().rescue.is_none());
        // That save was by an editor that did not ask, so it is offered all the same.
        assert_eq!(put_by(&m.pcb, &m.settings).unwrap().unwrap().files[0].text, board("lost later").into_bytes());
    }
    /// Whatever is done later, also by agents that work for days while the history is trimmed.
    #[test]
    fn what_was_declined_outlives_later_work_and_trimming() {
        let m = Made::new(false);
        let noise = |i: u64| (0..3000u64).map(|k| format!("{:x}", (i * 3000 + k).wrapping_mul(0x9E37_79B9_7F4A_7C15))).collect::<String>();
        m.keep(&m.pcb, board("lost"));
        m.keep(&m.sch, sheet("lost"));
        decline(&m.rescue(), &m.settings).unwrap();
        for i in 0..12 {
            m.keep(&m.pcb, board(&format!("unsaved {}", noise(2 * i))));
            std::fs::write(&m.pcb, board(&format!("saved {}", noise(2 * i + 1)))).unwrap();
            keep_saved(&[m.pcb.clone()], &m.settings).unwrap();
        }
        let before = m.titles().len();
        let ids: Vec<_> = m.history().snapshots().unwrap().iter().map(|v| v.id.to_string()).collect();
        m.history().trim(60_000).unwrap();
        assert!(m.titles().len() < before, "it was trimmed");
        assert!(!m.titles().contains(&DECLINED.to_owned()), "what is around it is gone");
        assert!(m.found().rescue.is_none());
        let rescue = put_by(&m.pcb, &m.settings).unwrap().unwrap();
        let has: Vec<_> = rescue.documents().map(|k| (k.file.clone(), String::from_utf8(k.text.clone()).unwrap())).collect();
        assert_eq!(has, [(m.pcb.clone(), board("lost")), (m.sch.clone(), sheet("lost"))]);
        assert!(rescue.over && !ids.contains(&rescue.from), "every version was written anew");
        take_back(&rescue, &[], &m.settings).unwrap();
        assert_eq!((read(&m.pcb), read(&m.sch)), (board("lost"), sheet("lost")));
        std::fs::write(&m.pcb, board("later")).unwrap();
        assert!(put_by(&m.pcb, &m.settings).unwrap().is_none(), "it was taken back");
    }
    /// On a computer without a window agents go on with the saved files, and nobody has answered.
    #[test]
    fn the_question_stands_however_often_the_files_are_written_and_the_history_is_trimmed() {
        let m = Made::new(false);
        keep_saved(&[m.pcb.clone()], &m.settings).unwrap();
        std::thread::sleep(Duration::from_millis(1100));
        m.keep(&m.pcb, board("lost"));
        m.keep(&m.sch, sheet("lost"));
        m.rescue().stand(&m.settings);
        let from = m.rescue().from;
        for i in 0..5 {
            std::fs::write(&m.pcb, board(&format!("agent {i}"))).unwrap();
            std::fs::write(&m.sch, sheet(&format!("agent {i}"))).unwrap();
            let asked = m.rescue();
            assert!(!asked.declined && asked.documents().count() == 2, "{i}");
        }
        // As KiCad trims: a version with a tag goes below the others, by the name of the tag. Every tag goes with its version.
        let repo = git2::Repository::open(m.pcb.with_file_name(".history")).unwrap();
        let (kept, saved) = (m.history().unanswered().unwrap(), m.history().last_save("pcb").unwrap());
        let mut parent: Option<git2::Oid> = None;
        for (id, added) in [(kept, None), (saved, Some("refs/tags/Save_pcb_1"))] {
            let old = repo.find_commit(id).unwrap();
            let before = parent.map(|p| repo.find_commit(p).unwrap());
            let new = repo.commit(None, &old.author(), &old.committer(), old.message().unwrap(), &old.tree().unwrap(), &before.iter().collect::<Vec<_>>()).unwrap();
            let tags = repo.references_glob("refs/tags/*").unwrap().flatten().filter(|t| t.target() == Some(id)).map(|t| t.name().unwrap().to_owned()).collect::<Vec<_>>();
            assert!(tags.len() >= if added.is_none() { 3 } else { 1 }, "{tags:?}");
            tags.iter().map(String::as_str).chain(added).for_each(|t| drop(repo.reference(t, new, true, "").unwrap()));
            parent = Some(new);
        }
        let head = repo.find_reference("HEAD").unwrap().resolve().unwrap().name().unwrap().to_owned();
        repo.reference(&head, parent.unwrap(), true, "").unwrap();
        let asked = m.rescue();
        assert!(!asked.declined && asked.from != from);
        assert_eq!(asked.documents().map(|k| k.text.clone()).collect::<Vec<_>>(), [board("lost").into_bytes(), sheet("lost").into_bytes()]);
        let folder = take_back(&asked, &[], &m.settings).unwrap();
        assert_eq!((read(&m.pcb), read(&folder.join("a.kicad_pcb"))), (board("lost"), board("agent 4")));
        assert_eq!((read(&m.sch), read(&folder.join("a.kicad_sch"))), (sheet("lost"), sheet("agent 4")));
        assert!(m.found().rescue.is_none());
    }
    #[test]
    fn what_waits_still_does_after_another_format_of_backups_was_chosen() {
        for archives in [false, true] {
            let m = Made::new(archives);
            m.keep(&m.pcb, board("lost"));
            let other = Settings { archives: !archives, ..m.settings.clone() };
            let rescue = newer(&m.pcb, &other).unwrap().rescue.unwrap();
            decline(&rescue, &other).unwrap();
            let left = newer(&m.pcb, &other).unwrap().rescue.unwrap();
            assert!(left.declined);
            take_back(&left, &[], &other).unwrap();
            assert_eq!(read(&m.pcb), board("lost"));
            assert!(newer(&m.pcb, &other).unwrap().rescue.is_none() && m.found().rescue.is_none());
        }
    }
    #[test]
    fn a_second_no_keeps_what_the_first_one_was_about() {
        for archives in [false, true] {
            let m = Made::new(archives);
            for what in ["first", "second"] {
                // An autosave waits for some seconds, and a version's time has no parts of one.
                std::thread::sleep(Duration::from_millis(1100));
                m.keep(&m.pcb, board(what));
                decline(&m.rescue(), &m.settings).unwrap();
            }
            if archives {
                let all: Vec<_> = std::fs::read_dir(m.pcb.parent().unwrap()).unwrap().flatten().map(|f| f.path()).filter(|f| file_name(f).starts_with("_declined-")).map(|f| read(&f)).collect();
                assert!(all.len() == 2 && all.contains(&board("first")) && all.contains(&board("second")), "{all:?}");
            } else {
                assert_eq!(m.history().all_put_by().unwrap().len(), 2);
                take_back(&put_by(&m.pcb, &m.settings).unwrap().unwrap(), &[], &m.settings).unwrap();
                assert_eq!(read(&m.pcb), board("second"));
                assert_eq!(put_by(&m.pcb, &m.settings).unwrap().unwrap().files[0].text, board("first").into_bytes());
            }
        }
    }
    /// The sheet's autosave carries the board's text of before, which does not make that newer than the file.
    #[test]
    fn a_version_of_another_document_makes_nothing_newer() {
        let m = Made::new(false);
        m.keep(&m.pcb, board("older"));
        std::thread::sleep(Duration::from_millis(1100));
        std::fs::write(&m.pcb, board("by an agent")).unwrap();
        std::thread::sleep(Duration::from_millis(1100));
        m.keep(&m.sch, sheet("lost"));
        let rescue = m.rescue();
        assert_eq!(rescue.files.iter().map(|k| &k.file).collect::<Vec<_>>(), [&m.sch]);
    }
    #[test]
    fn what_was_saved_over_can_still_be_had() {
        for archives in [false, true] {
            let m = Made::new(archives);
            m.keep(&m.pcb, board("lost"));
            let mut left = m.rescue();
            decline(&left, &m.settings).unwrap();
            std::fs::write(&m.pcb, board("saved after")).unwrap();
            keep_saved(&[m.pcb.clone()], &m.settings).unwrap();
            assert!(m.found().rescue.is_none(), "nobody is asked");
            left.refresh();
            let over = saved_over(&m.pcb, None, &m.settings).unwrap().unwrap();
            assert!(left.over && over.over);
            assert_eq!((&left.files[0].text, &left.files[0].disk), (&over.files[0].text, &over.files[0].disk));
            assert!(saved_over(&m.pcb, Some(board("lost").as_bytes()), &m.settings).unwrap().is_none(), "it is what is open");
            let folder = take_back(&over, &[], &m.settings).unwrap();
            assert_eq!((read(&m.pcb), read(&folder.join("a.kicad_pcb"))), (board("lost"), board("saved after")));
            left.refresh();
            assert!(left.files.is_empty());
        }
        // Something that does not ask saved first, as an agent through another editor did.
        let m = Made::new(false);
        m.keep(&m.pcb, board("lost"));
        std::fs::write(&m.pcb, board("by an agent")).unwrap();
        keep_saved(&[m.pcb.clone()], &m.settings).unwrap();
        assert!(m.found().rescue.is_none());
        assert_eq!(saved_over(&m.pcb, None, &m.settings).unwrap().unwrap().files[0].text, board("lost").into_bytes());
    }
    #[test]
    fn what_cannot_be_read_is_told_and_the_rest_is_offered() {
        for archives in [false, true] {
            let m = Made::new(archives);
            m.keep(&m.pcb, "(kicad_pcb (title \"cut o".into());
            let found = m.found();
            assert!(found.rescue.is_none());
            assert!(found.broken[0].contains("a.kicad_pcb has unsaved changes from just now that cannot be read, so the saved file is open"), "{:?}", found.broken);
            m.keep(&m.sch, sheet("lost"));
            let found = m.found();
            assert_eq!(found.broken.len(), 1);
            assert_eq!(found.rescue.unwrap().files.iter().map(|k| k.file.clone()).collect::<Vec<_>>(), [m.sch.clone()]);
        }
    }
    #[test]
    fn what_the_person_gave_up_is_not_offered() {
        for archives in [false, true] {
            let m = Made::new(archives);
            m.keep(&m.pcb, board("given up"));
            m.keep(&m.sch, sheet("lost"));
            given_up(&[m.pcb.clone()], &m.settings);
            assert_eq!(m.rescue().files.iter().map(|k| k.file.clone()).collect::<Vec<_>>(), [m.sch.clone()]);
            given_up(&[m.sch.clone()], &m.settings);
            assert!(m.found().rescue.is_none());
        }
    }
    /// The board was kept, and then written without an editor. A question about a sheet comes up later: it is not about that board.
    #[test]
    fn a_question_about_one_file_offers_no_older_version_of_another() {
        let m = Made::new(false);
        m.keep(&m.pcb, board("kept"));
        std::thread::sleep(Duration::from_millis(1100));
        std::fs::write(&m.pcb, board("newer")).unwrap();
        assert!(m.found().rescue.is_none());
        std::thread::sleep(Duration::from_millis(1100));
        m.keep(&m.sch, sheet("lost"));
        for _ in 0..3 {
            let rescue = m.rescue();
            assert_eq!(rescue.names(), "a.kicad_sch");
            rescue.stand(&m.settings);
        }
        take_back(&m.rescue(), &[], &m.settings).unwrap();
        assert_eq!((read(&m.pcb), read(&m.sch)), (board("newer"), sheet("lost")));
        assert!(m.found().rescue.is_none());
    }
    /// An editor that asks nobody keeps more while the question is open. At the next look that is part of it.
    #[test]
    fn what_is_kept_while_a_question_is_open_joins_it() {
        let m = Made::new(false);
        m.keep(&m.sch, sheet("lost"));
        m.rescue().stand(&m.settings);
        std::thread::sleep(Duration::from_millis(1100));
        m.keep(&m.pcb, board("lost"));
        let both = m.rescue();
        assert_eq!(both.names(), "a.kicad_pcb and 1 other file");
        both.stand(&m.settings);
        std::thread::sleep(Duration::from_millis(1100));
        for file in [&m.pcb, &m.sch] {
            std::fs::write(file, if *file == m.pcb { board("elsewhere") } else { sheet("elsewhere") }).unwrap();
        }
        let both = m.rescue();
        assert!(!both.declined);
        take_back(&both, &[], &m.settings).unwrap();
        assert_eq!((read(&m.pcb), read(&m.sch)), (board("lost"), sheet("lost")));
        assert!(m.found().rescue.is_none());
    }
    /// KiCad 17.6 opens a project that an agent wrote while nobody had answered: it asks nothing, and calls all saved.
    #[test]
    fn kicad_does_not_answer_for_the_person() {
        let m = Made::new(false);
        keep_saved(&[m.pcb.clone()], &m.settings).unwrap();
        std::thread::sleep(Duration::from_millis(1100));
        m.keep(&m.pcb, board("lost"));
        m.rescue().stand(&m.settings);
        let title = format!("{WRITTEN}: a.kicad_pcb");
        for i in 0..2 {
            std::thread::sleep(Duration::from_millis(1100));
            let text = board(&format!("agent {i}"));
            std::fs::write(&m.pcb, &text).unwrap();
            record(&m.history(), &[("a.kicad_pcb".into(), text.into_bytes())], &title, Some("project")).unwrap();
            for asked in [m.rescue(), { std::fs::write(&m.pcb, board("later")).unwrap(); m.rescue() }] {
                assert!(!asked.declined && asked.files[0].text == board("lost").into_bytes(), "{i}");
            }
        }
        // Once the file has it, it is over, whatever is changed next.
        std::fs::write(&m.pcb, board("lost")).unwrap();
        assert!(m.found().rescue.is_none());
        m.history().end_unanswered().unwrap();
        assert!(m.history().unanswered().is_none() && !m.history().all_put_by().unwrap().is_empty());
        std::fs::write(&m.pcb, board("next")).unwrap();
        assert!(m.found().rescue.is_none());
    }
    /// The same with histories that KiCad 17.6 has handled. The name of a folder says whether it must ask.
    #[test]
    #[ignore = "requires KICAD_QUESTIONS and cp"]
    fn questions_stand_in_histories_that_kicad_has_handled() {
        for from in std::fs::read_dir(std::env::var_os("KICAD_QUESTIONS").unwrap()).unwrap().map(|f| f.unwrap().path()) {
            let pcb = std::fs::read_dir(&from).unwrap().map(|f| f.unwrap().path()).find(|f| f.extension().is_some_and(|e| e == "kicad_pro")).unwrap().with_extension("kicad_pcb");
            let found = newer(&pcb, &Settings::default()).unwrap();
            let asks = found.rescue.as_ref().is_some_and(|r| !r.declined);
            println!("{from:?}: asks {asks}, {:?}", found.rescue.map(|r| r.names()));
            assert_eq!(asks, from.to_string_lossy().ends_with("-asks"), "{from:?}");
        }
    }
    /// Projects as KiCad left them, some with unsaved changes at the top of their history.
    #[test]
    #[ignore = "requires KICAD_HISTORIES, cp and the projects' own file times"]
    fn histories_that_kicad_left_are_offered_and_restored() {
        let (mut offered, mut none) = (0, 0);
        for from in std::fs::read_dir(std::env::var_os("KICAD_HISTORIES").unwrap()).unwrap().map(|f| f.unwrap().path()) {
            let dir = tempfile::tempdir().unwrap();
            let to = dir.path().canonicalize().unwrap().join("p");
            assert!(std::process::Command::new("cp").arg("-a").args([&from, &to]).status().unwrap().success());
            let pcb = std::fs::read_dir(&to).unwrap().map(|f| f.unwrap().path()).find(|f| f.extension().is_some_and(|e| e == "kicad_pcb")).unwrap();
            let settings = Settings::default();
            let (history, project) = history_of(&pcb, &settings).unwrap();
            let newest = history.snapshots().unwrap().remove(0);
            let found = newer(&pcb, &settings).unwrap();
            assert!(found.broken.is_empty(), "{from:?}: {:?}", found.broken);
            if newest.title != "Autosave" {
                assert!(found.rescue.is_none(), "{from:?}");
                none += 1;
                continue;
            }
            let rescue = found.rescue.unwrap_or_else(|| panic!("{from:?}"));
            let folder = take_back(&rescue, &[], &settings).unwrap();
            for k in &rescue.files {
                let name = project.name(&k.file).unwrap();
                assert_eq!(std::fs::read(&k.file).unwrap(), history.file(newest.id, &name).unwrap().unwrap(), "{from:?} {name}");
                assert_eq!(std::fs::read(folder.join(&name)).unwrap(), std::fs::read(from.join(&name)).unwrap(), "{from:?} {name}");
            }
            assert!(newer(&pcb, &settings).unwrap().rescue.is_none());
            offered += 1;
        }
        println!("{offered} offered and restored, {none} with nothing to offer");
        assert!(offered > 0 && none > 0);
    }
    #[test]
    fn days_have_their_dates() {
        assert_eq!([0, 59, 11_016, 20_820, 20_454].map(date), [(1970, 1, 1), (1970, 3, 1), (2000, 2, 29), (2027, 1, 2), (2026, 1, 1)]);
    }
    #[test]
    fn nothing_is_replaced_when_there_is_no_backup() {
        for archives in [false, true] {
            let m = Made::new(archives);
            m.keep(&m.pcb, board("lost"));
            let rescue = m.rescue();
            assert!(take_back(&Rescue { project: Project { file: m.pcb.with_file_name("none").join("a.kicad_pro") }, ..rescue }, &[], &m.settings).is_err());
            assert_eq!(read(&m.pcb), board("saved"));
        }
    }
}
