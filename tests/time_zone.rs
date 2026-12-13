//! `time_zone_offset` and `time_local` (MINK 1.1) agree with what PowerShell says about this PC's time zone.

#![cfg(windows)]

use std::path::PathBuf;
use std::process::Command;

fn powershell(script: &str) -> String {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
    let exe = PathBuf::from(root).join("System32").join("WindowsPowerShell").join("v1.0").join("powershell.exe");
    let out = Command::new(exe).args(["-NoProfile", "-NonInteractive", "-Command", script]).output().unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn numbers(text: &str) -> Vec<i64> {
    text.lines().filter_map(|l| l.trim().parse().ok()).collect()
}

#[test]
fn the_offset_and_the_local_clock_match_windows() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let built = Command::new(env!("CARGO_BIN_EXE_mink"))
        .current_dir(&root)
        .args(["build", "examples/time_zone/main.mink"])
        .output()
        .unwrap();
    assert!(built.status.success(), "{}{}", String::from_utf8_lossy(&built.stdout), String::from_utf8_lossy(&built.stderr));
    let mink = numbers(&String::from_utf8_lossy(
        &Command::new(root.join("examples").join("time_zone").join("main.exe")).output().unwrap().stdout,
    ));
    let windows = numbers(&powershell(
        "[int][TimeZoneInfo]::Local.GetUtcOffset([DateTime]::UtcNow).TotalSeconds; (Get-Date).Hour; (Get-Date).Minute",
    ));
    assert_eq!(mink.len(), 3, "{mink:?}");
    assert_eq!(windows.len(), 3, "{windows:?}");
    assert_eq!(mink[0], windows[0], "the offset from UTC in seconds");
    // The two programs read the clock a moment apart, so allow the minute to have just turned over.
    let minutes = |v: &[i64]| v[1] * 60 + v[2];
    let apart = (minutes(&mink) - minutes(&windows)).rem_euclid(1440);
    assert!(apart <= 2 || apart >= 1438, "local time agrees within a couple of minutes: {mink:?} vs {windows:?}");
}
