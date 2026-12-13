//! Runs the real `mink-path.ps1` against a throwaway registry key (never the real PATH).
//!
//! The script is copied with its `HKCU\Environment` key swapped for `HKCU\Software\MinkPathTest<pid>`, then
//! driven through add, add first, remove, with the PATH read back after each step.

#![cfg(windows)]

use std::path::PathBuf;
use std::process::Command;

fn powershell() -> PathBuf {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
    PathBuf::from(root).join("System32").join("WindowsPowerShell").join("v1.0").join("powershell.exe")
}

fn ps(args: &[&str]) -> String {
    let out = Command::new(powershell()).args(["-NoProfile", "-NonInteractive"]).args(args).output().expect("powershell starts");
    assert!(out.status.success(), "{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

#[test]
fn the_path_script_adds_moves_first_and_removes_without_touching_other_entries() {
    let key = format!("Software\\MinkPathTest{}", std::process::id());
    let original = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/npm/mink/windows/mink-path.ps1")).unwrap();
    let swapped = original.replace("OpenSubKey('Environment', $true)", &format!("OpenSubKey('{key}', $true)"));
    assert_ne!(swapped, original, "the script no longer opens the Environment key the way this test expects");
    let script = std::env::temp_dir().join(format!("mink-path-test-{}.ps1", std::process::id()));
    std::fs::write(&script, swapped).unwrap();
    let script_arg = script.display().to_string();

    let setup = format!(
        "$k = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('{key}'); \
         $k.SetValue('Path', 'C:\\One;%SystemRoot%\\x;C:\\mink\\bin;C:\\Three', [Microsoft.Win32.RegistryValueKind]::ExpandString); $k.Close()"
    );
    ps(&["-Command", &setup]);
    let read = || {
        ps(&[
            "-Command",
            &format!(
                "([Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('{key}')).GetValue('Path','',[Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)"
            ),
        ])
    };
    let run = |extra: &[&str]| {
        let mut args = vec!["-File", script_arg.as_str()];
        args.extend_from_slice(extra);
        ps(&args)
    };

    let result = std::panic::catch_unwind(|| {
        assert_eq!(read(), "C:\\One;%SystemRoot%\\x;C:\\mink\\bin;C:\\Three");
        // First: moved, once, other entries (and the %VARIABLE% one) kept in order.
        let said = run(&["-Add", "-Front", "-Directory", "C:\\mink\\bin"]);
        assert!(said.contains("front"), "{said}");
        assert_eq!(read(), "C:\\mink\\bin;C:\\One;%SystemRoot%\\x;C:\\Three");
        // Again, with a trailing backslash: already first, nothing changes.
        let said = run(&["-Add", "-Front", "-Directory", "C:\\mink\\bin\\"]);
        assert!(said.contains("already first"), "{said}");
        assert_eq!(read(), "C:\\mink\\bin;C:\\One;%SystemRoot%\\x;C:\\Three");
        // Remove takes out only that folder.
        run(&["-Remove", "-Directory", "C:\\mink\\bin"]);
        assert_eq!(read(), "C:\\One;%SystemRoot%\\x;C:\\Three");
        // A plain add goes last, and a second add is a no-op.
        run(&["-Add", "-Directory", "C:\\mink\\bin"]);
        assert_eq!(read(), "C:\\One;%SystemRoot%\\x;C:\\Three;C:\\mink\\bin");
        let said = run(&["-Add", "-Directory", "C:\\mink\\bin"]);
        assert!(said.contains("already on your PATH"), "{said}");
        assert_eq!(read(), "C:\\One;%SystemRoot%\\x;C:\\Three;C:\\mink\\bin");
    });

    let _ = ps(&["-Command", &format!("[Microsoft.Win32.Registry]::CurrentUser.DeleteSubKeyTree('{key}', $false)")]);
    let _ = std::fs::remove_file(&script);
    if let Err(panic) = result {
        std::panic::resume_unwind(panic);
    }
}
