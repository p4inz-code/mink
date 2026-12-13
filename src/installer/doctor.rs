//! The Doctor: looks at an install and says, in plain words, what is fine and what is not.
//!
//! It reads the install folder and asks the machine (through [`Host`]) about the PATH, the `.mink` file
//! type and the Apps & features entry. It changes nothing. Each problem it finds may carry a [`Fix`]; the
//! fixes are run separately (see `fixes`), one at a time, so nothing happens before the user clicks.

use std::fs;
use std::path::{Path, PathBuf};

use super::engine::{self, Layout, Record};
use super::host::Host;
use super::manifest::{Manifest, MANIFEST_NAME};
use crate::setup::path_contains;

/// How a check came out. The page always shows these as words, never colour alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Nothing to do.
    Ok,
    /// Works, but something is not as expected.
    Warning,
    /// Something is broken.
    Problem,
}

impl State {
    /// The word shown to the user.
    pub fn word(self) -> &'static str {
        match self {
            State::Ok => "OK",
            State::Warning => "Warning",
            State::Problem => "Problem",
        }
    }
}

/// Where a check is listed on the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    /// The installed files.
    Files,
    /// What MINK is wired into in Windows.
    Windows,
    /// Editors.
    Editor,
    /// Other MINK installs, space, permissions.
    Other,
}

impl Group {
    /// The heading shown to the user.
    pub fn title(self) -> &'static str {
        match self {
            Group::Files => "Files",
            Group::Windows => "Windows",
            Group::Editor => "Editor",
            Group::Other => "Other",
        }
    }
}

/// How much a fix can affect things outside MINK's own folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Risk {
    /// Only MINK's own files and entries.
    Safe,
    /// Changes something shared, such as the PATH order.
    Careful,
    /// Removes something.
    Risky,
}

impl Risk {
    /// The word shown to the user.
    pub fn word(self) -> &'static str {
        match self {
            Risk::Safe => "Safe",
            Risk::Careful => "Careful",
            Risk::Risky => "Risky",
        }
    }
}

/// What a fix does. See `fixes::apply`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FixId {
    /// Write `mink-install.json` again from what is on disk.
    RewriteRecord,
    /// Copy the default version's `mink.exe` over the launcher.
    RestoreLauncher,
    /// Point `default-version.txt` at the newest installed version.
    SetDefault,
    /// Put the install's `bin` on the user PATH.
    AddToPath,
    /// Move the install's `bin` to the front of the user PATH.
    MovePathFirst,
    /// Register the `.mink` file type again.
    RegisterFileType,
    /// Write the Apps & features entry again.
    WriteAppsEntry,
    /// Install the versions again from a payload folder.
    ReinstallFromPayload,
    /// Delete a `mink.exe` that another folder on the PATH holds.
    RemoveOtherCopy(PathBuf),
}

/// A fix offered for a check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fix {
    /// What to do.
    pub id: FixId,
    /// How risky it is.
    pub risk: Risk,
    /// The button text.
    pub label: String,
}

/// One line of the report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    /// A stable name, for tests and for the page.
    pub id: &'static str,
    /// Where it is listed.
    pub group: Group,
    /// A short title.
    pub title: String,
    /// What was found, in a sentence.
    pub detail: String,
    /// The result.
    pub state: State,
    /// The fix, when there is one.
    pub fix: Option<Fix>,
}

impl Check {
    fn new(id: &'static str, group: Group, title: &str, state: State, detail: impl Into<String>) -> Self {
        Self { id, group, title: title.to_string(), detail: detail.into(), state, fix: None }
    }

    fn with_fix(mut self, id: FixId, risk: Risk, label: &str) -> Self {
        self.fix = Some(Fix { id, risk, label: label.to_string() });
        self
    }
}

/// How much free space an install needs to stay comfortable.
const LOW_SPACE: u64 = 100 * 1024 * 1024;

