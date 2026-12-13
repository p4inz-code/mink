//! `mod winreg`: the Windows registry (MINK 1.1). Builds and runs `examples/registry`, which writes, reads and removes
//! values under `HKEY_CURRENT_USER\Software\MinkExampleRegistry` and deletes the whole key at the end.

#![cfg(windows)]

use std::path::PathBuf;
use std::process::Command;

fn key_exists() -> bool {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
    let reg = PathBuf::from(root).join("System32").join("reg.exe");
    Command::new(reg)
        .args(["query", "HKCU\\Software\\MinkExampleRegistry"])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

#[test]
fn values_are_written_read_with_fallbacks_and_removed_without_leaving_anything_behind() {
    assert!(!key_exists(), "an earlier run left HKCU\\Software\\MinkExampleRegistry behind; delete it first");
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let built = Command::new(env!("CARGO_BIN_EXE_mink"))
        .current_dir(&root)
        .args(["build", "examples/registry/main.mink"])
        .output()
        .unwrap();
    assert!(built.status.success(), "{}{}", String::from_utf8_lossy(&built.stdout), String::from_utf8_lossy(&built.stderr));
    let out = Command::new(root.join("examples").join("registry").join("main.exe")).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n");
    assert_eq!(out.status.code(), Some(0), "no leak: {text}");
    assert_eq!(text, "0\n0\nhello from MINK\n42\nfallback\n7\n0\n99\n0\ngone\n");
    assert!(!key_exists(), "the example removes its key");
}
