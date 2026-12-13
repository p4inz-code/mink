//! Registry v1: `mink pack`, `mink search`, and `mink add <name>` from a registry index.
//!
//! A **package file** (`<name>-<version>.minkpkg`) is a plain container: the line `MINKPKG1`, then for every file
//! one header line `<size> <path>` followed by exactly `<size>` bytes and a newline. It holds `mink.toml`, the
//! `.mink` sources and the README, LICENSE and NOTICE files, and nothing else (no programs, no hidden folders).
//!
//! A **registry index** is one JSON file:
//!
//! ```text
//! { "format": 1,
//!   "packages": { "greeter": { "description": "...",
//!       "versions": { "1.2.0": { "file": "greeter-1.2.0.minkpkg", "sha256": "<64 hex digits>" } } } } }
//! ```
//!
//! The index is read from `MINK_REGISTRY` (a folder holding `index.json`, a path to an index file, or an `http(s)`
//! address) and by default from the public index on GitHub. A `file` that is not an absolute address is read next
//! to the index. Every download is checked against its SHA-256 before a single byte is unpacked, every path in a
//! package file is checked before it is written, and a package lands in `<project>/.mink/registry/<name>/<version>/`,
//! the layout the resolver already reads as a package source.
//!
//! Web addresses are fetched with `curl.exe`, which ships with Windows 10 and newer; MINK itself carries no
//! network code.

use std::fmt;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

use super::manifest::{MANIFEST_NAME, Manifest};
use super::sha256;
use super::version::{Requirement, Version};
use crate::installer::json::{self, Value};

/// Where the public index lives.
pub const DEFAULT_INDEX: &str = "https://raw.githubusercontent.com/p4inz-code/mink-registry/main/index.json";
/// The first line of a package file.
const MAGIC: &str = "MINKPKG1\n";
/// Largest single file in a package file.
const MAX_FILE: usize = 16 * 1024 * 1024;
/// Largest package file.
const MAX_TOTAL: usize = 64 * 1024 * 1024;
/// Most files in a package file.
const MAX_FILES: usize = 2000;
/// The folder under a project that holds downloaded packages (a `[sources]` entry).
pub const REGISTRY_DIR: &str = ".mink/registry";
/// The name of the `[sources]` entry that points at [`REGISTRY_DIR`].
pub const SOURCE_NAME: &str = "registry";

/// Something went wrong in the registry code.
#[derive(Debug)]
pub struct RegistryError(pub String);

impl fmt::Display for RegistryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for RegistryError {}

fn fail<T>(text: impl Into<String>) -> Result<T, RegistryError> {
    Err(RegistryError(text.into()))
}

// ------------------------------------------------------------------------------------------------ package files

/// What `pack` produced.
#[derive(Debug)]
pub struct PackSummary {
    /// The package file.
    pub file: PathBuf,
    /// Its SHA-256, in lowercase hex.
    pub sha256: String,
    /// The package name.
    pub name: String,
    /// The package version.
    pub version: String,
    /// How many files it holds.
    pub files: usize,
    /// Its size in bytes.
    pub bytes: usize,
}

/// Whether a file in a project goes into the package file.
fn packable(relative: &str) -> bool {
    let lower = relative.to_ascii_lowercase();
    let name = lower.rsplit('/').next().unwrap_or("");
    if name == MANIFEST_NAME {
        return true;
    }
    if lower.ends_with(".mink") || lower.ends_with(".md") || lower.ends_with(".txt") {
        return true;
    }
    name == "license" || name == "notice" || name == "readme"
}

fn skipped_folder(name: &str) -> bool {
    name.starts_with('.') || matches!(name, "dist" | "target" | "node_modules")
}

fn collect(root: &Path, folder: &Path, out: &mut Vec<String>) -> Result<(), RegistryError> {
    let entries = fs::read_dir(folder).map_err(|e| RegistryError(format!("cannot read '{}': {e}", folder.display())))?;
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            if !skipped_folder(&name) {
                collect(root, &path, out)?;
            }
        } else if kind.is_file() {
            let relative = path.strip_prefix(root).unwrap_or(&path).to_string_lossy().replace('\\', "/");
            if packable(&relative) {
                out.push(relative);
            }
        }
    }
    Ok(())
}

