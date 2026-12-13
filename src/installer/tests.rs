//! Tests for the installer: the engine and the flow against a temporary folder
//! and a fake machine, and the window's server against real local connections.

use super::engine::{self, Choices, InstallError, Layout, Quiet, Record};
use super::json::{self, Value};
use super::flow::{self, InstallRequest};
use super::host::{Host, UninstallEntry};
use super::manifest::{Manifest, MANIFEST_NAME};
use super::*;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::Mutex;

fn scratch(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("mink_installer_{label}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// A payload folder for `version` with a fake `mink.exe`, the standard library, the kit and a manifest.
fn make_payload(dir: &Path, version: &str) -> PathBuf {
    let payload = dir.join(format!("payload-{version}"));
    let _ = fs::remove_dir_all(&payload);
    for (path, contents) in [
        ("bin/mink.exe", format!("MZ fake mink.exe {version}")),
        ("stdlib/json.mink", "fn json_x() {}".to_string()),
        ("stdlib/math.mink", "fn math_x() {}".to_string()),
        ("windows/register-mink-filetype.ps1", "# kit".to_string()),
        ("windows/mink-path.ps1", "# path".to_string()),
        ("windows/mink-app.ico", "ico".to_string()),
        ("windows/mink-file.ico", "ico".to_string()),
        ("windows/template.mink", "fn main() {}".to_string()),
        ("LICENSE", "license".to_string()),
    ] {
        let target = payload.join(path);
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::write(target, contents).unwrap();
    }
    let manifest = Manifest::from_directory(&payload, version).unwrap();
    fs::write(payload.join(MANIFEST_NAME), manifest.to_text()).unwrap();
    payload
}

#[derive(Default)]
struct FakeHost {
    scripts: Mutex<Vec<(String, Vec<String>)>>,
    entries: Mutex<Vec<UninstallEntry>>,
    removed_entry: Mutex<bool>,
    elevated: bool,
    script_code: i32,
    script_text: String,
    user_path: Mutex<Option<String>>,
    machine_path: Option<String>,
    owner: Option<String>,
    icon: Option<String>,
    location: Option<String>,
    free: u64,
    version_text: Option<String>,
}

impl Host for FakeHost {
    fn run_script(&self, script: &Path, args: &[String]) -> Result<(i32, String), String> {
        let name = script.file_name().unwrap().to_string_lossy().into_owned();
        self.scripts.lock().unwrap().push((name, args.to_vec()));
        Ok((self.script_code, self.script_text.clone()))
    }
    fn write_uninstall_entry(&self, entry: &UninstallEntry) -> Result<(), String> {
        self.entries.lock().unwrap().push(entry.clone());
        Ok(())
    }
    fn remove_uninstall_entry(&self) -> Result<(), String> {
        *self.removed_entry.lock().unwrap() = true;
        Ok(())
    }
    fn is_elevated(&self) -> bool {
        self.elevated
    }
    fn user_path(&self) -> Result<Option<String>, String> {
        Ok(self.user_path.lock().unwrap().clone())
    }
    fn machine_path(&self) -> Result<Option<String>, String> {
        Ok(self.machine_path.clone())
    }
    fn file_type_owner(&self) -> Result<Option<String>, String> {
        Ok(self.owner.clone())
    }
    fn file_type_icon(&self) -> Result<Option<String>, String> {
        Ok(self.icon.clone())
    }
    fn uninstall_location(&self) -> Result<Option<String>, String> {
        Ok(self.location.clone())
    }
    fn free_bytes(&self, _dir: &Path) -> Result<u64, String> {
        Ok(self.free)
    }
    fn run_version(&self, _exe: &Path) -> Result<String, String> {
        self.version_text.clone().ok_or_else(|| "does not run".to_string())
    }
}

impl FakeHost {
    fn calls(&self, script: &str) -> Vec<Vec<String>> {
        self.scripts
            .lock()
            .unwrap()
            .iter()
            .filter(|(name, _)| name == script)
            .map(|(_, args)| args.clone())
            .collect()
    }
}

fn request(root: &Path, choices: Choices) -> InstallRequest {
    InstallRequest {
        root: root.to_path_buf(),
        choices,
        allow_elevated: false,
    }
}

// ------------------------------------------------------------------- install

#[test]
fn a_fresh_install_lays_out_every_file_and_wires_the_machine() {
    let work = scratch("fresh");
    let payload = make_payload(&work, "1.0.5");
    let root = work.join("MINK");
    let host = FakeHost::default();
    let outcome = flow::perform_install(&payload, &request(&root, Choices::defaults()), &host, &mut Quiet).unwrap();
    let layout = Layout::new(&root);

    assert_eq!(outcome.version, "1.0.5");
    assert!(outcome.warnings.is_empty(), "{:?}", outcome.warnings);
    assert!(layout.version_dir("1.0.5").join("bin").join("mink.exe").is_file());
    assert!(layout.version_dir("1.0.5").join("stdlib").join("json.mink").is_file());
    assert!(layout.version_dir("1.0.5").join("LICENSE").is_file());
    assert!(layout.version_dir("1.0.5").join(MANIFEST_NAME).is_file(), "the manifest travels with the version");
    assert!(!layout.version_dir("1.0.5").join("windows").exists(), "the kit is shared, not per version");
    assert!(layout.kit_dir().join("register-mink-filetype.ps1").is_file());
    assert!(layout.kit_dir().join("template.mink").is_file());
    assert_eq!(fs::read(layout.shim()).unwrap(), b"MZ fake mink.exe 1.0.5", "the launcher is a copy of that version");
    assert_eq!(fs::read_to_string(layout.default_path()).unwrap().trim(), "1.0.5");
    assert!(!layout.versions_dir().join("1.0.5.new").exists(), "no staging folder is left");
    assert!(!root.join("windows.new").exists());

    let record = Record::read(&layout.record_path()).unwrap();
    assert_eq!(record, outcome.record);
    assert_eq!(record.default, "1.0.5");
    assert_eq!(record.versions, vec!["1.0.5"]);
    assert!(record.path_added);

    // The machine was wired up through the kit that was just installed.
    let association = host.calls("register-mink-filetype.ps1");
    assert_eq!(association.len(), 1);
    assert_eq!(association[0][0], "-MinkExe");
    assert_eq!(association[0][1], layout.shim().display().to_string());
    assert!(association[0].contains(&"-Quiet".to_string()));
    let path = host.calls("mink-path.ps1");
    assert_eq!(path[0], vec!["-Add".to_string(), "-Directory".to_string(), layout.bin_dir().display().to_string()]);
    let entries = host.entries.lock().unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].version, "1.0.5");
    assert_eq!(entries[0].uninstall_command, format!("\"{}\" installer --uninstall", layout.shim().display()));
    let _ = fs::remove_dir_all(work);
}

#[test]
fn choices_decide_which_scripts_run_and_with_what() {
    let work = scratch("choices");
    let payload = make_payload(&work, "1.0.5");
    let root = work.join("MINK");
    let host = FakeHost::default();
    let mut choices = Choices::defaults();
    choices.add_to_path = false;
    choices.context_menu = false;
    choices.new_menu = false;
    choices.editor = Some(PathBuf::from("C:\\e\\code.exe"));
    flow::perform_install(&payload, &request(&root, choices), &host, &mut Quiet).unwrap();
    assert!(host.calls("mink-path.ps1").is_empty(), "PATH is not touched");
    let args = &host.calls("register-mink-filetype.ps1")[0];
    for expected in ["-NoContextMenu", "-NoNewMenu", "-Editor", "C:\\e\\code.exe"] {
        assert!(args.contains(&expected.to_string()), "{expected} in {args:?}");
    }
    assert!(!args.contains(&"-NoPreview".to_string()));

    let work2 = scratch("nofiletype");
    let payload2 = make_payload(&work2, "1.0.5");
    let host2 = FakeHost::default();
    let mut none = Choices::defaults();
    none.file_type = false;
    none.add_to_path = false;
    flow::perform_install(&payload2, &request(&work2.join("MINK"), none), &host2, &mut Quiet).unwrap();
    assert!(host2.calls("register-mink-filetype.ps1").is_empty());
    assert!(host2.calls("mink-path.ps1").is_empty());
    assert_eq!(host2.entries.lock().unwrap().len(), 1, "Apps & features is always written");
    let _ = fs::remove_dir_all(work);
    let _ = fs::remove_dir_all(work2);
}

#[test]
fn an_upgrade_keeps_the_old_version_and_makes_the_new_one_the_default() {
    let work = scratch("upgrade");
    let root = work.join("MINK");
    let host = FakeHost::default();
    let first = make_payload(&work, "1.0.4");
    flow::perform_install(&first, &request(&root, Choices::defaults()), &host, &mut Quiet).unwrap();
    let second = make_payload(&work, "1.0.5");
    let outcome = flow::perform_install(&second, &request(&root, Choices::defaults()), &host, &mut Quiet).unwrap();
    let layout = Layout::new(&root);
    assert_eq!(outcome.upgraded_from.as_deref(), Some("1.0.4"));
    assert_eq!(engine::list_versions(&layout), vec!["1.0.5", "1.0.4"]);
    assert_eq!(engine::default_version(&layout).as_deref(), Some("1.0.5"));
    assert_eq!(fs::read(layout.shim()).unwrap(), b"MZ fake mink.exe 1.0.5", "the launcher follows the newest");
    assert_eq!(fs::read(layout.version_dir("1.0.4").join("bin").join("mink.exe")).unwrap(), b"MZ fake mink.exe 1.0.4");
    assert_eq!(outcome.record.versions, vec!["1.0.4", "1.0.5"]);

    engine::set_default(&layout, "1.0.4").unwrap();
    assert_eq!(engine::default_version(&layout).as_deref(), Some("1.0.4"));
    assert_eq!(Record::read(&layout.record_path()).unwrap().default, "1.0.4");
    assert!(engine::set_default(&layout, "9.9.9").unwrap_err().to_string().contains("not installed"));
    let _ = fs::remove_dir_all(work);
}

#[test]
fn reinstalling_the_same_version_replaces_it_cleanly() {
    let work = scratch("again");
    let payload = make_payload(&work, "1.0.5");
    let root = work.join("MINK");
    let host = FakeHost::default();
    flow::perform_install(&payload, &request(&root, Choices::defaults()), &host, &mut Quiet).unwrap();
    // Damage the installed copy, then install again.
    let layout = Layout::new(&root);
    fs::write(layout.version_dir("1.0.5").join("stdlib").join("json.mink"), "broken").unwrap();
    flow::perform_install(&payload, &request(&root, Choices::defaults()), &host, &mut Quiet).unwrap();
    assert_eq!(fs::read_to_string(layout.version_dir("1.0.5").join("stdlib").join("json.mink")).unwrap(), "fn json_x() {}");
    for leftover in ["1.0.5.new", "1.0.5.old"] {
        assert!(!layout.versions_dir().join(leftover).exists(), "{leftover}");
    }
    assert!(!layout.bin_dir().join("mink.exe.old").exists());
    let _ = fs::remove_dir_all(work);
}

// ------------------------------------------------------------------ refusals

