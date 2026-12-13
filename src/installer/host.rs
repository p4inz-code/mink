//! What the installer asks the machine to do, behind a trait so tests can run
//! the whole install flow without touching the registry.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::setup::{PowerShellRunner, ScriptRunner};

/// The Apps & features entry for the installed MINK.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UninstallEntry {
    /// The version shown in the list.
    pub version: String,
    /// The install folder.
    pub root: PathBuf,
    /// The command that removes MINK.
    pub uninstall_command: String,
    /// The icon shown in the list.
    pub icon: PathBuf,
    /// Approximate size in kilobytes.
    pub size_kb: u64,
}

/// Machine-level actions.
pub trait Host {
    /// Runs a PowerShell script and returns its exit code and output.
    fn run_script(&self, script: &Path, args: &[String]) -> Result<(i32, String), String>;
    /// Adds or updates the Apps & features entry.
    fn write_uninstall_entry(&self, entry: &UninstallEntry) -> Result<(), String>;
    /// Removes the Apps & features entry.
    fn remove_uninstall_entry(&self) -> Result<(), String>;
    /// Whether the process runs as an administrator.
    fn is_elevated(&self) -> bool;
    /// The user's PATH (`HKCU\Environment`), with `%NAME%` parts expanded. `None` if the user has none.
    fn user_path(&self) -> Result<Option<String>, String> {
        Err("not supported on this host".to_string())
    }
    /// The machine PATH (`HKLM`), expanded.
    fn machine_path(&self) -> Result<Option<String>, String> {
        Err("not supported on this host".to_string())
    }
    /// The program id that owns `.mink` for this user, if any.
    fn file_type_owner(&self) -> Result<Option<String>, String> {
        Err("not supported on this host".to_string())
    }
    /// The icon path registered for the MINK source file type, if any.
    fn file_type_icon(&self) -> Result<Option<String>, String> {
        Err("not supported on this host".to_string())
    }
    /// The `InstallLocation` of the Apps & features entry, if the entry exists.
    fn uninstall_location(&self) -> Result<Option<String>, String> {
        Err("not supported on this host".to_string())
    }
    /// Downloads an `https` address and returns the bytes. Used only when the user asks for an update check.
    fn fetch(&self, _url: &str) -> Result<Vec<u8>, String> {
        Err("downloads are not supported on this host".to_string())
    }
    /// Free space, in bytes, on the drive that holds `dir`.
    fn free_bytes(&self, _dir: &Path) -> Result<u64, String> {
        Err("not supported on this host".to_string())
    }
    /// The Windows version line, such as `Microsoft Windows [Version 10.0.26200.1234]`.
    fn windows_version(&self) -> Result<String, String> {
        Err("not supported on this host".to_string())
    }
    /// Runs `exe --version` and returns what it printed.
    fn run_version(&self, exe: &Path) -> Result<String, String> {
        let output = Command::new(exe)
            .arg("--version")
            .output()
            .map_err(|error| format!("could not start {}: {error}", exe.display()))?;
        if output.status.success() {
            Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
        } else {
            Err(format!("{} exited with code {}", exe.display(), output.status.code().unwrap_or(-1)))
        }
    }
}

/// The per-user key of the Apps & features list.
pub const UNINSTALL_KEY: &str = "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\MINK";

/// The real machine.
pub struct WindowsHost;

fn system32(name: &str) -> PathBuf {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
    PathBuf::from(root).join("System32").join(name)
}