/// Packs the project in `project` into `<project>/dist/<name>-<version>.minkpkg`.
pub fn pack(project: &Path) -> Result<PackSummary, RegistryError> {
    let manifest = Manifest::load(project).map_err(|e| RegistryError(e.to_string()))?;
    let name = manifest.name.clone();
    let version = manifest.version.to_string();
    let mut files = Vec::new();
    collect(project, project, &mut files)?;
    files.sort();
    if !files.iter().any(|f| f == MANIFEST_NAME) {
        return fail("the project has no mink.toml");
    }
    if !files.iter().any(|f| *f == format!("{name}.mink")) {
        return fail(format!("a package needs its entry file '{name}.mink' next to mink.toml; it is how other programs load it with `mod {name};`"));
    }
    let mut data: Vec<u8> = MAGIC.as_bytes().to_vec();
    for relative in &files {
        let bytes = fs::read(project.join(relative)).map_err(|e| RegistryError(format!("cannot read '{relative}': {e}")))?;
        if bytes.len() > MAX_FILE {
            return fail(format!("'{relative}' is larger than {} MB", MAX_FILE / (1024 * 1024)));
        }
        data.extend_from_slice(format!("{} {}\n", bytes.len(), relative).as_bytes());
        data.extend_from_slice(&bytes);
        data.push(b'\n');
    }
    if data.len() > MAX_TOTAL {
        return fail(format!("the package is larger than {} MB", MAX_TOTAL / (1024 * 1024)));
    }
    let dist = project.join("dist");
    fs::create_dir_all(&dist).map_err(|e| RegistryError(format!("cannot create '{}': {e}", dist.display())))?;
    let file = dist.join(format!("{name}-{version}.minkpkg"));
    fs::write(&file, &data).map_err(|e| RegistryError(format!("cannot write '{}': {e}", file.display())))?;
    Ok(PackSummary { file, sha256: sha256::hex_digest(&data), name, version, files: files.len(), bytes: data.len() })
}

/// Whether `path` is a safe place inside a package folder: relative, forward slashes, no `..`, no drive letter,
/// no Windows device names, no trailing dots or spaces.
pub fn safe_relative(path: &str) -> bool {
    if path.is_empty() || path.len() > 200 || path.starts_with('/') || path.contains('\\') || path.contains(':') {
        return false;
    }
    for segment in path.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return false;
        }
        if segment.ends_with('.') || segment.ends_with(' ') || segment.chars().any(|c| c.is_control() || "<>\"|?*".contains(c)) {
            return false;
        }
        let stem = segment.split('.').next().unwrap_or("").to_ascii_uppercase();
        let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || ((stem.starts_with("COM") || stem.starts_with("LPT")) && stem.len() == 4 && stem.as_bytes()[3].is_ascii_digit());
        if device {
            return false;
        }
    }
    Path::new(path).components().all(|c| matches!(c, Component::Normal(_)))
}

/// Reads a package file into `(path, bytes)` pairs, checking every rule, without touching the disk.
pub fn read_package(data: &[u8]) -> Result<Vec<(String, Vec<u8>)>, RegistryError> {
    if data.len() > MAX_TOTAL {
        return fail("the package file is too large");
    }
    if !data.starts_with(MAGIC.as_bytes()) {
        return fail("this is not a MINK package file");
    }
    let mut at = MAGIC.len();
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    while at < data.len() {
        let Some(line_end) = data[at..].iter().position(|b| *b == b'\n') else {
            return fail("the package file is cut off in a header");
        };
        let header = std::str::from_utf8(&data[at..at + line_end]).map_err(|_| RegistryError("a header is not text".into()))?;
        let Some((size_text, path)) = header.split_once(' ') else {
            return fail("a header in the package file is malformed");
        };
        let size: usize = size_text.parse().map_err(|_| RegistryError("a size in the package file is not a number".into()))?;
        if size > MAX_FILE {
            return fail("a file in the package is too large");
        }
        if !safe_relative(path) {
            return fail(format!("the package holds an unsafe path: {path}"));
        }
        if files.len() >= MAX_FILES {
            return fail("the package holds too many files");
        }
        let start = at + line_end + 1;
        let end = start.checked_add(size).ok_or_else(|| RegistryError("a size overflows".into()))?;
        if end >= data.len() || data[end] != b'\n' {
            return fail("the package file is cut off in a file");
        }
        if files.iter().any(|(p, _)| p.eq_ignore_ascii_case(path)) {
            return fail(format!("the package lists '{path}' twice"));
        }
        files.push((path.to_string(), data[start..end].to_vec()));
        at = end + 1;
    }
    if !files.iter().any(|(p, _)| p == MANIFEST_NAME) {
        return fail("the package has no mink.toml");
    }
    Ok(files)
}