#[test]
fn a_damaged_payload_is_refused_before_anything_is_written() {
    let work = scratch("damaged");
    let payload = make_payload(&work, "1.0.5");
    fs::write(payload.join("stdlib").join("json.mink"), "tampered").unwrap();
    let root = work.join("MINK");
    let host = FakeHost::default();
    let error = flow::perform_install(&payload, &request(&root, Choices::defaults()), &host, &mut Quiet).unwrap_err();
    assert!(matches!(error, InstallError::Payload(_)), "{error:?}");
    assert_eq!(error.exit_code(), 7);
    assert!(error.to_string().contains("json.mink"), "{error}");
    assert!(!root.exists(), "no folder was created");
    assert!(host.scripts.lock().unwrap().is_empty());
    let _ = fs::remove_dir_all(work);
}

#[test]
fn a_folder_with_other_files_is_refused_and_left_alone() {
    let work = scratch("foreign");
    let payload = make_payload(&work, "1.0.5");
    let root = work.join("Documents");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("my-notes.txt"), "mine").unwrap();
    let error = flow::perform_install(&payload, &request(&root, Choices::defaults()), &FakeHost::default(), &mut Quiet).unwrap_err();
    assert!(matches!(error, InstallError::Folder(_)));
    assert_eq!(error.exit_code(), 6);
    assert!(error.to_string().contains("already holds other files"));
    let names: Vec<_> = fs::read_dir(&root).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(names.len(), 1, "nothing was added");
    assert_eq!(fs::read_to_string(root.join("my-notes.txt")).unwrap(), "mine");

    assert!(engine::check_folder(Path::new("C:\\")).is_err(), "a drive root is not a place to install");
    let file = work.join("a-file");
    fs::write(&file, "x").unwrap();
    assert!(engine::check_folder(&file).unwrap_err().to_string().contains("is a file"));
    assert!(engine::check_folder(&work.join("new")).unwrap().is_none());
    let empty = work.join("empty");
    fs::create_dir_all(&empty).unwrap();
    assert!(engine::check_folder(&empty).unwrap().is_none());
    let _ = fs::remove_dir_all(work);
}

#[test]
fn running_as_an_administrator_is_refused_unless_allowed() {
    let work = scratch("elevated");
    let payload = make_payload(&work, "1.0.5");
    let root = work.join("MINK");
    let host = FakeHost {
        elevated: true,
        ..Default::default()
    };
    let error = flow::perform_install(&payload, &request(&root, Choices::defaults()), &host, &mut Quiet).unwrap_err();
    assert_eq!(error, InstallError::Elevated);
    assert_eq!(error.exit_code(), 3);
    assert!(!root.exists());
    let mut allowed = request(&root, Choices::defaults());
    allowed.allow_elevated = true;
    assert!(flow::perform_install(&payload, &allowed, &host, &mut Quiet).is_ok());
    let _ = fs::remove_dir_all(work);
}

#[test]
fn a_failed_copy_leaves_the_previous_install_working() {
    let work = scratch("rollback");
    let root = work.join("MINK");
    let host = FakeHost::default();
    let first = make_payload(&work, "1.0.4");
    flow::perform_install(&first, &request(&root, Choices::defaults()), &host, &mut Quiet).unwrap();
    let layout = Layout::new(&root);
    let before = fs::read(layout.shim()).unwrap();
    // The second install cannot stage because a file sits where its staging folder must go.
    let second = make_payload(&work, "1.0.5");
    fs::write(layout.versions_dir().join("1.0.5.new"), "in the way").unwrap();
    let error = flow::perform_install(&second, &request(&root, Choices::defaults()), &host, &mut Quiet).unwrap_err();
    assert!(matches!(error, InstallError::Io(_) | InstallError::Locked(_)), "{error:?}");
    assert_eq!(fs::read(layout.shim()).unwrap(), before, "the launcher is untouched");
    assert_eq!(engine::default_version(&layout).as_deref(), Some("1.0.4"));
    assert_eq!(engine::list_versions(&layout), vec!["1.0.4"]);
    let _ = fs::remove_dir_all(work);
}

#[test]
fn script_failures_become_warnings_not_a_failed_install() {
    let work = scratch("warn");
    let payload = make_payload(&work, "1.0.5");
    let host = FakeHost {
        script_code: 1,
        script_text: "owned by Contoso".to_string(),
        ..Default::default()
    };
    let outcome = flow::perform_install(&payload, &request(&work.join("MINK"), Choices::defaults()), &host, &mut Quiet).unwrap();
    assert_eq!(outcome.warnings.len(), 2, "{:?}", outcome.warnings);
    assert!(outcome.warnings[0].contains("file type was not set up"));
    assert!(outcome.warnings[0].contains("owned by Contoso"));
    assert!(outcome.warnings[1].contains("PATH was not changed"));
    assert!(Layout::new(work.join("MINK")).shim().is_file(), "the files are installed");
    let _ = fs::remove_dir_all(work);
}

#[test]
fn a_path_entry_that_was_already_there_is_not_ours_to_remove() {
    let work = scratch("pathold");
    let payload = make_payload(&work, "1.0.5");
    let root = work.join("MINK");
    let host = FakeHost {
        script_text: "C:\\x is already on your PATH.".to_string(),
        ..Default::default()
    };
    let outcome = flow::perform_install(&payload, &request(&root, Choices::defaults()), &host, &mut Quiet).unwrap();
    assert!(!outcome.record.path_added);
    // An earlier install of ours put it there; reinstalling keeps owning it.
    let layout = Layout::new(&root);
    let mut record = Record::read(&layout.record_path()).unwrap();
    record.path_added = true;
    record.write(&layout.record_path()).unwrap();
    let again = flow::perform_install(&payload, &request(&root, Choices::defaults()), &host, &mut Quiet).unwrap();
    assert!(again.record.path_added);
    let _ = fs::remove_dir_all(work);
}

// ----------------------------------------------------------------- uninstall

#[test]
fn uninstall_removes_what_was_installed_and_only_that() {
    let work = scratch("remove");
    let payload = make_payload(&work, "1.0.5");
    let root = work.join("MINK");
    let host = FakeHost::default();
    flow::perform_install(&payload, &request(&root, Choices::defaults()), &host, &mut Quiet).unwrap();
    let second = make_payload(&work, "1.0.6");
    flow::perform_install(&second, &request(&root, Choices::defaults()), &host, &mut Quiet).unwrap();
    // A file of the user's, dropped into the folder afterwards, must survive.
    fs::write(root.join("notes.txt"), "keep me").unwrap();

    let host = FakeHost::default();
    let warnings = flow::perform_uninstall(&root, &host, &mut Quiet).unwrap();
    assert!(warnings.is_empty());
    let layout = Layout::new(&root);
    assert!(!layout.versions_dir().exists() && !layout.bin_dir().exists() && !layout.kit_dir().exists());
    assert!(!layout.record_path().exists() && !layout.default_path().exists());
    assert_eq!(fs::read_to_string(root.join("notes.txt")).unwrap(), "keep me");
    assert!(root.exists(), "the folder stays because something else is in it");
    assert!(host.calls("register-mink-filetype.ps1")[0].contains(&"-Uninstall".to_string()));
    assert_eq!(host.calls("mink-path.ps1")[0][0], "-Remove");
    assert!(*host.removed_entry.lock().unwrap());
    let _ = fs::remove_dir_all(work);
}

#[test]
fn uninstall_removes_the_folder_when_nothing_else_is_in_it() {
    let work = scratch("removeall");
    let payload = make_payload(&work, "1.0.5");
    let root = work.join("MINK");
    flow::perform_install(&payload, &request(&root, Choices::defaults()), &FakeHost::default(), &mut Quiet).unwrap();
    flow::perform_uninstall(&root, &FakeHost::default(), &mut Quiet).unwrap();
    assert!(!root.exists());
    let _ = fs::remove_dir_all(work);
}

#[test]
fn uninstall_leaves_the_path_alone_when_it_was_never_changed() {
    let work = scratch("nopath");
    let payload = make_payload(&work, "1.0.5");
    let root = work.join("MINK");
    let mut choices = Choices::defaults();
    choices.add_to_path = false;
    flow::perform_install(&payload, &request(&root, choices), &FakeHost::default(), &mut Quiet).unwrap();
    let host = FakeHost::default();
    flow::perform_uninstall(&root, &host, &mut Quiet).unwrap();
    assert!(host.calls("mink-path.ps1").is_empty());
    let _ = fs::remove_dir_all(work);
}

#[test]
fn uninstall_refuses_a_folder_that_is_not_an_install() {
    let work = scratch("notinstall");
    fs::write(work.join("a.txt"), "x").unwrap();
    let error = flow::perform_uninstall(&work, &FakeHost::default(), &mut Quiet).unwrap_err();
    assert!(error.to_string().contains("does not hold a MINK install"));
    assert_eq!(fs::read_to_string(work.join("a.txt")).unwrap(), "x");
    let _ = fs::remove_dir_all(work);
}

// ------------------------------------------------------------------ arguments

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

#[test]
fn installer_arguments_parse() {
    let parsed = parse_args(&args(&[
        "--silent", "--dir", "C:\\M", "--payload", "D:\\p", "--editor", "notepad", "--no-association",
        "--no-context-menu", "--no-new-menu", "--no-preview", "--no-default-apps", "--no-path", "--log", "x.log",
    ]))
    .unwrap();
    assert!(parsed.silent && parsed.no_association && parsed.no_path);
    assert_eq!(parsed.dir, Some(PathBuf::from("C:\\M")));
    let choices = choices_from(&parsed);
    assert!(!choices.file_type && !choices.context_menu && !choices.new_menu);
    assert!(!choices.preview && !choices.default_apps && !choices.add_to_path);
    assert_eq!(choices.editor, None);
    assert!(parse_args(&args(&["/S"])).unwrap().silent, "the usual installer switch works");
    assert!(parse_args(&args(&["--bogus"])).unwrap_err().contains("unknown option"));
    assert!(parse_args(&args(&["--dir"])).unwrap_err().contains("missing value"));
    assert!(parse_args(&args(&["--port", "x"])).is_err());
    let editor = parse_args(&args(&["--editor", "C:\\e\\code.exe"])).unwrap();
    assert_eq!(choices_from(&editor).editor, Some(PathBuf::from("C:\\e\\code.exe")));
}

#[test]
fn make_manifest_writes_a_manifest_the_installer_accepts() {
    let work = scratch("makemanifest");
    let payload = make_payload(&work, "1.0.5");
    fs::remove_file(payload.join(MANIFEST_NAME)).unwrap();
    let parsed = parse_args(&args(&["--make-manifest", payload.to_str().unwrap(), "--version", "2.0.0"])).unwrap();
    assert_eq!(run(&parsed, Arc::new(FakeHost::default())), 0);
    let manifest = flow::read_manifest(&payload).unwrap();
    assert_eq!(manifest.version, "2.0.0");
    assert_eq!(manifest.files.len(), 9);
    let missing_version = parse_args(&args(&["--make-manifest", payload.to_str().unwrap()])).unwrap();
    assert_eq!(run(&missing_version, Arc::new(FakeHost::default())), 2);
    let _ = fs::remove_dir_all(work);
}

// --------------------------------------------------------------- the window

struct Response {
    status: u16,
    headers: String,
    body: String,
}