/// Looks at the install in `layout` and returns the report.
pub fn run(layout: &Layout, host: &dyn Host) -> Vec<Check> {
    let mut out = Vec::new();
    let record = Record::read(&layout.record_path());
    out.push(check_record(layout, record.as_ref()));
    let versions: Vec<String> = match &record {
        Some(r) => r.versions.clone(),
        None => engine::list_versions(layout),
    };
    out.push(check_versions(layout, &versions));
    out.push(check_default(layout, &versions));
    out.push(check_launcher(layout));
    out.push(check_runs(layout, host));
    let wants_path = record.as_ref().map(|r| r.choices.add_to_path || r.path_added).unwrap_or(true);
    out.extend(check_path(layout, host, wants_path));
    let wants_type = record.as_ref().map(|r| r.choices.file_type).unwrap_or(true);
    out.push(check_file_type(layout, host, wants_type));
    out.push(check_apps_entry(layout, host));
    out.push(check_writable(layout));
    out.push(check_space(layout, host));
    out
}

fn check_record(layout: &Layout, record: Option<&Record>) -> Check {
    let title = "Install record";
    if !layout.root.is_dir() {
        return Check::new("files.record", Group::Files, title, State::Problem, format!("The install folder {} does not exist.", layout.root.display()));
    }
    match record {
        Some(r) => Check::new("files.record", Group::Files, title, State::Ok, format!("MINK {} is recorded in {}.", r.default, layout.record_path().display())),
        None => {
            let found = engine::list_versions(layout);
            let c = Check::new("files.record", Group::Files, title, State::Problem, "mink-install.json is missing or damaged, so removal could not follow what was set up.");
            if found.is_empty() {
                c.with_fix(FixId::ReinstallFromPayload, Risk::Safe, "Reinstall from the setup files")
            } else {
                c.with_fix(FixId::RewriteRecord, Risk::Safe, "Write the record again")
            }
        }
    }
}

fn check_versions(layout: &Layout, versions: &[String]) -> Check {
    let title = "Program files";
    if versions.is_empty() {
        return Check::new("files.versions", Group::Files, title, State::Problem, "No installed version was found.")
            .with_fix(FixId::ReinstallFromPayload, Risk::Safe, "Reinstall from the setup files");
    }
    let mut missing = Vec::new();
    let mut changed = Vec::new();
    let mut unchecked = 0usize;
    let mut checked = 0usize;
    for version in versions {
        if !engine::is_version_name(version) {
            changed.push(format!("{version} (not a valid version name)"));
            continue;
        }
        let dir = layout.version_dir(version);
        if !dir.is_dir() {
            missing.push(version.clone());
            continue;
        }
        let manifest_path = dir.join(MANIFEST_NAME);
        let manifest = fs::read_to_string(&manifest_path).ok().and_then(|t| Manifest::parse(&t).ok());
        let Some(manifest) = manifest else {
            unchecked += 1;
            continue;
        };
        checked += manifest.files.len();
        let version_files: Vec<_> = manifest.files.iter().filter(|f| !f.path.starts_with("windows/")).collect();
        for file in version_files {
            let path = dir.join(file.path.replace('/', "\\"));
            match fs::read(&path) {
                Err(_) => changed.push(format!("{version}: {} is missing", file.path)),
                Ok(bytes) => {
                    if bytes.len() as u64 != file.size || crate::package::sha256::hex_digest(&bytes) != file.sha256 {
                        changed.push(format!("{version}: {} was changed", file.path));
                    }
                }
            }
        }
    }
    if missing.is_empty() && changed.is_empty() {
        let note = if unchecked > 0 { format!(" ({unchecked} version(s) have no manifest to compare with)") } else { String::new() };
        return Check::new("files.versions", Group::Files, title, State::Ok, format!("{} installed version(s) checked against their manifests, {checked} entries{note}.", versions.len()));
    }
    let mut parts = Vec::new();
    if !missing.is_empty() {
        parts.push(format!("missing version folder(s): {}", missing.join(", ")));
    }
    if !changed.is_empty() {
        let shown: Vec<_> = changed.iter().take(3).cloned().collect();
        let more = if changed.len() > 3 { format!(" and {} more", changed.len() - 3) } else { String::new() };
        parts.push(format!("{}{more}", shown.join("; ")));
    }
    Check::new("files.versions", Group::Files, title, State::Problem, parts.join(". ") + ".")
        .with_fix(FixId::ReinstallFromPayload, Risk::Safe, "Restore the files from the setup files")
}