fn reg(args: &[&str]) -> Result<(), String> {
    let output = Command::new(system32("reg.exe"))
        .args(args)
        .output()
        .map_err(|error| format!("could not start reg.exe: {error}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}

/// Reads one registry value with `reg.exe`. `Ok(None)` when the key or value is not there.
fn reg_query(key: &str, name: &str) -> Result<Option<String>, String> {
    let args: Vec<&str> = if name.is_empty() { vec!["query", key, "/ve"] } else { vec!["query", key, "/v", name] };
    let output = Command::new(system32("reg.exe"))
        .args(&args)
        .output()
        .map_err(|error| format!("could not start reg.exe: {error}"))?;
    if !output.status.success() {
        return Ok(None);
    }
    let text = String::from_utf8_lossy(&output.stdout);
    for line in text.lines() {
        if let Some(at) = line.find("REG_") {
            let rest = &line[at..];
            let value = rest.splitn(2, char::is_whitespace).nth(1).unwrap_or("").trim();
            return Ok(Some(value.to_string()));
        }
    }
    Ok(None)
}

/// Replaces `%NAME%` with the value of the environment variable, leaving unknown names as they are.
pub(crate) fn expand_env(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) if end > 0 => match std::env::var(&after[..end]) {
                Ok(value) => {
                    out.push_str(&value);
                    rest = &after[end + 1..];
                }
                Err(_) => {
                    out.push('%');
                    rest = after;
                }
            },
            _ => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

impl Host for WindowsHost {
    fn user_path(&self) -> Result<Option<String>, String> {
        Ok(reg_query("HKCU\\Environment", "Path")?.map(|v| expand_env(&v)))
    }

    fn machine_path(&self) -> Result<Option<String>, String> {
        Ok(reg_query("HKLM\\SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Environment", "Path")?
            .map(|v| expand_env(&v)))
    }

    fn file_type_owner(&self) -> Result<Option<String>, String> {
        reg_query("HKCU\\Software\\Classes\\.mink", "")
    }

    fn file_type_icon(&self) -> Result<Option<String>, String> {
        reg_query("HKCU\\Software\\Classes\\MINK.SourceFile\\DefaultIcon", "")
    }

    fn uninstall_location(&self) -> Result<Option<String>, String> {
        reg_query(UNINSTALL_KEY, "InstallLocation")
    }

    fn windows_version(&self) -> Result<String, String> {
        let output = Command::new(system32("cmd.exe"))
            .args(["/c", "ver"])
            .output()
            .map_err(|error| format!("could not start cmd.exe: {error}"))?;
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    }

    fn fetch(&self, url: &str) -> Result<Vec<u8>, String> {
        if !url.starts_with("https://") {
            return Err("only https addresses are fetched".to_string());
        }
        crate::package::registry::fetch_web(url).map_err(|e| e.to_string())
    }

    fn free_bytes(&self, dir: &Path) -> Result<u64, String> {
        let drive: String = dir.display().to_string().chars().take(1).collect();
        let script = format!("(New-Object System.IO.DriveInfo '{drive}').AvailableFreeSpace");
        let output = Command::new(system32("WindowsPowerShell\\v1.0\\powershell.exe"))
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .output()
            .map_err(|error| format!("could not start PowerShell: {error}"))?;
        String::from_utf8_lossy(&output.stdout)
            .trim()
            .parse::<u64>()
            .map_err(|_| "could not read the free space".to_string())
    }

    fn run_script(&self, script: &Path, args: &[String]) -> Result<(i32, String), String> {
        let output = PowerShellRunner.run(script, args)?;
        Ok((output.code, output.text))
    }

    fn write_uninstall_entry(&self, entry: &UninstallEntry) -> Result<(), String> {
        let text = |name: &str, value: &str| reg(&["add", UNINSTALL_KEY, "/v", name, "/t", "REG_SZ", "/d", value, "/f"]);
        let number = |name: &str, value: &str| reg(&["add", UNINSTALL_KEY, "/v", name, "/t", "REG_DWORD", "/d", value, "/f"]);
        text("DisplayName", "MINK")?;
        text("DisplayVersion", &entry.version)?;
        text("Publisher", "P4inz Interactive Labs")?;
        text("InstallLocation", &entry.root.display().to_string())?;
        text("DisplayIcon", &entry.icon.display().to_string())?;
        text("UninstallString", &entry.uninstall_command)?;
        text("URLInfoAbout", "https://github.com/p4inz-code/mink")?;
        number("EstimatedSize", &entry.size_kb.to_string())?;
        number("NoModify", "1")?;
        number("NoRepair", "1")?;
        Ok(())
    }

    fn remove_uninstall_entry(&self) -> Result<(), String> {
        // Deleting a key that is not there is not a failure of the removal.
        match reg(&["delete", UNINSTALL_KEY, "/f"]) {
            Ok(()) => Ok(()),
            Err(why) if why.to_ascii_lowercase().contains("unable to find") => Ok(()),
            Err(why) => Err(why),
        }
    }

    fn is_elevated(&self) -> bool {
        // The High Mandatory Level SID is present in the token of an elevated process.
        Command::new(system32("whoami.exe"))
            .arg("/groups")
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).contains("S-1-16-12288"))
            .unwrap_or(false)
    }
}