/// Writes a checked package file into `destination` (replacing what is there). Returns the number of files.
pub fn unpack(data: &[u8], destination: &Path) -> Result<usize, RegistryError> {
    let files = read_package(data)?;
    if destination.exists() {
        fs::remove_dir_all(destination).map_err(|e| RegistryError(format!("cannot replace '{}': {e}", destination.display())))?;
    }
    for (relative, bytes) in &files {
        let target = destination.join(relative);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|e| RegistryError(format!("cannot create '{}': {e}", parent.display())))?;
        }
        fs::write(&target, bytes).map_err(|e| RegistryError(format!("cannot write '{}': {e}", target.display())))?;
    }
    Ok(files.len())
}

// ------------------------------------------------------------------------------------------------ the index

/// One version of a package in the index.
#[derive(Debug, Clone)]
pub struct IndexVersion {
    /// The version.
    pub version: Version,
    /// The package file, a path or address relative to the index unless absolute.
    pub file: String,
    /// The expected SHA-256 of the package file.
    pub sha256: String,
}

/// One package in the index.
#[derive(Debug, Clone)]
pub struct IndexPackage {
    /// The name.
    pub name: String,
    /// A line about it.
    pub description: String,
    /// Its versions, newest first.
    pub versions: Vec<IndexVersion>,
}

/// The parsed index and where it was read from.
#[derive(Debug)]
pub struct Index {
    /// The folder or address the index came from, used to find relative `file` entries.
    pub base: String,
    /// The packages, sorted by name.
    pub packages: Vec<IndexPackage>,
}

/// The location of the index in use: `MINK_REGISTRY`, else the public one.
pub fn index_location() -> String {
    match std::env::var("MINK_REGISTRY") {
        Ok(text) if !text.trim().is_empty() => text.trim().to_string(),
        _ => DEFAULT_INDEX.to_string(),
    }
}

fn is_web(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://")
}

/// Reads bytes from a file path or, for a web address, with `curl.exe`.
fn read_location(location: &str) -> Result<Vec<u8>, RegistryError> {
    if is_web(location) {
        if !location.is_ascii() || location.chars().any(|c| c.is_control() || c == ' ') {
            return fail("that web address has characters that are not allowed");
        }
        let output = Command::new("curl.exe")
            .args(["--fail", "--silent", "--show-error", "--location", "--max-time", "60", "--max-filesize", "67108864", "--proto", "=https,http", location])
            .stdin(Stdio::null())
            .output()
            .map_err(|e| RegistryError(format!("cannot run curl.exe to download {location}: {e}")))?;
        if !output.status.success() {
            return fail(format!("the download of {location} failed: {}", String::from_utf8_lossy(&output.stderr).trim()));
        }
        Ok(output.stdout)
    } else {
        fs::read(location).map_err(|e| RegistryError(format!("cannot read '{location}': {e}")))
    }
}

/// Downloads a web address with `curl.exe` (limits: 60 seconds, 64 MB).
pub fn fetch_web(url: &str) -> Result<Vec<u8>, RegistryError> {
    read_location(url)
}

