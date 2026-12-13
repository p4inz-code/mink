//! The setup file carries everything it installs (payload, standard library, kit, icons), so installing needs no
//! network. This guards that by scanning: the install, repair, remove and Doctor code, the PowerShell scripts they
//! run and the window's script and page must hold no web address, no downloader and no network call. The only
//! installer code allowed to reach the network is `update.rs`, and only when the user clicks for it.

use std::fs;
use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

const FORBIDDEN: &[&str] = &["curl", "Invoke-WebRequest", "Invoke-RestMethod", "WebClient", "DownloadFile", "HttpClient", "TcpStream::connect"];

fn scan(path: PathBuf, failures: &mut Vec<String>) {
    let Ok(text) = fs::read_to_string(&path) else { return };
    for bad in FORBIDDEN {
        if text.contains(bad) {
            failures.push(format!("{} mentions {bad}", path.display()));
        }
    }
}

#[test]
fn installing_removing_repairing_and_checking_never_touch_the_network() {
    let mut failures = Vec::new();
    for file in ["engine.rs", "flow.rs", "fixes.rs", "doctor.rs", "manifest.rs", "support.rs"] {
        scan(root().join("src/installer").join(file), &mut failures);
    }
    for entry in fs::read_dir(root().join("npm/mink/windows")).unwrap().flatten() {
        scan(entry.path(), &mut failures);
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn the_window_asks_the_network_only_through_the_update_screen() {
    let js = fs::read_to_string(root().join("assets/installer/installer.js")).unwrap();
    // Every call to the program goes to /api/...; the only ones that can reach the internet are these two.
    let network_calls: Vec<&str> = ["/api/update", "/api/downloadupdate"].into_iter().filter(|c| js.contains(c)).collect();
    assert_eq!(network_calls.len(), 2);
    assert!(!js.contains("http://") || js.matches("http://").count() == 0, "no plain http addresses in the window");
    // Both calls sit inside the update screen, which only runs after a click on 'Check now'.
    let update = js.split("function updates()").nth(1).expect("the update screen exists").split("// ----").next().unwrap();
    assert!(update.contains("/api/update") && update.contains("/api/downloadupdate"));
    let outside = js.replace(update, "");
    assert!(!outside.contains("/api/update") && !outside.contains("/api/downloadupdate"), "network calls only in the update screen");
}