fn http(port: u16, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> Response {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let mut request = format!("{method} {path} HTTP/1.1\r\n");
    let mut has_host = false;
    for (name, value) in headers {
        if name.eq_ignore_ascii_case("host") {
            has_host = true;
        }
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    if !has_host {
        request.push_str(&format!("Host: 127.0.0.1:{port}\r\n"));
    }
    request.push_str(&format!("Content-Length: {}\r\n\r\n{body}", body.len()));
    stream.write_all(request.as_bytes()).unwrap();
    let mut raw = String::new();
    stream.read_to_string(&mut raw).unwrap();
    let (head, body) = raw.split_once("\r\n\r\n").unwrap_or((&raw, ""));
    let status = head.split_whitespace().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    Response {
        status,
        headers: head.to_string(),
        body: body.to_string(),
    }
}

struct Running {
    port: u16,
    token: String,
    handle: std::thread::JoinHandle<u8>,
}

fn start_server(task: server::Task, payload: Option<PathBuf>, root: PathBuf, idle_ms: u64) -> Running {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let token = server::make_token();
    let config = server::Config {
        token: token.clone(),
        version: "1.0.5".to_string(),
        task,
        payload,
        payload_size: 12_345_678,
        default_root: root.clone(),
        existing: None,
        uninstall_root: Some(root),
        editors: vec![crate::setup::Editor {
            name: "Visual Studio Code".to_string(),
            path: PathBuf::from("C:\\vs\\Code.exe"),
        }],
        on_path: false,
        allow_elevated: false,
        idle_limit: Duration::from_millis(idle_ms),
        identity: support::Identity::default(),
    };
    let handle = std::thread::spawn(move || server::serve(config, Arc::new(FakeHost::default()), listener));
    Running { port, token, handle }
}

fn api<'a>(running: &'a Running) -> Vec<(&'a str, &'a str)> {
    vec![("X-Mink-Token", running.token.as_str())]
}

#[test]
fn the_page_needs_its_token_and_the_right_host() {
    let work = scratch("page");
    let running = start_server(server::Task::Install, None, work.join("MINK"), 20_000);
    let p = running.port;

    let no_token = http(p, "GET", "/", &[], "");
    assert_eq!(no_token.status, 403);
    let wrong = http(p, "GET", "/?t=nope", &[], "");
    assert_eq!(wrong.status, 403);
    let page = http(p, "GET", &format!("/?t={}", running.token), &[], "");
    assert_eq!(page.status, 200);
    assert!(page.body.contains("MINK Setup"));
    assert!(page.body.contains(&running.token), "the token is placed in the page");
    assert!(page.headers.contains("Content-Security-Policy"), "{}", page.headers);
    assert!(page.headers.contains("default-src 'none'"));
    assert!(!page.body.contains("__TOKEN__"));

    // A page served under another name (DNS rebinding) is refused.
    let rebound = http(p, "GET", &format!("/?t={}", running.token), &[("Host", "evil.example:80")], "");
    assert_eq!(rebound.status, 403);

    for asset in ["/installer.css", "/installer.js", "/logo.svg"] {
        let response = http(p, "GET", asset, &[], "");
        assert_eq!(response.status, 200, "{asset}");
        assert!(!response.body.is_empty());
    }
    assert_eq!(http(p, "GET", "/nothing", &[], "").status, 404);

    http(p, "POST", "/api/finish", &api(&running), "{}");
    assert_eq!(running.handle.join().unwrap(), 8, "closing before anything happened is a cancel");
    let _ = fs::remove_dir_all(work);
}

#[test]
fn the_api_needs_the_token() {
    let work = scratch("token");
    let running = start_server(server::Task::Install, None, work.join("MINK"), 20_000);
    let p = running.port;
    assert_eq!(http(p, "GET", "/api/state", &[], "").status, 403);
    assert_eq!(http(p, "GET", "/api/state", &[("X-Mink-Token", "wrong")], "").status, 403);
    assert_eq!(http(p, "POST", "/api/install", &[], "{}").status, 403);
    let state = http(p, "GET", "/api/state", &api(&running), "");
    assert_eq!(state.status, 200);
    let value = json::parse(&state.body).unwrap();
    assert_eq!(value.get("version").and_then(|v| v.as_str()), Some("1.0.5"));
    assert_eq!(value.get("task").and_then(|v| v.as_str()), Some("install"));
    assert_eq!(value.get("sizeBytes"), Some(&Value::Number(12_345_678.0)));
    assert_eq!(value.get("elevated").and_then(|v| v.as_bool()), Some(false));
    http(p, "POST", "/api/finish", &api(&running), "{}");
    running.handle.join().unwrap();
    let _ = fs::remove_dir_all(work);
}

#[test]
fn an_install_through_the_window_runs_and_reports_progress() {
    let work = scratch("window");
    let payload = make_payload(&work, "1.0.5");
    let root = work.join("MINK");
    let running = start_server(server::Task::Install, Some(payload), root.clone(), 20_000);
    let p = running.port;
    let body = Value::object(vec![
        ("dir", Value::text(root.display().to_string())),
        ("fileType", Value::Bool(true)),
        ("contextMenu", Value::Bool(true)),
        ("newMenu", Value::Bool(false)),
        ("preview", Value::Bool(true)),
        ("defaultApps", Value::Bool(true)),
        ("addToPath", Value::Bool(false)),
        ("editor", Value::text("C:\\vs\\Code.exe")),
    ])
    .to_json();
    let started = http(p, "POST", "/api/install", &api(&running), &body);
    assert_eq!(started.status, 200, "{}", started.body);

    let mut last = Value::Null;
    for _ in 0..200 {
        let progress = http(p, "GET", "/api/progress", &api(&running), "");
        last = json::parse(&progress.body).unwrap();
        if last.get("state").and_then(|s| s.as_str()) == Some("done") {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    assert_eq!(last.get("state").and_then(|s| s.as_str()), Some("done"), "{}", last.to_json());
    assert_eq!(last.get("percent"), Some(&Value::Number(100.0)));
    let summary = last.get("summary").unwrap();
    assert_eq!(summary.get("version").and_then(|v| v.as_str()), Some("1.0.5"));
    assert!(Layout::new(&root).shim().is_file());
    let record = Record::read(&Layout::new(&root).record_path()).unwrap();
    assert!(!record.choices.new_menu && record.choices.context_menu);
    assert_eq!(record.choices.editor, Some(PathBuf::from("C:\\vs\\Code.exe")));

    http(p, "POST", "/api/finish", &api(&running), "{}");
    assert_eq!(running.handle.join().unwrap(), 0);
    let _ = fs::remove_dir_all(work);
}

#[test]
fn the_window_refuses_bad_requests_without_touching_the_disk() {
    let work = scratch("badreq");
    let payload = make_payload(&work, "1.0.5");
    let root = work.join("MINK");
    let running = start_server(server::Task::Install, Some(payload), root.clone(), 20_000);
    let p = running.port;
    let post = |body: &str| http(p, "POST", "/api/install", &api(&running), body);
    assert_eq!(post("not json").status, 400);
    assert_eq!(post("{}").status, 400);
    let relative = post(r#"{"dir":"MINK","fileType":true}"#);
    assert_eq!(relative.status, 400);
    assert!(relative.body.contains("full path"), "{}", relative.body);
    let parent = post(&format!(r#"{{"dir":"{}\\..\\x","fileType":true}}"#, work.display().to_string().replace('\\', "\\\\")));
    assert_eq!(parent.status, 400);
    assert!(parent.body.contains(".."), "{}", parent.body);
    let editor = post(&format!(
        r#"{{"dir":"{}","fileType":true,"editor":"C:\\Windows\\System32\\cmd.exe"}}"#,
        root.display().to_string().replace('\\', "\\\\")
    ));
    assert_eq!(editor.status, 400, "an editor the installer did not find is refused");
    assert!(!root.exists());
    http(p, "POST", "/api/finish", &api(&running), "{}");
    running.handle.join().unwrap();
    let _ = fs::remove_dir_all(work);
}

#[test]
fn a_failed_install_through_the_window_reports_the_reason() {
    let work = scratch("windowfail");
    let payload = make_payload(&work, "1.0.5");
    fs::write(payload.join("LICENSE"), "tampered").unwrap();
    let root = work.join("MINK");
    let running = start_server(server::Task::Install, Some(payload), root.clone(), 20_000);
    let p = running.port;
    let body = format!(r#"{{"dir":"{}","fileType":false}}"#, root.display().to_string().replace('\\', "\\\\"));
    assert_eq!(http(p, "POST", "/api/install", &api(&running), &body).status, 200);
    let mut last = Value::Null;
    for _ in 0..200 {
        last = json::parse(&http(p, "GET", "/api/progress", &api(&running), "").body).unwrap();
        if last.get("state").and_then(|s| s.as_str()) == Some("error") {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    assert_eq!(last.get("state").and_then(|s| s.as_str()), Some("error"));
    assert!(last.get("error").and_then(|e| e.as_str()).unwrap().contains("LICENSE"));
    http(p, "POST", "/api/finish", &api(&running), "{}");
    assert_eq!(running.handle.join().unwrap(), 7, "the exit code is the damaged-payload code");
    let _ = fs::remove_dir_all(work);
}

#[test]
fn a_removal_through_the_window_works() {
    let work = scratch("windowremove");
    let payload = make_payload(&work, "1.0.5");
    let root = work.join("MINK");
    flow::perform_install(&payload, &request(&root, Choices::defaults()), &FakeHost::default(), &mut Quiet).unwrap();
    let running = start_server(server::Task::Uninstall, None, root.clone(), 20_000);
    let p = running.port;
    assert_eq!(http(p, "POST", "/api/uninstall", &api(&running), "{}").status, 200);
    let mut last = Value::Null;
    for _ in 0..200 {
        last = json::parse(&http(p, "GET", "/api/progress", &api(&running), "").body).unwrap();
        if last.get("state").and_then(|s| s.as_str()) == Some("done") {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    assert_eq!(last.get("state").and_then(|s| s.as_str()), Some("done"));
    assert!(!root.exists());
    http(p, "POST", "/api/finish", &api(&running), "{}");
    assert_eq!(running.handle.join().unwrap(), 0);
    let _ = fs::remove_dir_all(work);
}

#[test]
fn a_window_that_never_connects_or_goes_quiet_is_a_cancel() {
    let work = scratch("quiet");
    // Never connects: the first wait is three times the idle limit.
    let never = start_server(server::Task::Install, None, work.join("MINK"), 100);
    assert_eq!(never.handle.join().unwrap(), 8);
    // Connects, pings once, then goes quiet.
    let running = start_server(server::Task::Install, None, work.join("MINK2"), 200);
    http(running.port, "POST", "/api/ping", &api(&running), "{}");
    assert_eq!(running.handle.join().unwrap(), 8);
    let _ = fs::remove_dir_all(work);
}

#[test]
fn oversized_and_malformed_requests_do_not_hang_the_server() {
    let work = scratch("hostile");
    let running = start_server(server::Task::Install, None, work.join("MINK"), 20_000);
    let p = running.port;
    // A body larger than the limit is dropped.
    let big = "x".repeat(70_000);
    let mut stream = TcpStream::connect(("127.0.0.1", p)).unwrap();
    let _ = stream.write_all(
        format!("POST /api/install HTTP/1.1\r\nHost: 127.0.0.1:{p}\r\nX-Mink-Token: {}\r\nContent-Length: {}\r\n\r\n{big}", running.token, big.len())
            .as_bytes(),
    );
    let mut sink = String::new();
    let _ = stream.read_to_string(&mut sink);
    // Garbage instead of HTTP.
    let mut garbage = TcpStream::connect(("127.0.0.1", p)).unwrap();
    let _ = garbage.write_all(b"\x00\x01\x02 not http at all\r\n\r\n");
    let mut sink = String::new();
    let _ = garbage.read_to_string(&mut sink);
    // The server still answers.
    assert_eq!(http(p, "GET", "/api/state", &api(&running), "").status, 200);
    http(p, "POST", "/api/finish", &api(&running), "{}");
    running.handle.join().unwrap();
    let _ = fs::remove_dir_all(work);
}

#[test]
fn tokens_differ_between_calls() {
    let a = server::make_token();
    let b = server::make_token();
    assert_eq!(a.len(), 64);
    assert_ne!(a, b);
    assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
}

#[test]
fn version_names_cannot_leave_the_versions_folder() {
    use crate::installer::engine::is_version_name;
    for good in ["1.0.5", "1.0.5-beta.1", "2.0.0+build_7", "v1"] {
        assert!(is_version_name(good), "{good}");
    }
    for bad in ["", ".", "..", "..\\..\\evil", "../x", "a\\b", "C:\\x", ".hidden", "1.0 5", "a;b", &"9".repeat(65)] {
        assert!(!is_version_name(bad), "{bad:?} must be refused");
    }
}

#[test]
fn a_manifest_with_an_unsafe_version_is_refused() {
    let digest = "0".repeat(64);
    let text = format!("mink-payload 1\nversion ..\\..\\evil\n{digest} 1 a.txt\n");
    let err = crate::installer::manifest::Manifest::parse(&text).unwrap_err();
    assert!(err.contains("unsafe version"), "{err}");
}

#[test]
fn a_hostile_version_file_never_reaches_the_launcher_path() {
    use crate::installer::engine::{default_version, Layout};
    let dir = std::env::temp_dir().join(format!("mink_hostile_ver_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("default-version.txt"), "..\\..\\evil\n").unwrap();
    assert_eq!(default_version(&Layout::new(&dir)), None);
    let _ = std::fs::remove_dir_all(&dir);
}

// -------------------------------------------------------------------- doctor

use super::doctor::{self, Check, FixId, Group, Risk, State};

/// A host that reports a healthy machine for the install in `root`.
fn healthy_host(root: &Path) -> FakeHost {
    let layout = Layout::new(root);
    FakeHost {
        user_path: Mutex::new(Some(format!("C:\\Tools;{}", layout.bin_dir().display()))),
        machine_path: Some("C:\\Windows\\System32".to_string()),
        owner: Some("MINK.SourceFile".to_string()),
        icon: Some(layout.kit_dir().join("mink-app.ico").display().to_string()),
        location: Some(root.display().to_string()),
        free: 5_000_000_000,
        version_text: Some("mink 1.0.5".to_string()),
        ..FakeHost::default()
    }
}

fn installed(label: &str) -> (PathBuf, PathBuf, FakeHost) {
    let work = scratch(label);
    let payload = make_payload(&work, "1.0.5");
    let root = work.join("MINK");
    flow::perform_install(&payload, &request(&root, Choices::defaults()), &FakeHost::default(), &mut Quiet).unwrap();
    let host = healthy_host(&root);
    (work, root, host)
}

fn find<'a>(checks: &'a [Check], id: &str) -> &'a Check {
    checks.iter().find(|c| c.id == id).unwrap_or_else(|| panic!("no check {id} in {:?}", checks.iter().map(|c| c.id).collect::<Vec<_>>()))
}

#[test]
fn a_healthy_install_has_no_warnings() {
    let (work, root, host) = installed("doc_ok");
    let checks = doctor::run(&Layout::new(&root), &host);
    let bad: Vec<_> = checks.iter().filter(|c| c.state != State::Ok).map(|c| (c.id, c.detail.clone())).collect();
    assert!(bad.is_empty(), "{bad:?}");
    assert_eq!(doctor::worst(&checks), State::Ok);
    let _ = fs::remove_dir_all(work);
}

#[test]
fn a_missing_record_is_a_problem_and_can_be_rewritten() {
    let (work, root, host) = installed("doc_record");
    let layout = Layout::new(&root);
    fs::remove_file(layout.record_path()).unwrap();
    let c = doctor::run(&layout, &host);
    let check = find(&c, "files.record");
    assert_eq!(check.state, State::Problem);
    assert_eq!(check.fix.as_ref().unwrap().id, FixId::RewriteRecord);
    assert_eq!(check.fix.as_ref().unwrap().risk, Risk::Safe);
    let _ = fs::remove_dir_all(work);
}

#[test]
fn a_changed_or_missing_program_file_is_found_by_name() {
    let (work, root, host) = installed("doc_files");
    let layout = Layout::new(&root);
    fs::write(layout.version_dir("1.0.5").join("stdlib").join("json.mink"), "tampered").unwrap();
    fs::remove_file(layout.version_dir("1.0.5").join("stdlib").join("math.mink")).unwrap();
    let c = doctor::run(&layout, &host);
    let check = find(&c, "files.versions");
    assert_eq!(check.state, State::Problem);
    assert!(check.detail.contains("json.mink was changed"), "{}", check.detail);
    assert!(check.detail.contains("math.mink is missing"), "{}", check.detail);
    assert_eq!(check.fix.as_ref().unwrap().id, FixId::ReinstallFromPayload);
    assert_eq!(check.group, Group::Files);
    let _ = fs::remove_dir_all(work);
}

#[test]
fn a_missing_version_folder_is_found() {
    let (work, root, host) = installed("doc_vfolder");
    let layout = Layout::new(&root);
    fs::remove_dir_all(layout.version_dir("1.0.5")).unwrap();
    let c = doctor::run(&layout, &host);
    assert_eq!(find(&c, "files.versions").state, State::Problem);
    assert!(find(&c, "files.versions").detail.contains("missing version folder"));
    assert_eq!(find(&c, "files.default").state, State::Problem);
    let _ = fs::remove_dir_all(work);
}

#[test]
fn a_bad_default_version_can_be_reset_to_the_newest() {
    let (work, root, host) = installed("doc_default");
    let layout = Layout::new(&root);
    fs::write(layout.default_path(), "9.9.9\n").unwrap();
    let c = doctor::run(&layout, &host);
    let check = find(&c, "files.default");
    assert_eq!(check.state, State::Problem);
    assert_eq!(check.fix.as_ref().unwrap().id, FixId::SetDefault);
    fs::remove_file(layout.default_path()).unwrap();
    let c = doctor::run(&layout, &host);
    assert!(find(&c, "files.default").detail.contains("missing"));
    let _ = fs::remove_dir_all(work);
}

#[test]
fn a_launcher_that_is_missing_or_different_is_reported() {
    let (work, root, host) = installed("doc_launcher");
    let layout = Layout::new(&root);
    fs::write(layout.shim(), "something else").unwrap();
    let c = doctor::run(&layout, &host);
    let check = find(&c, "files.launcher");
    assert_eq!(check.state, State::Warning);
    assert_eq!(check.fix.as_ref().unwrap().id, FixId::RestoreLauncher);
    fs::remove_file(layout.shim()).unwrap();
    let c = doctor::run(&layout, &host);
    assert_eq!(find(&c, "files.launcher").state, State::Problem);
    assert_eq!(find(&c, "other.runs").state, State::Problem);
    let _ = fs::remove_dir_all(work);
}

#[test]
fn a_launcher_that_will_not_run_is_a_problem() {
    let (work, root, mut host) = installed("doc_runs");
    host.version_text = None;
    let c = doctor::run(&Layout::new(&root), &host);
    assert_eq!(find(&c, "other.runs").state, State::Problem);
    let _ = fs::remove_dir_all(work);
}

#[test]
fn path_missing_duplicated_or_not_wanted() {
    let (work, root, host) = installed("doc_path");
    let layout = Layout::new(&root);
    let bin = layout.bin_dir().display().to_string();
    *host.user_path.lock().unwrap() = Some("C:\\Tools".to_string());
    let c = doctor::run(&layout, &host);
    let check = find(&c, "windows.path");
    assert_eq!(check.state, State::Problem);
    assert_eq!(check.fix.as_ref().unwrap().id, FixId::AddToPath);
    assert_eq!(check.fix.as_ref().unwrap().risk, Risk::Careful);
    *host.user_path.lock().unwrap() = Some(format!("{bin};C:\\Tools;{bin}\\"));
    let c = doctor::run(&layout, &host);
    assert_eq!(find(&c, "windows.path").state, State::Warning);
    assert!(find(&c, "windows.path").detail.contains("2 times"));
    let _ = fs::remove_dir_all(work);
}

#[test]
fn another_mink_earlier_on_the_path_is_found_with_every_action() {
    let (work, root, host) = installed("doc_shadow");
    let layout = Layout::new(&root);
    let other = work.join("old mink");
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join("mink.exe"), "MZ old").unwrap();
    *host.user_path.lock().unwrap() = Some(format!("{};{}", other.display(), layout.bin_dir().display()));
    let c = doctor::run(&layout, &host);
    let shadow = find(&c, "windows.shadow");
    assert_eq!(shadow.state, State::Warning);
    assert!(shadow.detail.contains("old mink"));
    assert_eq!(shadow.fix.as_ref().unwrap().id, FixId::MovePathFirst);
    let copy = find(&c, "windows.shadow_copy");
    assert_eq!(copy.fix.as_ref().unwrap().risk, Risk::Risky);
    assert_eq!(copy.fix.as_ref().unwrap().id, FixId::RemoveOtherCopy(other.join("mink.exe")));

    // After ours it is only a note.
    *host.user_path.lock().unwrap() = Some(format!("{};{}", layout.bin_dir().display(), other.display()));
    let c = doctor::run(&layout, &host);
    assert_eq!(find(&c, "windows.shadow").state, State::Ok);
    assert!(find(&c, "windows.shadow").detail.contains("after this one"));
    let _ = fs::remove_dir_all(work);
}

#[test]
fn a_machine_path_mink_always_wins_so_there_is_no_reorder_fix() {
    let (work, root, mut host) = installed("doc_machine");
    let layout = Layout::new(&root);
    let other = work.join("machine mink");
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join("mink.exe"), "MZ").unwrap();
    host.machine_path = Some(other.display().to_string());
    let c = doctor::run(&layout, &host);
    let shadow = find(&c, "windows.shadow");
    assert_eq!(shadow.state, State::Warning);
    assert!(shadow.fix.is_none(), "reordering the user PATH cannot beat the machine PATH");
    let _ = fs::remove_dir_all(work);
}

#[test]
fn the_file_type_is_checked_for_owner_and_icon() {
    let (work, root, mut host) = installed("doc_type");
    let layout = Layout::new(&root);
    host.owner = None;
    let c = doctor::run(&layout, &host);
    assert_eq!(find(&c, "windows.file_type").state, State::Problem);
    assert_eq!(find(&c, "windows.file_type").fix.as_ref().unwrap().id, FixId::RegisterFileType);
    host.owner = Some("Other.App".to_string());
    assert_eq!(find(&doctor::run(&layout, &host), "windows.file_type").state, State::Warning);
    host.owner = Some("MINK.SourceFile".to_string());
    host.icon = Some(work.join("gone.ico").display().to_string());
    assert_eq!(find(&doctor::run(&layout, &host), "windows.file_type").state, State::Problem);
    host.icon = None;
    assert_eq!(find(&doctor::run(&layout, &host), "windows.file_type").state, State::Warning);
    let _ = fs::remove_dir_all(work);
}

#[test]
fn the_apps_entry_is_checked_for_presence_and_location() {
    let (work, root, mut host) = installed("doc_apps");
    let layout = Layout::new(&root);
    host.location = None;
    let c = doctor::run(&layout, &host);
    assert_eq!(find(&c, "windows.apps_entry").state, State::Problem);
    assert_eq!(find(&c, "windows.apps_entry").fix.as_ref().unwrap().id, FixId::WriteAppsEntry);
    host.location = Some("D:\\Somewhere\\Else".to_string());
    assert_eq!(find(&doctor::run(&layout, &host), "windows.apps_entry").state, State::Warning);
    let _ = fs::remove_dir_all(work);
}

#[test]
fn low_disk_space_is_a_warning() {
    let (work, root, mut host) = installed("doc_space");
    host.free = 10 * 1024 * 1024;
    let c = doctor::run(&Layout::new(&root), &host);
    assert_eq!(find(&c, "other.space").state, State::Warning);
    assert!(find(&c, "other.space").detail.contains("10 MB"));
    let _ = fs::remove_dir_all(work);
}

#[test]
fn a_folder_with_no_install_reports_problems_and_changes_nothing() {
    let work = scratch("doc_none");
    let root = work.join("MINK");
    let host = healthy_host(&root);
    let before: Vec<_> = fs::read_dir(&work).unwrap().map(|e| e.unwrap().path()).collect();
    let c = doctor::run(&Layout::new(&root), &host);
    assert_eq!(find(&c, "files.record").state, State::Problem);
    assert_eq!(doctor::worst(&c), State::Problem);
    let after: Vec<_> = fs::read_dir(&work).unwrap().map(|e| e.unwrap().path()).collect();
    assert_eq!(before, after, "the doctor only looks");
    let _ = fs::remove_dir_all(work);
}

// --------------------------------------------------------------------- fixes

use super::fixes;

/// A machine that remembers what the fixes do to it, so a fix can be proven by looking again.
struct SimHost {
    user_path: Mutex<Option<String>>,
    machine_path: Option<String>,
    owner: Mutex<Option<String>>,
    icon: Mutex<Option<String>>,
    location: Mutex<Option<String>>,
    fail_scripts: bool,
    registrations: Mutex<Vec<Vec<String>>>,
    fetches: Mutex<std::collections::HashMap<String, Vec<u8>>>,
}

impl SimHost {
    fn healthy(root: &Path) -> Self {
        let layout = Layout::new(root);
        Self {
            user_path: Mutex::new(Some(format!("C:\\Tools;{}", layout.bin_dir().display()))),
            machine_path: Some("C:\\Windows\\System32".to_string()),
            owner: Mutex::new(Some("MINK.SourceFile".to_string())),
            icon: Mutex::new(Some(layout.kit_dir().join("mink-app.ico").display().to_string())),
            location: Mutex::new(Some(root.display().to_string())),
            fail_scripts: false,
            registrations: Mutex::new(Vec::new()),
            fetches: Mutex::new(std::collections::HashMap::new()),
        }
    }
}

impl Host for SimHost {
    fn fetch(&self, url: &str) -> Result<Vec<u8>, String> {
        self.fetches.lock().unwrap().get(url).cloned().ok_or_else(|| format!("no such address: {url}"))
    }

    fn run_script(&self, script: &Path, args: &[String]) -> Result<(i32, String), String> {
        if self.fail_scripts {
            return Ok((1, "boom".to_string()));
        }
        let name = script.file_name().unwrap().to_string_lossy().into_owned();
        if name == "mink-path.ps1" {
            let dir = args[args.iter().position(|a| a == "-Directory").unwrap() + 1].clone();
            let mut path = self.user_path.lock().unwrap();
            let mut entries: Vec<String> = path.clone().unwrap_or_default().split(';').filter(|e| !e.is_empty()).map(str::to_string).collect();
            let same = |e: &String| e.trim_end_matches('\\').eq_ignore_ascii_case(dir.trim_end_matches('\\'));
            if args.contains(&"-Remove".to_string()) {
                entries.retain(|e| !same(e));
            } else if args.contains(&"-Front".to_string()) {
                entries.retain(|e| !same(e));
                entries.insert(0, dir);
            } else if args.contains(&"-Add".to_string()) && !entries.iter().any(same) {
                entries.push(dir);
            }
            *path = Some(entries.join(";"));
        } else if name == "register-mink-filetype.ps1" && args.contains(&"-Uninstall".to_string()) {
            *self.owner.lock().unwrap() = None;
            *self.icon.lock().unwrap() = None;
        } else if name == "register-mink-filetype.ps1" {
            self.registrations.lock().unwrap().push(args.to_vec());
            let exe = Path::new(&args[1]);
            let kit = exe.parent().unwrap().parent().unwrap().join("windows");
            *self.owner.lock().unwrap() = Some("MINK.SourceFile".to_string());
            *self.icon.lock().unwrap() = Some(kit.join("mink-app.ico").display().to_string());
        }
        Ok((0, String::new()))
    }
    fn write_uninstall_entry(&self, entry: &UninstallEntry) -> Result<(), String> {
        *self.location.lock().unwrap() = Some(entry.root.display().to_string());
        Ok(())
    }
    fn remove_uninstall_entry(&self) -> Result<(), String> {
        *self.location.lock().unwrap() = None;
        Ok(())
    }
    fn is_elevated(&self) -> bool {
        false
    }
    fn user_path(&self) -> Result<Option<String>, String> {
        Ok(self.user_path.lock().unwrap().clone())
    }
    fn machine_path(&self) -> Result<Option<String>, String> {
        Ok(self.machine_path.clone())
    }
    fn file_type_owner(&self) -> Result<Option<String>, String> {
        Ok(self.owner.lock().unwrap().clone())
    }
    fn file_type_icon(&self) -> Result<Option<String>, String> {
        Ok(self.icon.lock().unwrap().clone())
    }
    fn uninstall_location(&self) -> Result<Option<String>, String> {
        Ok(self.location.lock().unwrap().clone())
    }
    fn free_bytes(&self, _dir: &Path) -> Result<u64, String> {
        Ok(5_000_000_000)
    }
    fn run_version(&self, exe: &Path) -> Result<String, String> {
        if exe.is_file() { Ok("mink 1.0.5".to_string()) } else { Err("missing".to_string()) }
    }
}

fn installed_sim(label: &str) -> (PathBuf, PathBuf, PathBuf, SimHost) {
    let work = scratch(label);
    let payload = make_payload(&work, "1.0.5");
    let root = work.join("MINK");
    flow::perform_install(&payload, &request(&root, Choices::defaults()), &FakeHost::default(), &mut Quiet).unwrap();
    let host = SimHost::healthy(&root);
    (work, root, payload, host)
}

fn fix_of(layout: &Layout, host: &dyn Host, id: &str) -> (Check, doctor::Fix) {
    let c = doctor::run(layout, host).into_iter().find(|c| c.id == id).unwrap();
    let f = c.fix.clone().unwrap_or_else(|| panic!("check {id} offers no fix: {}", c.detail));
    (c, f)
}

#[test]
fn every_safe_fix_repairs_its_own_check() {
    let (work, root, payload, host) = installed_sim("fix_all");
    let layout = Layout::new(&root);
    assert_eq!(doctor::worst(&doctor::run(&layout, &host)), State::Ok);

    // Record.
    fs::remove_file(layout.record_path()).unwrap();
    let (c, f) = fix_of(&layout, &host, "files.record");
    let r = fixes::apply(&layout, &host, c.id, &f, Some(&payload)).unwrap();
    assert_eq!(r.after, State::Ok, "{}", r.message);
    assert_eq!(Record::read(&layout.record_path()).unwrap().default, "1.0.5");

    // Default version.
    fs::write(layout.default_path(), "9.9.9\n").unwrap();
    let (c, f) = fix_of(&layout, &host, "files.default");
    assert_eq!(fixes::apply(&layout, &host, c.id, &f, None).unwrap().after, State::Ok);
    assert_eq!(fs::read_to_string(layout.default_path()).unwrap().trim(), "1.0.5");

    // Launcher.
    fs::write(layout.shim(), "garbage").unwrap();
    let (c, f) = fix_of(&layout, &host, "files.launcher");
    assert_eq!(fixes::apply(&layout, &host, c.id, &f, None).unwrap().after, State::Ok);
    assert_eq!(fs::read(layout.shim()).unwrap(), b"MZ fake mink.exe 1.0.5");
    assert!(!layout.bin_dir().join("mink.exe.new").exists() && !layout.bin_dir().join("mink.exe.old").exists());

    // PATH.
    *host.user_path.lock().unwrap() = Some("C:\\Tools".to_string());
    let (c, f) = fix_of(&layout, &host, "windows.path");
    assert_eq!(f.risk, Risk::Careful);
    assert_eq!(fixes::apply(&layout, &host, c.id, &f, None).unwrap().after, State::Ok);
    assert!(host.user_path.lock().unwrap().clone().unwrap().contains(&layout.bin_dir().display().to_string()));

    // File type.
    *host.owner.lock().unwrap() = None;
    let (c, f) = fix_of(&layout, &host, "windows.file_type");
    assert_eq!(fixes::apply(&layout, &host, c.id, &f, None).unwrap().after, State::Ok);

    // Apps & features entry.
    *host.location.lock().unwrap() = None;
    let (c, f) = fix_of(&layout, &host, "windows.apps_entry");
    assert_eq!(fixes::apply(&layout, &host, c.id, &f, None).unwrap().after, State::Ok);

    assert_eq!(doctor::worst(&doctor::run(&layout, &host)), State::Ok);
    let _ = fs::remove_dir_all(work);
}

#[test]
fn restoring_files_from_the_payload_repairs_a_damaged_install() {
    let (work, root, payload, host) = installed_sim("fix_reinstall");
    let layout = Layout::new(&root);
    fs::write(layout.version_dir("1.0.5").join("stdlib").join("json.mink"), "tampered").unwrap();
    fs::remove_file(layout.version_dir("1.0.5").join("stdlib").join("math.mink")).unwrap();
    let (c, f) = fix_of(&layout, &host, "files.versions");
    let without = fixes::apply(&layout, &host, c.id, &f, None);
    assert!(without.unwrap_err().contains("needs the setup files"));
    let r = fixes::apply(&layout, &host, c.id, &f, Some(&payload)).unwrap();
    assert_eq!(r.after, State::Ok, "{}", r.message);
    assert_eq!(fs::read_to_string(layout.version_dir("1.0.5").join("stdlib").join("json.mink")).unwrap(), "fn json_x() {}");
    assert!(layout.version_dir("1.0.5").join("stdlib").join("math.mink").is_file());
    let _ = fs::remove_dir_all(work);
}

#[test]
fn moving_this_mink_first_puts_it_ahead_of_the_other_one() {
    let (work, root, _payload, host) = installed_sim("fix_front");
    let layout = Layout::new(&root);
    let other = work.join("old");
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join("mink.exe"), "MZ old").unwrap();
    *host.user_path.lock().unwrap() = Some(format!("{};{}", other.display(), layout.bin_dir().display()));
    let (c, f) = fix_of(&layout, &host, "windows.shadow");
    assert_eq!(f.id, FixId::MovePathFirst);
    let r = fixes::apply(&layout, &host, c.id, &f, None).unwrap();
    assert_eq!(r.after, State::Ok, "{}", r.message);
    let path = host.user_path.lock().unwrap().clone().unwrap();
    assert!(path.starts_with(&layout.bin_dir().display().to_string()), "{path}");
    assert!(path.contains(&other.display().to_string()), "the other entry is kept, only the order changes");
    assert!(other.join("mink.exe").is_file(), "reordering deletes nothing");
    let _ = fs::remove_dir_all(work);
}

#[test]
fn removing_another_copy_deletes_that_file_and_nothing_else() {
    let (work, root, _payload, host) = installed_sim("fix_remove");
    let layout = Layout::new(&root);
    let other = work.join("old");
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join("mink.exe"), "MZ old").unwrap();
    fs::write(other.join("notes.txt"), "keep me").unwrap();
    *host.user_path.lock().unwrap() = Some(format!("{};{}", other.display(), layout.bin_dir().display()));
    let (c, f) = fix_of(&layout, &host, "windows.shadow_copy");
    assert_eq!(f.risk, Risk::Risky);
    let r = fixes::apply(&layout, &host, c.id, &f, None).unwrap();
    assert!(!other.join("mink.exe").exists());
    assert!(other.join("notes.txt").is_file(), "only mink.exe goes");
    assert_eq!(r.after, State::Ok);
    let c = doctor::run(&layout, &host);
    assert_eq!(c.iter().find(|c| c.id == "windows.shadow").unwrap().state, State::Ok);
    let _ = fs::remove_dir_all(work);
}

#[test]
fn removing_a_file_is_refused_unless_it_is_a_mink_exe_on_the_path_outside_the_install() {
    let (work, root, _payload, host) = installed_sim("fix_refuse");
    let layout = Layout::new(&root);
    let other = work.join("old");
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join("mink.exe"), "MZ").unwrap();
    fs::write(other.join("data.txt"), "x").unwrap();
    let remove = |p: PathBuf| fixes::apply(&layout, &host, "windows.shadow_copy", &doctor::Fix { id: FixId::RemoveOtherCopy(p), risk: Risk::Risky, label: String::new() }, None);
    // Not named mink.exe.
    assert!(remove(other.join("data.txt")).unwrap_err().contains("only a file named mink.exe"));
    assert!(other.join("data.txt").is_file());
    // Inside this install.
    assert!(remove(layout.shim()).unwrap_err().contains("part of this install"));
    assert!(layout.shim().is_file());
    // A folder that is not on the PATH.
    assert!(remove(other.join("mink.exe")).unwrap_err().contains("not on your PATH"));
    assert!(other.join("mink.exe").is_file());
    let _ = fs::remove_dir_all(work);
}

#[test]
fn a_fix_that_fails_reports_why_and_leaves_things_as_they_were() {
    let (work, root, _payload, mut host) = installed_sim("fix_fail");
    let layout = Layout::new(&root);
    *host.user_path.lock().unwrap() = Some("C:\\Tools".to_string());
    host.fail_scripts = true;
    let (c, f) = fix_of(&layout, &host, "windows.path");
    let err = fixes::apply(&layout, &host, c.id, &f, None).unwrap_err();
    assert!(err.contains("boom"), "{err}");
    assert_eq!(host.user_path.lock().unwrap().clone().unwrap(), "C:\\Tools");

    // A launcher fix with no default version to copy from fails without touching the launcher.
    fs::write(layout.shim(), "keep").unwrap();
    fs::remove_dir_all(layout.version_dir("1.0.5")).unwrap();
    let fix = doctor::Fix { id: FixId::RestoreLauncher, risk: Risk::Safe, label: String::new() };
    assert!(fixes::apply(&layout, &host, "files.launcher", &fix, None).is_err());
    assert_eq!(fs::read(layout.shim()).unwrap(), b"keep");
    let _ = fs::remove_dir_all(work);
}

fn start_server_with(host: Arc<dyn Host + Send + Sync>, payload: Option<PathBuf>, root: PathBuf) -> Running {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let token = server::make_token();
    let existing = Record::read(&Layout::new(&root).record_path()).map(|r| (root.clone(), r));
    let config = server::Config {
        token: token.clone(),
        version: "1.0.5".to_string(),
        task: server::Task::Install,
        payload,
        payload_size: 1,
        default_root: root.clone(),
        existing,
        uninstall_root: Some(root),
        editors: Vec::new(),
        on_path: false,
        allow_elevated: false,
        idle_limit: Duration::from_millis(20_000),
        identity: support::Identity::default(),
    };
    let handle = std::thread::spawn(move || server::serve(config, host, listener));
    Running { port, token, handle }
}

#[test]
fn the_doctor_api_reports_fixes_one_check_and_one_risk_group() {
    let (work, root, payload, host) = installed_sim("api_doctor");
    let layout = Layout::new(&root);
    let host = Arc::new(host);
    let running = start_server_with(host.clone(), Some(payload), root.clone());
    let p = running.port;
    assert_eq!(http(p, "GET", "/api/doctor", &[], "").status, 403, "the doctor needs the token too");

    let report = json::parse(&http(p, "GET", "/api/doctor", &api(&running), "").body).unwrap();
    assert_eq!(report.get("worst").and_then(|v| v.as_str()), Some("OK"));
    assert_eq!(report.get("canRestore").and_then(|v| v.as_bool()), Some(true));

    // Break the launcher and the default version, then fix one by index.
    fs::write(layout.shim(), "garbage").unwrap();
    let report = json::parse(&http(p, "GET", "/api/doctor", &api(&running), "").body).unwrap();
    let Some(Value::List(rows)) = report.get("checks") else { panic!("no checks") };
    let row = rows.iter().find(|r| r.get("id").and_then(|v| v.as_str()) == Some("files.launcher")).unwrap();
    assert_eq!(row.get("state").and_then(|v| v.as_str()), Some("Warning"));
    assert_eq!(row.get("group").and_then(|v| v.as_str()), Some("Files"));
    let fix = row.get("fix").unwrap();
    assert_eq!(fix.get("risk").and_then(|v| v.as_str()), Some("Safe"));
    let Some(Value::Number(index)) = row.get("index") else { panic!("no index") };
    let body = format!("{{\"index\":{index},\"id\":\"files.launcher\"}}");
    let fixed = http(p, "POST", "/api/fix", &api(&running), &body);
    assert_eq!(fixed.status, 200, "{}", fixed.body);
    assert_eq!(json::parse(&fixed.body).unwrap().get("after").and_then(|v| v.as_str()), Some("OK"));
    assert_eq!(fs::read(layout.shim()).unwrap(), b"MZ fake mink.exe 1.0.5");

    // A stale index with the wrong id is refused and nothing changes.
    fs::write(layout.shim(), "garbage again").unwrap();
    let stale = http(p, "POST", "/api/fix", &api(&running), "{\"index\":0,\"id\":\"files.launcher\"}");
    assert_eq!(stale.status, 400);
    assert_eq!(fs::read(layout.shim()).unwrap(), b"garbage again");

    // Fix all in the Safe group repairs the launcher and the Apps entry together.
    *host.location.lock().unwrap() = None;
    let group = http(p, "POST", "/api/fixgroup", &api(&running), "{\"risk\":\"Safe\"}");
    assert_eq!(group.status, 200, "{}", group.body);
    let results = json::parse(&group.body).unwrap();
    let Some(Value::List(done)) = results.get("results") else { panic!("no results") };
    assert!(done.len() >= 2, "{}", group.body);
    assert!(done.iter().all(|r| r.get("after").and_then(|v| v.as_str()) == Some("OK")), "{}", group.body);
    let report = json::parse(&http(p, "GET", "/api/doctor", &api(&running), "").body).unwrap();
    assert_eq!(report.get("worst").and_then(|v| v.as_str()), Some("OK"));

    assert_eq!(http(p, "POST", "/api/fixgroup", &api(&running), "{\"risk\":\"Everything\"}").status, 400);
    http(p, "POST", "/api/finish", &api(&running), "{}");
    running.handle.join().unwrap();
    let _ = fs::remove_dir_all(work);
}

/// Not a test: serves the Doctor page on port 47690 for a look in a browser, against a throwaway install with a
/// few things broken. Run it with `cargo test doctor_preview -- --ignored --nocapture` and open
/// http://127.0.0.1:47690/?t=preview. It never touches a real install.
#[test]
#[ignore]
fn doctor_preview() {
    let (work, root, payload, host) = installed_sim("preview");
    let layout = Layout::new(&root);
    fs::write(layout.shim(), "garbage").unwrap();
    fs::write(layout.version_dir("1.0.5").join("stdlib").join("json.mink"), "tampered").unwrap();
    let other = work.join("old mink");
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join("mink.exe"), "MZ").unwrap();
    *host.user_path.lock().unwrap() = Some(format!("{};{}", other.display(), layout.bin_dir().display()));
    *host.location.lock().unwrap() = None;
    let listener = TcpListener::bind(("127.0.0.1", 47690)).unwrap();
    let existing = Record::read(&layout.record_path()).map(|r| (root.clone(), r));
    let config = server::Config {
        token: "preview".to_string(),
        version: "1.0.5".to_string(),
        task: server::Task::Install,
        payload: Some(payload),
        payload_size: 4_000_000,
        default_root: root.clone(),
        existing,
        uninstall_root: Some(root),
        editors: Vec::new(),
        on_path: true,
        allow_elevated: false,
        idle_limit: Duration::from_secs(900),
        identity: support::Identity::default(),
    };
    server::serve(config, Arc::new(host), listener);
    let _ = fs::remove_dir_all(work);
}

#[test]
fn changing_options_rewires_windows_and_the_record_without_reinstalling() {
    let (work, root, _payload, host) = installed_sim("change");
    let layout = Layout::new(&root);
    let versions_before = fs::read(layout.version_dir("1.0.5").join("bin").join("mink.exe")).unwrap();

    // Turn the right-click entries and the PATH off, keep the file type.
    let mut choices = Record::read(&layout.record_path()).unwrap().choices;
    choices.context_menu = false;
    choices.add_to_path = false;
    let done = fixes::change_choices(&layout, &host, &choices).unwrap();
    assert!(done.iter().any(|d| d.contains("Removed MINK from your PATH")), "{done:?}");
    assert!(!host.user_path.lock().unwrap().clone().unwrap().contains(&layout.bin_dir().display().to_string()));
    let last = host.registrations.lock().unwrap().last().cloned().unwrap();
    assert!(last.contains(&"-NoContextMenu".to_string()), "the file type was registered again without the menu: {last:?}");
    let record = Record::read(&layout.record_path()).unwrap();
    assert!(!record.choices.context_menu && !record.choices.add_to_path && !record.path_added);
    assert!(record.choices.file_type);

    // Turn the file type off: the registration goes.
    choices.file_type = false;
    choices.new_menu = false;
    choices.preview = false;
    choices.default_apps = false;
    let done = fixes::change_choices(&layout, &host, &choices).unwrap();
    assert!(done.iter().any(|d| d.contains("Removed the .mink file type")), "{done:?}");
    assert_eq!(host.owner.lock().unwrap().clone(), None);

    // And back on, with the PATH.
    choices = Choices::defaults();
    let done = fixes::change_choices(&layout, &host, &choices).unwrap();
    assert!(done.iter().any(|d| d.contains("Registered")) && done.iter().any(|d| d.contains("Added MINK to your PATH")), "{done:?}");
    assert_eq!(host.owner.lock().unwrap().clone().as_deref(), Some("MINK.SourceFile"));
    assert!(Record::read(&layout.record_path()).unwrap().path_added);

    // Nothing to change says so, and the program files were never touched.
    let done = fixes::change_choices(&layout, &host, &choices).unwrap();
    assert_eq!(done, vec!["Nothing needed to change.".to_string()]);
    assert_eq!(fs::read(layout.version_dir("1.0.5").join("bin").join("mink.exe")).unwrap(), versions_before);
    assert_eq!(doctor::worst(&doctor::run(&layout, &host)), State::Ok);
    let _ = fs::remove_dir_all(work);
}

#[test]
fn changing_options_fails_clearly_when_the_install_cannot_be_changed() {
    let (work, root, _payload, mut host) = installed_sim("change_fail");
    let layout = Layout::new(&root);
    let mut choices = Choices::defaults();
    choices.file_type = false;
    choices.context_menu = false;
    choices.new_menu = false;
    choices.preview = false;
    choices.default_apps = false;
    host.fail_scripts = true;
    let err = fixes::change_choices(&layout, &host, &choices).unwrap_err();
    assert!(err.contains("boom"), "{err}");
    assert!(Record::read(&layout.record_path()).unwrap().choices.file_type, "the record still says what is really set up");

    host.fail_scripts = false;
    fs::remove_file(layout.kit_dir().join("register-mink-filetype.ps1")).unwrap();
    assert!(fixes::change_choices(&layout, &host, &choices).unwrap_err().contains("repair the install first"));
    fs::remove_file(layout.record_path()).unwrap();
    assert!(fixes::change_choices(&layout, &host, &choices).unwrap_err().contains("run the Doctor"));
    let _ = fs::remove_dir_all(work);
}

#[test]
fn the_change_api_only_changes_the_install_it_was_opened_for() {
    let (work, root, payload, host) = installed_sim("api_change");
    let layout = Layout::new(&root);
    let host = Arc::new(host);
    let running = start_server_with(host.clone(), Some(payload), root.clone());
    let p = running.port;
    let state = json::parse(&http(p, "GET", "/api/state", &api(&running), "").body).unwrap();
    let choices = state.get("existing").and_then(|e| e.get("choices")).unwrap();
    assert_eq!(choices.get("addToPath").and_then(|v| v.as_bool()), Some(true));

    let dir = root.display().to_string().replace('\\', "\\\\");
    let off = format!("{{\"dir\":\"{dir}\",\"fileType\":true,\"contextMenu\":true,\"newMenu\":true,\"preview\":true,\"defaultApps\":true,\"addToPath\":false}}");
    let reply = http(p, "POST", "/api/change", &api(&running), &off);
    assert_eq!(reply.status, 200, "{}", reply.body);
    assert!(!Record::read(&layout.record_path()).unwrap().choices.add_to_path);

    let elsewhere = off.replace("MINK", "ELSEWHERE");
    assert_eq!(http(p, "POST", "/api/change", &api(&running), &elsewhere).status, 400);
    assert_eq!(http(p, "POST", "/api/change", &[], &off).status, 403);
    http(p, "POST", "/api/finish", &api(&running), "{}");
    running.handle.join().unwrap();
    let _ = fs::remove_dir_all(work);
}

#[test]
fn the_removal_report_matches_what_is_really_left_on_disk() {
    let work = scratch("report");
    let payload = make_payload(&work, "1.0.5");
    let root = work.join("MINK");
    let host = FakeHost::default();
    flow::perform_install(&payload, &request(&root, Choices::defaults()), &host, &mut Quiet).unwrap();
    fs::write(root.join("my-notes.txt"), "mine").unwrap();
    let layout = Layout::new(&root);
    let versions_before = engine::list_versions(&layout);
    assert_eq!(versions_before, vec!["1.0.5".to_string()]);

    let report = flow::perform_uninstall_report(&root, &host, &mut Quiet).unwrap();
    assert!(report.deleted.iter().any(|d| d.starts_with("MINK 1.0.5: 5 files")), "{:?}", report.deleted);
    assert!(report.deleted.iter().any(|d| d.contains("launcher")));
    assert!(report.deleted.iter().any(|d| d.contains(".mink file type")));
    assert!(report.deleted.iter().any(|d| d.contains("PATH")), "Setup added the PATH entry, so it is reported as removed");
    assert!(report.deleted.iter().any(|d| d.contains("Apps & features")));
    assert!(report.kept.iter().any(|k| k.contains("my-notes.txt")), "{:?}", report.kept);

    // Everything the report calls deleted is really gone, and what it calls kept is really there.
    assert!(!layout.versions_dir().exists() && !layout.kit_dir().exists() && !layout.shim().exists() && !layout.record_path().exists());
    assert!(root.join("my-notes.txt").is_file());
    let left: Vec<_> = fs::read_dir(&root).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(left, vec!["my-notes.txt".to_string()]);
    let _ = fs::remove_dir_all(work);
}

#[test]
fn a_path_entry_setup_did_not_add_is_reported_as_kept() {
    let work = scratch("report_path");
    let payload = make_payload(&work, "1.0.5");
    let root = work.join("MINK");
    let host = FakeHost { script_text: "is already on your PATH".to_string(), ..FakeHost::default() };
    flow::perform_install(&payload, &request(&root, Choices::defaults()), &host, &mut Quiet).unwrap();
    let report = flow::perform_uninstall_report(&root, &host, &mut Quiet).unwrap();
    assert!(report.kept.iter().any(|k| k.starts_with("Your PATH")), "{:?}", report.kept);
    assert!(!report.deleted.iter().any(|d| d.contains("PATH")));
    let _ = fs::remove_dir_all(work);
}

#[test]
fn the_removal_report_reaches_the_window() {
    let (work, root, payload, host) = installed_sim("api_report");
    let running = start_server_with(Arc::new(host), Some(payload), root.clone());
    let p = running.port;
    assert_eq!(http(p, "POST", "/api/uninstall", &api(&running), "{}").status, 200);
    let mut summary = None;
    for _ in 0..100 {
        let progress = json::parse(&http(p, "GET", "/api/progress", &api(&running), "").body).unwrap();
        if progress.get("state").and_then(|v| v.as_str()) == Some("done") {
            summary = progress.get("summary").cloned();
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let summary = summary.expect("the removal finished with a report");
    let Some(Value::List(deleted)) = summary.get("deleted") else { panic!("no deleted list") };
    let Some(Value::List(kept)) = summary.get("kept") else { panic!("no kept list") };
    assert!(deleted.len() >= 4 && !kept.is_empty());
    assert!(!root.exists() || fs::read_dir(&root).unwrap().next().is_none());
    http(p, "POST", "/api/finish", &api(&running), "{}");
    running.handle.join().unwrap();
    let _ = fs::remove_dir_all(work);
}

// ------------------------------------------------------------------- support

use super::support::{self, Identity};

fn ana() -> Identity {
    Identity {
        profile: "C:\\Users\\Ana María".to_string(),
        user: "Ana María".to_string(),
        computer: "DESKTOP-4F2K".to_string(),
    }
}

#[test]
fn the_report_leaves_out_the_user_name_the_computer_and_the_profile_folder() {
    let who = ana();
    let text = "Folder C:\\Users\\Ana María\\AppData\\Local\\Programs\\MINK ok; also c:\\users\\ana maría\\x and C:/Users/Ana María/y and C:\\\\Users\\\\Ana María\\\\z. \
                Owner Ana María on DESKTOP-4F2K, log by desktop-4f2k.";
    let out = support::redact(text, &who);
    assert!(!out.to_lowercase().contains("ana"), "{out}");
    assert!(!out.to_lowercase().contains("desktop-4f2k"), "{out}");
    assert!(out.contains("%USERPROFILE%\\AppData\\Local\\Programs\\MINK"), "{out}");
    assert!(out.contains("%USERPROFILE%\\x") && out.contains("%USERPROFILE%/y"), "{out}");
}

#[test]
fn redaction_does_not_mangle_words_that_only_contain_the_name() {
    let who = Identity { profile: String::new(), user: "Admin".to_string(), computer: String::new() };
    let out = support::redact("Administrator ran it; folder Admin\\x; badmin stays", &who);
    assert_eq!(out, "Administrator ran it; folder <user>\\x; badmin stays");
    let none = support::redact("nothing to hide", &Identity::default());
    assert_eq!(none, "nothing to hide");
}

#[test]
fn the_support_api_gives_a_readable_redacted_report_and_the_email() {
    let (work, root, payload, host) = installed_sim("api_support");
    let who = Identity {
        profile: work.display().to_string(),
        user: "tester".to_string(),
        computer: "PC-77".to_string(),
    };
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let token = server::make_token();
    let existing = Record::read(&Layout::new(&root).record_path()).map(|r| (root.clone(), r));
    let config = server::Config {
        token: token.clone(),
        version: "1.0.5".to_string(),
        task: server::Task::Install,
        payload: Some(payload),
        payload_size: 1,
        default_root: root.clone(),
        existing,
        uninstall_root: Some(root.clone()),
        editors: Vec::new(),
        on_path: false,
        allow_elevated: false,
        idle_limit: Duration::from_millis(20_000),
        identity: who,
    };
    let handle = std::thread::spawn(move || server::serve(config, Arc::new(host), listener));
    let running = Running { port, token, handle };
    assert_eq!(http(port, "GET", "/api/support", &[], "").status, 403);
    let reply = http(port, "GET", "/api/support", &api(&running), "");
    assert_eq!(reply.status, 200);
    let value = json::parse(&reply.body).unwrap();
    let report = value.get("report").and_then(|v| v.as_str()).unwrap().to_string();
    assert!(report.starts_with("MINK Setup 1.0.5 (install)"), "{report}");
    assert!(report.contains("Doctor:") && report.contains("[OK] Launcher"), "{report}");
    assert!(report.contains("%USERPROFILE%"), "the install folder is under the profile and is hidden: {report}");
    assert!(!report.contains(&work.display().to_string()), "{report}");
    assert_eq!(value.get("email").and_then(|v| v.as_str()), Some("atharva.patil.cg@gmail.com"));
    http(port, "POST", "/api/finish", &api(&running), "{}");
    running.handle.join().unwrap();
    let _ = fs::remove_dir_all(work);
}

// ---------------------------------------------------------- silent maintenance

fn maint_args(root: &Path) -> InstallerArgs {
    InstallerArgs { root: Some(root.to_path_buf()), ..InstallerArgs::default() }
}

#[test]
fn the_command_line_takes_doctor_fix_and_change() {
    let parsed = parse_args(&["--doctor".to_string(), "--fix".to_string(), "Safe".to_string(), "--fix".to_string(), "careful".to_string()]).unwrap();
    assert!(parsed.doctor);
    assert_eq!(parsed.fix, vec!["safe".to_string(), "careful".to_string()]);
    assert!(parse_args(&["--change".to_string(), "--no-path".to_string()]).unwrap().change);
    assert!(parse_args(&["--fix".to_string(), "everything".to_string()]).unwrap_err().contains("safe, careful or risky"));
    assert!(parse_args(&["--fix".to_string()]).is_err());
    assert!(USAGE.contains("--doctor") && USAGE.contains("--fix <group>") && USAGE.contains("--change"));
}

#[test]
fn silent_doctor_exit_codes_say_what_is_left() {
    let (work, root, payload, host) = installed_sim("cli_doctor");
    let layout = Layout::new(&root);
    let host: Arc<SimHost> = Arc::new(host);
    let mut args = maint_args(&root);
    args.doctor = true;
    assert_eq!(run(&args, host.clone()), 0, "a healthy install exits 0");

    fs::write(layout.shim(), "garbage").unwrap();
    assert_eq!(run(&args, host.clone()), 9, "a warning exits 9");
    fs::remove_dir_all(layout.version_dir("1.0.5")).unwrap();
    assert_eq!(run(&args, host.clone()), 10, "a problem exits 10");

    // --fix safe with the payload repairs it all and exits 0.
    args.fix = vec!["safe".to_string()];
    args.payload = Some(payload);
    assert_eq!(run(&args, host.clone()), 0);
    assert_eq!(fs::read(layout.shim()).unwrap(), b"MZ fake mink.exe 1.0.5");
    assert!(layout.version_dir("1.0.5").join("stdlib").join("json.mink").is_file());
    let _ = fs::remove_dir_all(work);
}

#[test]
fn silent_fix_without_the_setup_files_cannot_restore_and_says_so() {
    let (work, root, _payload, host) = installed_sim("cli_nopayload");
    let layout = Layout::new(&root);
    fs::remove_dir_all(layout.version_dir("1.0.5")).unwrap();
    let mut args = maint_args(&root);
    args.fix = vec!["safe".to_string()];
    // current_exe is the test program, which has no payload manifest beside it.
    assert_eq!(run(&args, Arc::new(host)), 10);
    let _ = fs::remove_dir_all(work);
}

#[test]
fn silent_change_uses_the_no_options_and_reports_failure_with_one() {
    let (work, root, _payload, host) = installed_sim("cli_change");
    let layout = Layout::new(&root);
    let host = Arc::new(host);
    let mut args = maint_args(&root);
    args.change = true;
    args.no_path = true;
    assert_eq!(run(&args, host.clone()), 0);
    assert!(!Record::read(&layout.record_path()).unwrap().choices.add_to_path);
    assert!(!host.user_path.lock().unwrap().clone().unwrap().contains(&layout.bin_dir().display().to_string()));
    fs::remove_file(layout.record_path()).unwrap();
    assert_eq!(run(&args, host), 1);
    let _ = fs::remove_dir_all(work);
}

/// Every sentence the window shows goes through `t('...')` or `tk('...')` in the script.
fn window_sentences() -> Vec<String> {
    let js = server::APP_JS;
    let mut found: Vec<String> = Vec::new();
    let bytes: Vec<char> = js.chars().collect();
    let mut i = 0;
    while i < bytes.len() {
        let call = if bytes[i..].starts_with(&['t', 'k', '(', '\'']) {
            4
        } else if bytes[i..].starts_with(&['t', '(', '\'']) {
            3
        } else {
            0
        };
        let before_ok = i == 0 || !(bytes[i - 1].is_alphanumeric() || bytes[i - 1] == '_');
        if call > 0 && before_ok {
            let mut j = i + call;
            let mut text = String::new();
            while j < bytes.len() && bytes[j] != '\'' {
                if bytes[j] == '\\' {
                    j += 1;
                }
                text.push(bytes[j]);
                j += 1;
            }
            if !found.contains(&text) {
                found.push(text);
            }
            i = j;
        }
        i += 1;
    }
    found
}

#[test]
fn every_language_file_has_every_sentence_and_the_same_placeholders() {
    let sentences = window_sentences();
    assert!(sentences.len() > 150, "the script should list its sentences, found {}", sentences.len());
    assert_eq!(server::LANGS.len(), 7, "seven languages besides English");
    for (code, file) in server::LANGS {
        let catalog = json::parse_object(file).unwrap_or_else(|| panic!("{code}.json is not valid"));
        for sentence in &sentences {
            let Some(translated) = catalog.get(sentence.as_str()).and_then(Value::as_str) else {
                panic!("{code}.json has no entry for: {sentence}");
            };
            assert!(!translated.trim().is_empty(), "{code}: empty entry for {sentence}");
            for slot in ["{0}", "{1}", "{2}"] {
                assert_eq!(sentence.contains(slot), translated.contains(slot), "{code}: {slot} differs for: {sentence}");
            }
        }
    }
}

#[test]
fn the_window_serves_each_language_file_and_refuses_others() {
    let work = scratch("lang");
    let running = start_server(server::Task::Install, None, work.join("MINK"), 20_000);
    let p = running.port;
    for (code, _) in server::LANGS {
        let response = http(p, "GET", &format!("/lang/{code}.json"), &[], "");
        assert_eq!(response.status, 200, "{code}");
        assert!(response.body.contains("Welcome") || response.body.len() > 1000, "{code}");
    }
    assert_eq!(http(p, "GET", "/lang/xx.json", &[], "").status, 404);
    assert_eq!(http(p, "GET", "/lang/..%2f..%2fCargo.toml", &[], "").status, 404);
    http(p, "POST", "/api/finish", &api(&running), "{}");
    let _ = running.handle.join();
    let _ = fs::remove_dir_all(work);
}

#[test]
fn the_versions_page_lists_switches_and_removes_only_what_is_safe() {
    let (work, root, payload, host) = installed_sim("api_versions");
    let layout = Layout::new(&root);
    let host = Arc::new(host);
    let running = start_server_with(host.clone(), Some(payload), root.clone());
    let p = running.port;
    let get = |path: &str| http(p, "GET", path, &api(&running), "");
    let post = |path: &str, body: &str| http(p, "POST", path, &api(&running), body);

    let first = json::parse(&get("/api/versions").body).unwrap();
    let Some(Value::List(list)) = first.get("versions") else { panic!("no list") };
    assert_eq!(list.len(), 1);
    assert_eq!(first.get("canRemove").and_then(|v| v.as_bool()), Some(false), "the only version cannot be removed");
    assert_eq!(post("/api/removeversion", "{\"version\":\"1.0.5\"}").status, 400);

    // A second version appears next to it.
    let other = layout.version_dir("1.0.4");
    fs::create_dir_all(other.join("bin")).unwrap();
    fs::write(other.join("bin").join("mink.exe"), "stub").unwrap();
    let two = json::parse(&get("/api/versions").body).unwrap();
    let Some(Value::List(list)) = two.get("versions") else { panic!("no list") };
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].get("version").and_then(Value::as_str), Some("1.0.5"), "newest first");
    assert_eq!(list[0].get("default").and_then(|v| v.as_bool()), Some(true));

    // The default cannot be removed; names that are not versions are refused; nothing is touched.
    assert_eq!(post("/api/removeversion", "{\"version\":\"1.0.5\"}").status, 400);
    for bad in ["..", "..\\x", "1.0", "1.0.9", ""] {
        let reply = post("/api/removeversion", &format!("{{\"version\":\"{bad}\"}}"));
        assert_eq!(reply.status, 400, "{bad}");
    }
    assert!(layout.version_dir("1.0.5").join("bin").join("mink.exe").is_file());

    // Switch, then the old default can go.
    assert_eq!(post("/api/useversion", "{\"version\":\"1.0.4\"}").status, 200);
    assert_eq!(engine::default_version(&layout).as_deref(), Some("1.0.4"));
    assert_eq!(post("/api/useversion", "{\"version\":\"9.9.9\"}").status, 400);
    let removed = post("/api/removeversion", "{\"version\":\"1.0.5\"}");
    assert_eq!(removed.status, 200, "{}", removed.body);
    assert!(!layout.version_dir("1.0.5").exists());
    assert!(layout.version_dir("1.0.4").exists());

    assert_eq!(http(p, "POST", "/api/useversion", &[], "{\"version\":\"1.0.4\"}").status, 403, "the token is needed");
    http(p, "POST", "/api/finish", &api(&running), "{}");
    running.handle.join().unwrap();
    let _ = fs::remove_dir_all(work);
}

#[test]
fn the_update_check_downloads_only_a_file_whose_hash_matches() {
    let (work, root, payload, host) = installed_sim("api_update");
    let setup = b"pretend setup file".to_vec();
    let hash = crate::package::sha256::hex_digest(&setup);
    let base = "https://github.com/p4inz-code/mink/releases/download/v9.0.0/";
    let feed = format!(
        "{{\"tag_name\":\"v9.0.0\",\"html_url\":\"https://github.com/p4inz-code/mink/releases/tag/v9.0.0\",\"assets\":[         {{\"name\":\"mink-Setup-9.0.0.exe\",\"browser_download_url\":\"{base}mink-Setup-9.0.0.exe\"}},         {{\"name\":\"mink-Setup-9.0.0.exe.sha256\",\"browser_download_url\":\"{base}mink-Setup-9.0.0.exe.sha256\"}}]}}"
    );
    {
        let mut map = host.fetches.lock().unwrap();
        map.insert(update::FEED.to_string(), feed.into_bytes());
        map.insert(format!("{base}mink-Setup-9.0.0.exe"), setup.clone());
        map.insert(format!("{base}mink-Setup-9.0.0.exe.sha256"), format!("{hash}  mink-Setup-9.0.0.exe
").into_bytes());
    }
    let host = Arc::new(host);
    let running = start_server_with(host.clone(), Some(payload), root.clone());
    let p = running.port;
    let info = json::parse(&http(p, "GET", "/api/update", &api(&running), "").body).unwrap();
    assert_eq!(info.get("latest").and_then(Value::as_str), Some("9.0.0"));
    assert_eq!(info.get("newer").and_then(|v| v.as_bool()), Some(true));
    assert_eq!(info.get("canDownload").and_then(|v| v.as_bool()), Some(true));
    assert_eq!(http(p, "GET", "/api/update", &[], "").status, 403, "the token is needed");

    let good = http(p, "POST", "/api/downloadupdate", &api(&running), "{}");
    assert_eq!(good.status, 200, "{}", good.body);
    let path = json::parse(&good.body).unwrap().get("path").and_then(Value::as_str).unwrap().to_string();
    assert_eq!(fs::read(&path).unwrap(), setup, "the checked file was kept");
    let _ = fs::remove_file(&path);

    // A file that does not match its hash is refused and nothing is saved.
    host.fetches.lock().unwrap().insert(format!("{base}mink-Setup-9.0.0.exe"), b"tampered".to_vec());
    let bad = http(p, "POST", "/api/downloadupdate", &api(&running), "{}");
    assert_eq!(bad.status, 502);
    assert!(bad.body.contains("does not match its SHA-256"), "{}", bad.body);
    assert!(!std::path::Path::new(&path).exists());

    // A feed that cannot be reached is reported, not hidden.
    host.fetches.lock().unwrap().remove(update::FEED);
    assert_eq!(http(p, "GET", "/api/update", &api(&running), "").status, 502);
    http(p, "POST", "/api/finish", &api(&running), "{}");
    running.handle.join().unwrap();
    let _ = fs::remove_dir_all(work);
}