fn join_location(base: &str, file: &str) -> String {
    if is_web(file) || Path::new(file).is_absolute() {
        return file.to_string();
    }
    if is_web(base) {
        match base.rfind('/') {
            Some(at) => format!("{}/{}", &base[..at], file),
            None => file.to_string(),
        }
    } else {
        let dir = Path::new(base).parent().unwrap_or(Path::new("."));
        dir.join(file).to_string_lossy().into_owned()
    }
}

/// Parses an index document read from `base`.
pub fn parse_index(text: &str, base: &str) -> Result<Index, RegistryError> {
    let Some(root) = json::parse(text) else {
        return fail("the registry index is not valid JSON");
    };
    match root.get("format") {
        Some(Value::Number(n)) if *n == 1.0 => {}
        _ => return fail("the registry index has a format this MINK does not know (it expects format 1)"),
    }
    let Some(Value::Object(packages)) = root.get("packages") else {
        return fail("the registry index has no 'packages'");
    };
    let mut out = Vec::new();
    for (name, entry) in packages {
        let description = entry.get("description").and_then(Value::as_str).unwrap_or("").to_string();
        let mut versions = Vec::new();
        if let Some(Value::Object(list)) = entry.get("versions") {
            for (text, info) in list {
                let Ok(version) = Version::parse(text) else { continue };
                let (Some(file), Some(hash)) = (info.get("file").and_then(Value::as_str), info.get("sha256").and_then(Value::as_str)) else {
                    continue;
                };
                versions.push(IndexVersion { version, file: file.to_string(), sha256: hash.to_ascii_lowercase() });
            }
        }
        versions.sort_by(|a, b| b.version.cmp(&a.version));
        out.push(IndexPackage { name: name.clone(), description, versions });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(Index { base: base.to_string(), packages: out })
}

/// Reads the index at `location`. A folder means `<folder>/index.json`.
pub fn load_index(location: &str) -> Result<Index, RegistryError> {
    let target = if !is_web(location) && Path::new(location).is_dir() {
        Path::new(location).join("index.json").to_string_lossy().into_owned()
    } else {
        location.to_string()
    };
    let bytes = read_location(&target)?;
    let text = String::from_utf8(bytes).map_err(|_| RegistryError("the registry index is not UTF-8 text".into()))?;
    parse_index(&text, &target)
}

/// Packages whose name or description holds `text` (all of them when it is empty).
pub fn search<'a>(index: &'a Index, text: &str) -> Vec<&'a IndexPackage> {
    let needle = text.to_ascii_lowercase();
    index
        .packages
        .iter()
        .filter(|p| needle.is_empty() || p.name.to_ascii_lowercase().contains(&needle) || p.description.to_ascii_lowercase().contains(&needle))
        .collect()
}

// ------------------------------------------------------------------------------------------------ fetching

/// A package placed under the project.
#[derive(Debug)]
pub struct Fetched {
    /// The name.
    pub name: String,
    /// The version chosen.
    pub version: Version,
    /// The folder it was unpacked into.
    pub directory: PathBuf,
    /// How many files it holds.
    pub files: usize,
}