fn check_default(layout: &Layout, versions: &[String]) -> Check {
    let title = "Default version";
    let named = fs::read_to_string(layout.default_path()).ok().map(|t| t.trim().to_string());
    match named {
        Some(name) if versions.contains(&name) && layout.version_dir(&name).is_dir() => {
            Check::new("files.default", Group::Files, title, State::Ok, format!("The launcher runs MINK {name}."))
        }
        Some(name) => {
            let c = Check::new("files.default", Group::Files, title, State::Problem, format!("default-version.txt names {name}, which is not installed."));
            if versions.is_empty() { c } else { c.with_fix(FixId::SetDefault, Risk::Safe, "Use the newest installed version") }
        }
        None => {
            let c = Check::new("files.default", Group::Files, title, State::Problem, "default-version.txt is missing.");
            if versions.is_empty() { c } else { c.with_fix(FixId::SetDefault, Risk::Safe, "Use the newest installed version") }
        }
    }
}

fn default_exe(layout: &Layout) -> Option<PathBuf> {
    let name = fs::read_to_string(layout.default_path()).ok()?.trim().to_string();
    if !engine::is_version_name(&name) {
        return None;
    }
    let exe = layout.version_dir(&name).join("bin").join("mink.exe");
    exe.is_file().then_some(exe)
}

fn check_launcher(layout: &Layout) -> Check {
    let title = "Launcher";
    let shim = layout.shim();
    if !shim.is_file() {
        let c = Check::new("files.launcher", Group::Files, title, State::Problem, format!("{} is missing.", shim.display()));
        return if default_exe(layout).is_some() { c.with_fix(FixId::RestoreLauncher, Risk::Safe, "Copy the launcher again") } else { c };
    }
    match default_exe(layout) {
        Some(exe) => {
            let same = fs::read(&shim).ok() == fs::read(&exe).ok();
            if same {
                Check::new("files.launcher", Group::Files, title, State::Ok, "The launcher matches the default version.")
            } else {
                Check::new("files.launcher", Group::Files, title, State::Warning, "The launcher is not a copy of the default version's mink.exe.")
                    .with_fix(FixId::RestoreLauncher, Risk::Safe, "Copy the launcher again")
            }
        }
        None => Check::new("files.launcher", Group::Files, title, State::Warning, "The default version's mink.exe was not found to compare with."),
    }
}

fn check_runs(layout: &Layout, host: &dyn Host) -> Check {
    let title = "Runs";
    let shim = layout.shim();
    if !shim.is_file() {
        return Check::new("other.runs", Group::Other, title, State::Problem, "There is no launcher to run.");
    }
    match host.run_version(&shim) {
        Ok(text) => Check::new("other.runs", Group::Other, title, State::Ok, format!("mink --version prints: {text}")),
        Err(why) => Check::new("other.runs", Group::Other, title, State::Problem, format!("mink --version failed: {why}")),
    }
}

fn split_path(text: &str) -> Vec<String> {
    text.split(';').map(|e| e.trim().trim_matches('"').to_string()).filter(|e| !e.is_empty()).collect()
}

fn norm(text: &str) -> String {
    text.trim_end_matches(['\\', '/']).replace('/', "\\").to_ascii_lowercase()
}

fn holds_mink(dir: &str) -> bool {
    let d = Path::new(dir);
    d.join("mink.exe").is_file() || d.join("mink.cmd").is_file()
}

