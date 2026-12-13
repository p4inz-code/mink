//! `mod ini`: reading and editing `key = value` settings (MINK 1.1). Builds and runs `examples/ini_config`.

use std::path::PathBuf;
use std::process::Command;

#[test]
fn settings_are_read_and_edited_and_the_rest_of_the_text_is_kept() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let built = Command::new(env!("CARGO_BIN_EXE_mink"))
        .current_dir(&root)
        .args(["build", "examples/ini_config/main.mink"])
        .output()
        .unwrap();
    assert!(built.status.success(), "{}{}", String::from_utf8_lossy(&built.stdout), String::from_utf8_lossy(&built.stderr));
    let out = Command::new(root.join("examples").join("ini_config").join("main.exe")).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "no leak: {}", String::from_utf8_lossy(&out.stdout));
    let text = String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n");
    let expected = "MINK\n800\nMy app\n600\nhas home\n-5\n42\n\
; settings\nname = MINK\n[window]\nwidth = 1024\ntitle = \"My app\"\n\nfullscreen = no\n\
[paths]\nhome = C:\\Users\\me\n[numbers]\nneg = -5\nbad = abc\n[net]\nport = 8080\n\n";
    assert_eq!(text, expected);
}