/// Downloads the newest version of `name` that satisfies `requirement` (any when `None`), checks its SHA-256 and
/// unpacks it into `<project>/.mink/registry/<name>/<version>/`.
pub fn fetch(project: &Path, index: &Index, name: &str, requirement: Option<&Requirement>) -> Result<Fetched, RegistryError> {
    let Some(package) = index.packages.iter().find(|p| p.name == name) else {
        return fail(format!("the registry has no package named '{name}' (try `mink search {name}`)"));
    };
    let chosen = package.versions.iter().find(|v| requirement.is_none_or(|r| r.matches(&v.version)));
    let Some(chosen) = chosen else {
        let have: Vec<String> = package.versions.iter().map(|v| v.version.to_string()).collect();
        return fail(format!("no version of '{name}' matches that requirement (the registry has {})", have.join(", ")));
    };
    if !super::manifest::is_valid_package_name(name) {
        return fail(format!("'{name}' is not a valid package name"));
    }
    let bytes = read_location(&join_location(&index.base, &chosen.file))?;
    let actual = sha256::hex_digest(&bytes);
    if actual != chosen.sha256 {
        return fail(format!(
            "the downloaded file for {name} {} does not match the registry's SHA-256 (expected {}, got {actual}); nothing was installed",
            chosen.version, chosen.sha256
        ));
    }
    // The manifest inside must agree with the index about who it is.
    let files = read_package(&bytes)?;
    let manifest_text = files.iter().find(|(p, _)| p == MANIFEST_NAME).map(|(_, b)| String::from_utf8_lossy(b).into_owned()).unwrap_or_default();
    let probe = Manifest::parse(&manifest_text, Path::new("."), PathBuf::from(MANIFEST_NAME)).map_err(|e| RegistryError(format!("the package's mink.toml is not valid: {e}")))?;
    if probe.name != name || probe.version != chosen.version {
        return fail(format!("the package says it is {} {}, not {name} {}; nothing was installed", probe.name, probe.version, chosen.version));
    }
    let directory = project.join(REGISTRY_DIR).join(name).join(chosen.version.to_string());
    let count = unpack(&bytes, &directory)?;
    Ok(Fetched { name: name.to_string(), version: chosen.version.clone(), directory, files: count })
}

/// Makes sure the project's `mink.toml` has `[sources] registry = ".mink/registry"`. Returns whether it changed.
pub fn ensure_source(project: &Path) -> Result<bool, RegistryError> {
    let path = project.join(MANIFEST_NAME);
    let text = fs::read_to_string(&path).map_err(|e| RegistryError(format!("cannot read '{}': {e}", path.display())))?;
    let line = format!("{SOURCE_NAME} = \"{REGISTRY_DIR}\"");
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let header = lines.iter().position(|l| l.trim() == "[sources]");
    let edited = match header {
        Some(at) => {
            let end = lines[at + 1..].iter().position(|l| l.trim_start().starts_with('[')).map_or(lines.len(), |p| at + 1 + p);
            if lines[at + 1..end].iter().any(|l| l.trim_start().starts_with(&format!("{SOURCE_NAME} "))) || lines[at + 1..end].iter().any(|l| l.trim_start().starts_with(&format!("{SOURCE_NAME}="))) {
                return Ok(false);
            }
            lines.insert(at + 1, line);
            lines.join("\n") + "\n"
        }
        None => {
            let mut text = text.clone();
            if !text.ends_with('\n') {
                text.push('\n');
            }
            format!("{text}\n[sources]\n{line}\n")
        }
    };
    fs::write(&path, edited).map_err(|e| RegistryError(format!("cannot write '{}': {e}", path.display())))?;
    Ok(true)
}

// ------------------------------------------------------------------------------------------------ commands

/// `mink pack [path]`.
pub fn pack_main(args: &[String]) -> ExitCode {
    let path = match args {
        [] => PathBuf::from("."),
        [one] if !one.starts_with('-') => PathBuf::from(one),
        _ => {
            eprintln!("mink: error: usage: mink pack [project folder]");
            return ExitCode::from(1);
        }
    };
    let project = super::find_project_root(&path).unwrap_or(path);
    match pack(&project) {
        Ok(done) => {
            println!("mink: pack: {} {} -> {}", done.name, done.version, done.file.display());
            println!("mink: pack: {} files, {} bytes", done.files, done.bytes);
            println!("sha256: {}", done.sha256);
            println!("Index entry:");
            println!("  \"{}\": {{ \"file\": \"{}\", \"sha256\": \"{}\" }}", done.version, done.file.file_name().unwrap_or_default().to_string_lossy(), done.sha256);
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("mink: error: pack: {error}");
            ExitCode::from(1)
        }
    }
}