fn check_path(layout: &Layout, host: &dyn Host, wanted: bool) -> Vec<Check> {
    let mut out = Vec::new();
    let title = "PATH";
    let user = host.user_path();
    let machine = host.machine_path();
    let (Ok(user), machine) = (user, machine) else {
        out.push(Check::new("windows.path", Group::Windows, title, State::Warning, "The PATH could not be read."));
        return out;
    };
    let user = user.unwrap_or_default();
    let machine = machine.ok().flatten().unwrap_or_default();
    let bin = layout.bin_dir();
    let times = split_path(&user).iter().filter(|e| norm(e) == norm(&bin.display().to_string())).count();
    if !wanted && times == 0 {
        out.push(Check::new("windows.path", Group::Windows, title, State::Ok, "MINK was not added to the PATH, as chosen."));
    } else if times == 0 {
        out.push(
            Check::new("windows.path", Group::Windows, title, State::Problem, format!("{} is not on your PATH, so `mink` is not found in a new terminal.", bin.display()))
                .with_fix(FixId::AddToPath, Risk::Careful, "Add MINK to your PATH"),
        );
    } else if times > 1 {
        out.push(Check::new("windows.path", Group::Windows, title, State::Warning, format!("{} is on your PATH {times} times.", bin.display())));
    } else {
        out.push(Check::new("windows.path", Group::Windows, title, State::Ok, format!("{} is on your PATH.", bin.display())));
    }

    // Another MINK on the PATH. Windows searches the machine PATH first, then the user PATH.
    let ours = norm(&bin.display().to_string());
    let mut order: Vec<(String, bool)> = Vec::new();
    for e in split_path(&machine) {
        order.push((e, false));
    }
    for e in split_path(&user) {
        order.push((e, true));
    }
    let our_index = order.iter().position(|(e, _)| norm(e) == ours);
    let mut shadows = Vec::new();
    let mut later = Vec::new();
    for (i, (entry, in_user)) in order.iter().enumerate() {
        if norm(entry) == ours || !holds_mink(entry) {
            continue;
        }
        let first = our_index.map_or(true, |o| i < o);
        if first {
            shadows.push((entry.clone(), *in_user));
        } else {
            later.push(entry.clone());
        }
    }
    let title = "Other MINK on PATH";
    if let Some((dir, in_user)) = shadows.first() {
        let mut c = Check::new(
            "windows.shadow",
            Group::Other,
            title,
            State::Warning,
            format!("{} also holds a MINK and comes before this install on the PATH, so it runs first.", dir),
        );
        // Moving ours first only helps when ours is in the user PATH and the other is too.
        if times >= 1 && *in_user {
            c = c.with_fix(FixId::MovePathFirst, Risk::Careful, "Put this MINK first on the PATH");
        }
        out.push(c);
        // Every shadowing copy can be removed, but only as its own risky step.
        for (dir, _) in &shadows {
            let exe = Path::new(dir).join("mink.exe");
            if exe.is_file() {
                out.push(
                    Check::new("windows.shadow_copy", Group::Other, "Old MINK copy", State::Warning, format!("{} is another copy of MINK.", exe.display()))
                        .with_fix(FixId::RemoveOtherCopy(exe), Risk::Risky, "Delete that mink.exe"),
                );
            }
        }
    } else if !later.is_empty() {
        out.push(Check::new("windows.shadow", Group::Other, title, State::Ok, format!("Another MINK is on the PATH after this one ({}); this one runs first.", later.join(", "))));
    } else {
        out.push(Check::new("windows.shadow", Group::Other, title, State::Ok, "No other MINK is on the PATH."));
    }
    out
}

fn check_file_type(layout: &Layout, host: &dyn Host, wanted: bool) -> Check {
    let title = ".mink file type";
    let owner = host.file_type_owner();
    match owner {
        Err(_) => Check::new("windows.file_type", Group::Windows, title, State::Warning, "The file type could not be read."),
        Ok(None) if !wanted => Check::new("windows.file_type", Group::Windows, title, State::Ok, "The file type was not set up, as chosen."),
        Ok(None) => Check::new("windows.file_type", Group::Windows, title, State::Problem, ".mink files are not registered with MINK.")
            .with_fix(FixId::RegisterFileType, Risk::Safe, "Register the .mink file type"),
        Ok(Some(owner)) if owner == "MINK.SourceFile" => {
            let icon = host.file_type_icon().ok().flatten();
            match icon {
                Some(path) => {
                    let path = path.trim_matches('"').split(',').next().unwrap_or("").to_string();
                    if Path::new(&path).is_file() {
                        Check::new("windows.file_type", Group::Windows, title, State::Ok, ".mink files open with MINK and use its icon.")
                    } else {
                        let _ = layout;
                        Check::new("windows.file_type", Group::Windows, title, State::Problem, format!("The registered icon {path} does not exist."))
                            .with_fix(FixId::RegisterFileType, Risk::Safe, "Register the .mink file type again")
                    }
                }
                None => Check::new("windows.file_type", Group::Windows, title, State::Warning, ".mink files belong to MINK, but no icon is registered.")
                    .with_fix(FixId::RegisterFileType, Risk::Safe, "Register the .mink file type again"),
            }
        }
        Ok(Some(owner)) => Check::new("windows.file_type", Group::Windows, title, State::Warning, format!(".mink files belong to {owner}, not to MINK.")),
    }
}

