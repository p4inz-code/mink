//! The `clip` module against the real Windows clipboard. The program skips itself when the clipboard holds
//! something that is not text (a picture, files), so running the suite never destroys it; otherwise it remembers the
//! text on the clipboard, round-trips Unicode text through it, checks that another program (PowerShell) sees what MINK
//! wrote and that MINK sees what PowerShell wrote, and puts the original text back.

#![cfg(windows)]

use std::path::PathBuf;
use std::process::Command;

const PROGRAM: &str = r#"
mod clip;
mod process;
mod strings;

fn main() -> Int {
    if clip_formats() != 0 && clip_has_text() == 0 {
        rt_print_str("SKIP");
        return 0;
    }
    let old = clip_get();
    let had = clip_has_text();

    // MINK writes, MINK reads: accents, a symbol and Devanagari survive.
    clip_set("héllo ✓ मिंक");
    let back = clip_get();
    let same = rt_str_eq(back, "héllo ✓ मिंक");
    let mut same_flag = 0;
    if same {
        same_flag = 1;
    }
    rt_print_str("roundtrip=");
    rt_print_int(same_flag);
    rt_print_str(";has=");
    rt_print_int(clip_has_text());
    rt_print_str(";bytes=");
    rt_print_int(rt_str_len(back));
    rt_str_free(back);

    // Another program sees what MINK wrote.
    clip_set("written by mink 123");
    process_run("powershell -NoProfile -Command Get-Clipboard");
    let seen = process_stdout();
    let a = str_contains(seen, "written by mink 123");
    let mut a_found = 0;
    if a.0 {
        a_found = 1;
    }
    rt_print_str(";powershell_saw=");
    rt_print_int(a_found);

    // MINK sees what another program wrote.
    process_run("powershell -NoProfile -Command Set-Clipboard -Value from-powershell-456");
    let theirs = clip_get();
    let b = str_contains(theirs, "from-powershell-456");
    let mut b_found = 0;
    if b.0 {
        b_found = 1;
    }
    rt_print_str(";mink_saw=");
    rt_print_int(b_found);
    rt_str_free(b.1);

    // Clear, then put the original back.
    rt_print_str(";clear=");
    rt_print_int(clip_clear());
    rt_print_str(";empty_has=");
    rt_print_int(clip_has_text());
    if had == 1 {
        clip_set(old);
    } else {
        rt_str_free(old);
    }
    return 0;
}
"#;

fn project_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn the_clipboard_round_trips_unicode_and_talks_to_other_programs() {
    let dir = std::env::temp_dir().join(format!("mink_clip_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("main.mink");
    std::fs::write(&source, PROGRAM).unwrap();
    let built = Command::new(env!("CARGO_BIN_EXE_mink"))
        .current_dir(project_root())
        .arg("build")
        .arg(&source)
        .output()
        .unwrap();
    assert!(built.status.success(), "{}{}", String::from_utf8_lossy(&built.stdout), String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(dir.join("main.exe")).output().unwrap();
    let out = String::from_utf8_lossy(&ran.stdout).into_owned();
    let _ = std::fs::remove_dir_all(&dir);
    if out.contains("SKIP") {
        eprintln!("the clipboard holds something that is not text: skipped so it is not destroyed");
        return;
    }
    assert_eq!(ran.status.code(), Some(0), "no leak report: {out} {}", String::from_utf8_lossy(&ran.stderr));
    let out: String = out.lines().map(str::trim).collect::<Vec<_>>().join("");
    assert!(out.contains("roundtrip=1"), "{out}");
    assert!(out.contains("has=1"), "{out}");
    // "héllo ✓ मिंक" is 6 + 1 + 3 + 1 + 12 bytes of UTF-8: the accent takes 2, the tick 3 and each Devanagari sign 3.
    assert!(out.contains("bytes=23"), "{out}");
    assert!(out.contains("powershell_saw=1"), "{out}");
    assert!(out.contains("mink_saw=1"), "{out}");
    assert!(out.contains("clear=0"), "{out}");
    assert!(out.contains("empty_has=0"), "{out}");
}