/// `mink search [text]`.
pub fn search_main(args: &[String]) -> ExitCode {
    let text = args.join(" ");
    match load_index(&index_location()) {
        Ok(index) => {
            let found = search(&index, &text);
            if found.is_empty() {
                println!("mink: search: nothing matches '{text}' in {}", index.base);
            }
            for package in found {
                let newest = package.versions.first().map_or("-".to_string(), |v| v.version.to_string());
                println!("{} {}  {}", package.name, newest, package.description);
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("mink: error: search: {error}");
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn archive(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut data = MAGIC.as_bytes().to_vec();
        for (path, bytes) in entries {
            data.extend_from_slice(format!("{} {}\n", bytes.len(), path).as_bytes());
            data.extend_from_slice(bytes);
            data.push(b'\n');
        }
        data
    }

    #[test]
    fn only_plain_relative_paths_are_safe() {
        for good in ["mink.toml", "a.mink", "src/deep/b.mink", "README.md"] {
            assert!(safe_relative(good), "{good}");
        }
        for bad in [
            "", "/etc/passwd", "../x", "a/../b", "a//b", "./a", "a\\b", "C:/x", "C:x", "con", "NUL.txt", "dir/aux.mink", "com1", "lpt9.txt",
            "name.", "name ", "a/b/", "x?y", "x|y", "a\u{0}b",
        ] {
            assert!(!safe_relative(bad), "{bad:?}");
        }
    }

    #[test]
    fn a_package_file_round_trips_and_every_rule_is_checked() {
        let good = archive(&[("mink.toml", b"[package]\nname = \"a\"\nversion = \"1.0.0\"\n"), ("a.mink", b"fn a() {}\n")]);
        let files = read_package(&good).unwrap();
        assert_eq!(files.len(), 2);
        assert_eq!(files[1].0, "a.mink");

        assert!(read_package(b"not a package").is_err());
        assert!(read_package(&archive(&[("a.mink", b"x")])).is_err(), "no mink.toml");
        assert!(read_package(&archive(&[("mink.toml", b"x"), ("../evil.mink", b"x")])).is_err(), "path leaves the folder");
        assert!(read_package(&archive(&[("mink.toml", b"x"), ("a.mink", b"1"), ("A.MINK", b"2")])).is_err(), "same name twice");
        let mut cut = good.clone();
        cut.truncate(cut.len() - 4);
        assert!(read_package(&cut).is_err(), "cut off");
        let mut lying = MAGIC.as_bytes().to_vec();
        lying.extend_from_slice(b"99999999999 mink.toml\nabc\n");
        assert!(read_package(&lying).is_err(), "a size past the end");
        let mut huge = MAGIC.as_bytes().to_vec();
        huge.extend_from_slice(b"18446744073709551615 mink.toml\nabc\n");
        assert!(read_package(&huge).is_err(), "a size that overflows");
    }

    #[test]
    fn an_index_is_read_sorted_and_a_wrong_format_is_refused() {
        let text = r#"{"format":1,"packages":{"zed":{"description":"last","versions":{"1.0.0":{"file":"z.minkpkg","sha256":"AB"}}},
            "alpha":{"description":"first one","versions":{"1.0.0":{"file":"a1.minkpkg","sha256":"aa"},"1.10.0":{"file":"a2.minkpkg","sha256":"bb"},"1.9.0":{"file":"a3.minkpkg","sha256":"cc"}}}}}"#;
        let index = parse_index(text, "C:/reg/index.json").unwrap();
        assert_eq!(index.packages[0].name, "alpha");
        let newest: Vec<String> = index.packages[0].versions.iter().map(|v| v.version.to_string()).collect();
        assert_eq!(newest, ["1.10.0", "1.9.0", "1.0.0"], "newest first, numbers not text order");
        assert_eq!(index.packages[1].versions[0].sha256, "ab", "hashes are lowercased");
        assert_eq!(search(&index, "FIRST").len(), 1);
        assert_eq!(search(&index, "").len(), 2);
        assert!(parse_index(r#"{"format":2,"packages":{}}"#, "x").is_err());
        assert!(parse_index("nope", "x").is_err());
        assert_eq!(join_location("https://h/p/index.json", "a.minkpkg"), "https://h/p/a.minkpkg");
        assert_eq!(join_location("https://h/p/index.json", "https://o/b.minkpkg"), "https://o/b.minkpkg");
    }
}
