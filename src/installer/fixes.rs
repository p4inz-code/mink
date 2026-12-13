//! The Doctor's fixes. Each one is run on its own, after the user clicks it.
//!
//! A fix only touches what its check named. After it runs, the check is run again and the new state is
//! returned, so the page shows whether the fix really worked and not just that it ran.

use std::fs;
use std::path::Path;

use super::doctor::{self, Check, Fix, FixId, State};
use super::engine::{self, Choices, Layout, Progress, Record};
use super::flow::{self, InstallRequest, PATH_SCRIPT_NAME, SCRIPT_NAME};
use super::host::{Host, UninstallEntry};
use super::manifest::{Manifest, MANIFEST_NAME};

/// What a fix did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixResult {
    /// One sentence for the user.
    pub message: String,
    /// The state of the same check after the fix ran again.
    pub after: State,
}

fn split_path(text: &str) -> Vec<String> {
    text.split(';').map(|e| e.trim().trim_matches('"').to_string()).filter(|e| !e.is_empty()).collect()
}

fn norm(text: &str) -> String {
    text.trim_end_matches(['\\', '/']).replace('/', "\\").to_ascii_lowercase()
}

/// Runs `fix` for the check `check_id`, then looks at that check again.
///
/// `payload` is the folder the setup files were unpacked to, when there is one; the fixes that restore files
/// need it and say so when it is missing.
pub fn apply(layout: &Layout, host: &dyn Host, check_id: &str, fix: &Fix, payload: Option<&Path>) -> Result<FixResult, String> {
    let message = run_fix(layout, host, fix, payload)?;
    let after = doctor::run(layout, host)
        .into_iter()
        .find(|c: &Check| c.id == check_id)
        .map(|c| c.state)
        .unwrap_or(State::Ok);
    Ok(FixResult { message, after })
}

fn record_choices(layout: &Layout) -> Choices {
    Record::read(&layout.record_path()).map(|r| r.choices).unwrap_or_else(Choices::defaults)
}

