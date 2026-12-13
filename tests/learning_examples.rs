//! Every example meant to be read while learning is built and run by the suite, in a scratch folder, and must end
//! with exit code 0 (so no leak report and no failed `assert_*`). Examples that need arguments, open windows, touch
//! the clipboard or the registry, or end on purpose with a runtime error have their own tests.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

const LEARNING: &[&str] = &[
    "tour_basics",
    "async_tasks",
    "cli_args",
    "defer_move_multi",
    "defer_move_pipeline",
    "defer_move_resource",
    "defer_resource",
    "defer_scope_order",
    "env_report",
    "freq_count",
    "fs_util",
    "hash_and_compress",
    "html_page",
    "ini_config",
    "inventory_db",
    "json_config",
    "log_util",
    "proc_util",
    "struct_match_dispatch",
    "struct_match_geometry",
    "sysinfo",
    "system_report",
    "threaded_work",
    "time_zone",
];

#[test]
fn every_learning_example_builds_and_runs_clean() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let scratch = std::env::temp_dir().join(format!("mink_learning_{}", std::process::id()));
    let _ = fs::remove_dir_all(&scratch);
    let mut failures = Vec::new();
    for name in LEARNING {
        let folder = scratch.join(name);
        fs::create_dir_all(&folder).unwrap();
        fs::copy(root.join("examples").join(name).join("main.mink"), folder.join("main.mink")).unwrap();
        let built = Command::new(env!("CARGO_BIN_EXE_mink")).current_dir(&root).arg("build").arg(folder.join("main.mink")).output().unwrap();
        if !built.status.success() {
            failures.push(format!("{name}: does not build: {}", String::from_utf8_lossy(&built.stderr)));
            continue;
        }
        let ran = Command::new(folder.join("main.exe")).current_dir(&folder).output().unwrap();
        if ran.status.code() != Some(0) {
            failures.push(format!("{name}: exit {:?}: {}", ran.status.code(), String::from_utf8_lossy(&ran.stderr)));
        }
    }
    let _ = fs::remove_dir_all(&scratch);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn the_tour_prints_every_step() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let scratch = std::env::temp_dir().join(format!("mink_tour_{}", std::process::id()));
    fs::create_dir_all(&scratch).unwrap();
    fs::copy(root.join("examples/tour_basics/main.mink"), scratch.join("main.mink")).unwrap();
    let built = Command::new(env!("CARGO_BIN_EXE_mink")).current_dir(&root).arg("build").arg(scratch.join("main.mink")).output().unwrap();
    assert!(built.status.success());
    let out = Command::new(scratch.join("main.exe")).output().unwrap();
    let text: String = String::from_utf8_lossy(&out.stdout).lines().map(str::trim).collect::<Vec<_>>().join("");
    let _ = fs::remove_dir_all(&scratch);
    for expected in ["=1024", "=120", "=10", "4d494e4b", "TUlOSw==", "found 'readable'", "tour done"] {
        assert!(text.contains(expected), "{expected} missing in {text}");
    }
}