fn check_apps_entry(layout: &Layout, host: &dyn Host) -> Check {
    let title = "Apps & features entry";
    match host.uninstall_location() {
        Err(_) => Check::new("windows.apps_entry", Group::Windows, title, State::Warning, "The entry could not be read."),
        Ok(None) => Check::new("windows.apps_entry", Group::Windows, title, State::Problem, "MINK is not listed in Settings > Apps.")
            .with_fix(FixId::WriteAppsEntry, Risk::Safe, "List MINK in Apps & features"),
        Ok(Some(location)) => {
            if norm(&location) == norm(&layout.root.display().to_string()) {
                Check::new("windows.apps_entry", Group::Windows, title, State::Ok, "MINK is listed in Settings > Apps and points here.")
            } else {
                Check::new("windows.apps_entry", Group::Windows, title, State::Warning, format!("The entry points at {location}, not at this install."))
                    .with_fix(FixId::WriteAppsEntry, Risk::Safe, "Point the entry at this install")
            }
        }
    }
}

fn check_writable(layout: &Layout) -> Check {
    let title = "Write access";
    let probe = layout.root.join(".doctor-probe");
    let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let temp_probe = std::env::temp_dir().join(format!("mink-doctor-{}-{unique}-{:?}", std::process::id(), std::thread::current().id()));
    let here = fs::write(&probe, b"x").is_ok();
    let _ = fs::remove_file(&probe);
    let temp = fs::write(&temp_probe, b"x").is_ok();
    let _ = fs::remove_file(&temp_probe);
    match (here, temp) {
        (true, true) => Check::new("other.writable", Group::Other, title, State::Ok, "The install folder and the temporary folder can be written."),
        (false, _) => Check::new("other.writable", Group::Other, title, State::Problem, format!("Cannot write to {}.", layout.root.display())),
        (_, false) => Check::new("other.writable", Group::Other, title, State::Problem, "Cannot write to the temporary folder."),
    }
}

fn check_space(layout: &Layout, host: &dyn Host) -> Check {
    let title = "Disk space";
    match host.free_bytes(&layout.root) {
        Ok(bytes) if bytes >= LOW_SPACE => Check::new("other.space", Group::Other, title, State::Ok, format!("{} MB free on the install drive.", bytes / (1024 * 1024))),
        Ok(bytes) => Check::new("other.space", Group::Other, title, State::Warning, format!("Only {} MB free on the install drive.", bytes / (1024 * 1024))),
        Err(_) => Check::new("other.space", Group::Other, title, State::Warning, "The free space could not be read."),
    }
}

/// The worst state in a report.
pub fn worst(checks: &[Check]) -> State {
    let mut state = State::Ok;
    for c in checks {
        match c.state {
            State::Problem => return State::Problem,
            State::Warning => state = State::Warning,
            State::Ok => {}
        }
    }
    state
}

/// Whether a path is inside the layout's root (used by the fixes to refuse anything else).
pub fn inside(layout: &Layout, path: &Path) -> bool {
    let root = norm(&layout.root.display().to_string());
    norm(&path.display().to_string()).starts_with(&(root + "\\"))
}

#[allow(dead_code)]
fn contains(path_value: &str, dir: &Path) -> bool {
    path_contains(path_value, dir)
}