fn run_fix(layout: &Layout, host: &dyn Host, fix: &Fix, payload: Option<&Path>) -> Result<String, String> {
    match &fix.id {
        FixId::RewriteRecord => {
            let versions = engine::list_versions(layout);
            if versions.is_empty() {
                return Err("no installed version was found to describe".to_string());
            }
            let default = fs::read_to_string(layout.default_path())
                .ok()
                .map(|t| t.trim().to_string())
                .filter(|v| versions.contains(v))
                .unwrap_or_else(|| versions[0].clone());
            let bin = layout.bin_dir().display().to_string();
            let on_path = host
                .user_path()
                .ok()
                .flatten()
                .map(|p| split_path(&p).iter().any(|e| norm(e) == norm(&bin)))
                .unwrap_or(false);
            let choices = Choices {
                file_type: host.file_type_owner().ok().flatten().as_deref() == Some("MINK.SourceFile"),
                add_to_path: on_path,
                ..Choices::default()
            };
            // The installer cannot tell whether it put the PATH entry there, so removal leaves it alone.
            let record = Record { default: default.clone(), versions, choices, path_added: false };
            record.write(&layout.record_path()).map_err(|e| e.to_string())?;
            Ok(format!("Wrote the install record again (default {default})."))
        }
        FixId::RestoreLauncher => {
            let name = fs::read_to_string(layout.default_path()).map_err(|e| format!("default-version.txt: {e}"))?;
            let name = name.trim();
            if !engine::is_version_name(name) {
                return Err(format!("'{name}' is not a version name"));
            }
            let exe = layout.version_dir(name).join("bin").join("mink.exe");
            if !exe.is_file() {
                return Err(format!("{} does not exist, so there is nothing to copy", exe.display()));
            }
            engine::replace_shim(layout, &exe).map_err(|e| e.to_string())?;
            Ok(format!("Copied MINK {name} over the launcher."))
        }
        FixId::SetDefault => {
            let versions = engine::list_versions(layout);
            let newest = versions.first().ok_or("no installed version was found")?.clone();
            engine::set_default(layout, &newest).map_err(|e| e.to_string())?;
            Ok(format!("The launcher now runs MINK {newest}."))
        }
        FixId::AddToPath => {
            let script = layout.kit_dir().join(PATH_SCRIPT_NAME);
            if !script.is_file() {
                return Err(format!("{} is missing; reinstall from the setup files first", script.display()));
            }
            let args = vec!["-Add".to_string(), "-Directory".to_string(), layout.bin_dir().display().to_string()];
            let (code, text) = host.run_script(&script, &args)?;
            if code != 0 {
                return Err(format!("the PATH script failed: {}", text.trim()));
            }
            Ok("Added MINK to your PATH. A terminal that is already open keeps the old PATH.".to_string())
        }
        FixId::MovePathFirst => {
            let script = layout.kit_dir().join(PATH_SCRIPT_NAME);
            if !script.is_file() {
                return Err(format!("{} is missing; reinstall from the setup files first", script.display()));
            }
            let args = vec![
                "-Add".to_string(),
                "-Front".to_string(),
                "-Directory".to_string(),
                layout.bin_dir().display().to_string(),
            ];
            let (code, text) = host.run_script(&script, &args)?;
            if code != 0 {
                return Err(format!("the PATH script failed: {}", text.trim()));
            }
            Ok("Moved this MINK to the front of your PATH. Open a new terminal to use it.".to_string())
        }
        FixId::RegisterFileType => {
            let script = layout.kit_dir().join(SCRIPT_NAME);
            if !script.is_file() {
                return Err(format!("{} is missing; reinstall from the setup files first", script.display()));
            }
            let mut choices = record_choices(layout);
            choices.file_type = true;
            let args = flow::plan_for(&choices).script_arguments(&layout.shim(), true);
            let (code, text) = host.run_script(&script, &args)?;
            if code != 0 {
                return Err(format!("the file type script failed: {}", text.trim()));
            }
            Ok("Registered the .mink file type.".to_string())
        }
        FixId::WriteAppsEntry => {
            let name = fs::read_to_string(layout.default_path()).map_err(|e| format!("default-version.txt: {e}"))?;
            let name = name.trim().to_string();
            if !engine::is_version_name(&name) {
                return Err(format!("'{name}' is not a version name"));
            }
            let size_kb = fs::read_to_string(layout.version_dir(&name).join(MANIFEST_NAME))
                .ok()
                .and_then(|t| Manifest::parse(&t).ok())
                .map(|m| m.total_size() / 1024)
                .unwrap_or(0);
            let entry = UninstallEntry {
                version: name.clone(),
                root: layout.root.clone(),
                uninstall_command: format!("\"{}\" installer --uninstall", layout.shim().display()),
                icon: layout.kit_dir().join("mink-app.ico"),
                size_kb,
            };
            host.write_uninstall_entry(&entry)?;
            Ok(format!("Listed MINK {name} in Apps & features."))
        }
        FixId::ReinstallFromPayload => {
            let payload = payload.ok_or("this fix needs the setup files; run it from the setup program")?;
            let request = InstallRequest { root: layout.root.clone(), choices: record_choices(layout), allow_elevated: false };
            struct Quiet;
            impl Progress for Quiet {
                fn update(&mut self, _percent: u8, _message: &str) {}
            }
            let outcome = flow::perform_install(payload, &request, host, &mut Quiet).map_err(|e| e.to_string())?;
            Ok(format!("Installed MINK {} again from the setup files.", outcome.version))
        }
        FixId::RemoveOtherCopy(target) => remove_other_copy(layout, host, target),
    }
}

/// Deletes a stray `mink.exe`, only when it really is one: named exactly `mink.exe`, in a folder that is on the
/// PATH today, not inside this install.
fn remove_other_copy(layout: &Layout, host: &dyn Host, target: &Path) -> Result<String, String> {
    if target.file_name().and_then(|n| n.to_str()).map(|n| n.eq_ignore_ascii_case("mink.exe")) != Some(true) {
        return Err("only a file named mink.exe can be removed here".to_string());
    }
    if doctor::inside(layout, target) {
        return Err("that file is part of this install".to_string());
    }
    let dir = target.parent().ok_or("that file has no folder")?.display().to_string();
    let machine = host.machine_path().ok().flatten().unwrap_or_default();
    let user = host.user_path().ok().flatten().unwrap_or_default();
    let on_path = split_path(&machine).iter().chain(split_path(&user).iter()).any(|e| norm(e) == norm(&dir));
    if !on_path {
        return Err("that folder is not on your PATH any more; nothing was deleted".to_string());
    }
    if !target.is_file() {
        return Err("that file is already gone".to_string());
    }
    fs::remove_file(target).map_err(|e| format!("could not delete {}: {e}", target.display()))?;
    Ok(format!("Deleted {}.", target.display()))
}

/// Changes what MINK is wired into without reinstalling: the file type and its extras, the editor and the PATH.
///
/// Turning the file-type extras off or on is done by removing the registration and writing it again with the new
/// choices, so nothing stale is left behind. Returns what was done, one line each.
pub fn change_choices(layout: &Layout, host: &dyn Host, new: &Choices) -> Result<Vec<String>, String> {
    let mut record = Record::read(&layout.record_path()).ok_or("this is not a MINK install (no record); run the Doctor first")?;
    let old = record.choices.clone();
    let mut done = Vec::new();

    let type_changed = old.file_type != new.file_type
        || (new.file_type
            && (old.context_menu != new.context_menu
                || old.new_menu != new.new_menu
                || old.preview != new.preview
                || old.default_apps != new.default_apps
                || old.editor != new.editor));
    if type_changed {
        let script = layout.kit_dir().join(SCRIPT_NAME);
        if !script.is_file() {
            return Err(format!("{} is missing; repair the install first", script.display()));
        }
        if old.file_type {
            let (code, text) = host.run_script(&script, &["-Uninstall".to_string(), "-Quiet".to_string()])?;
            if code != 0 {
                return Err(format!("the file type could not be removed first: {}", text.trim()));
            }
        }
        if new.file_type {
            let args = flow::plan_for(new).script_arguments(&layout.shim(), true);
            let (code, text) = host.run_script(&script, &args)?;
            if code != 0 {
                return Err(format!("the file type could not be registered: {}", text.trim()));
            }
            done.push("Registered the .mink file type with your choices.".to_string());
        } else {
            done.push("Removed the .mink file type.".to_string());
        }
    }

    if old.add_to_path != new.add_to_path || (new.add_to_path && !record.path_added && type_changed) {
        let script = layout.kit_dir().join(PATH_SCRIPT_NAME);
        if !script.is_file() {
            return Err(format!("{} is missing; repair the install first", script.display()));
        }
        let flag = if new.add_to_path { "-Add" } else { "-Remove" };
        let args = vec![flag.to_string(), "-Directory".to_string(), layout.bin_dir().display().to_string()];
        let (code, text) = host.run_script(&script, &args)?;
        if code != 0 {
            return Err(format!("the PATH could not be changed: {}", text.trim()));
        }
        if new.add_to_path {
            if !text.contains("already on your PATH") {
                record.path_added = true;
            }
            done.push("Added MINK to your PATH.".to_string());
        } else {
            record.path_added = false;
            done.push("Removed MINK from your PATH.".to_string());
        }
    }

    record.choices = new.clone();
    record.write(&layout.record_path()).map_err(|e| e.to_string())?;
    if done.is_empty() {
        done.push("Nothing needed to change.".to_string());
    }
    Ok(done)
}

/// One line of the result of a group run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupLine {
    /// The title of the check.
    pub check: String,
    /// What the fix did, or why it failed.
    pub message: String,
    /// `OK`, `Warning`, `Problem` after the fix, or `Failed` when the fix itself failed.
    pub after: String,
}

/// Runs every fix of one risk group, looking again after each, so a fix that made another unnecessary is not run.
pub fn fix_group(layout: &Layout, host: &dyn Host, risk: doctor::Risk, payload: Option<&Path>) -> Vec<GroupLine> {
    let mut done = Vec::new();
    let mut tried: Vec<String> = Vec::new();
    for _ in 0..16 {
        let checks = doctor::run(layout, host);
        let next = checks.iter().find(|c| {
            c.state != State::Ok && c.fix.as_ref().is_some_and(|f| f.risk == risk) && !tried.contains(&format!("{}|{}", c.id, c.detail))
        });
        let Some(check) = next else { break };
        tried.push(format!("{}|{}", check.id, check.detail));
        let fix = check.fix.clone().expect("a fix was just matched");
        done.push(match apply(layout, host, check.id, &fix, payload) {
            Ok(r) => GroupLine { check: check.title.clone(), message: r.message, after: r.after.word().to_string() },
            Err(why) => GroupLine { check: check.title.clone(), message: why, after: "Failed".to_string() },
        });
    }
    done
}
