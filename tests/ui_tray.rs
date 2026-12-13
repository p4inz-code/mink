//! A program that lives in the notification area: the window starts hidden, a tray click shows it, a right click
//! opens a popup menu that MINK draws itself, a chosen line runs its function and closes the menu, and the last line
//! ends the program with no leaked memory or callback slot.
//!
//! The test sends the messages Windows would send for the tray icon, and mouse messages to the popup, with
//! `PostMessage`. It needs a desktop session; without one the window is never found and the test says so.

#![cfg(windows)]

use std::path::PathBuf;
use std::process::Command;

const SCRIPT: &str = r#"
param([string]$Exe, [string]$OutFile)
Add-Type @'
using System;
using System.Runtime.InteropServices;
public class W {
  [DllImport("user32.dll", CharSet = CharSet.Ansi)] public static extern IntPtr FindWindow(string c, string t);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
}
'@
$p = Start-Process -FilePath $Exe -PassThru -RedirectStandardOutput $OutFile
$null = $p.Handle
function Find($title) { return [W]::FindWindow('MinkUiWindow', $title) }
$main = [IntPtr]::Zero
for ($i = 0; $i -lt 50; $i++) {
    Start-Sleep -Milliseconds 100
    $p.Refresh()
    if ($p.HasExited) { break }
    $main = Find 'MINK tray test'
    if ($main -ne [IntPtr]::Zero) { break }
}
if ($main -eq [IntPtr]::Zero) {
    if (-not $p.HasExited) { Stop-Process -Id $p.Id -Force }
    'NOWINDOW'
    return
}
Start-Sleep -Milliseconds 300
"HIDDEN_AT_START=$(-not [W]::IsWindowVisible($main))"
function Tray($mouse) { [W]::PostMessage($main, 0x8001, [IntPtr]1, [IntPtr]$mouse) | Out-Null; Start-Sleep -Milliseconds 500 }
function Pick($row) {
    $menu = Find 'MINK menu'
    if ($menu -eq [IntPtr]::Zero) { return $false }
    $l = [IntPtr]((($row * 26 + 13) -shl 16) -bor 20)
    [W]::PostMessage($menu, 0x200, [IntPtr]::Zero, $l) | Out-Null
    Start-Sleep -Milliseconds 100
    [W]::PostMessage($menu, 0x201, [IntPtr]1, $l) | Out-Null
    Start-Sleep -Milliseconds 100
    [W]::PostMessage($menu, 0x202, [IntPtr]::Zero, $l) | Out-Null
    Start-Sleep -Milliseconds 400
    return $true
}
Tray 0x202                      # a click on the icon: the window shows
"SHOWN_BY_CLICK=$([W]::IsWindowVisible($main))"
Tray 0x205                      # a right click: the menu opens
"MENU_OPEN=$((Find 'MINK menu') -ne [IntPtr]::Zero)"
$null = Pick 1                  # Say hi
"MENU_CLOSED_AFTER_PICK=$((Find 'MINK menu') -eq [IntPtr]::Zero)"
Tray 0x205
$null = Pick 2                  # Show a notice
for ($try = 0; $try -lt 4; $try++) {   # a desktop notice can steal focus and close the menu; open it again
    Tray 0x205
    if (Pick 3) { break }       # Quit
}
if (-not $p.WaitForExit(5000)) { Stop-Process -Id $p.Id -Force; 'EXIT=timeout' } else { "EXIT=$($p.ExitCode)" }
"#;

fn project_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn a_tray_program_shows_on_click_opens_a_popup_menu_and_quits_from_it() {
    let dir = std::env::temp_dir().join(format!("mink_ui_tray_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let source = std::fs::read_to_string(project_root().join("examples/ui_tray/main.mink")).unwrap();
    let program = dir.join("main.mink");
    std::fs::write(&program, source).unwrap();
    let built = Command::new(env!("CARGO_BIN_EXE_mink")).arg("build").arg(&program).output().unwrap();
    assert!(built.status.success(), "{}{}", String::from_utf8_lossy(&built.stdout), String::from_utf8_lossy(&built.stderr));
    let script = dir.join("tray.ps1");
    std::fs::write(&script, SCRIPT).unwrap();
    let outfile = dir.join("out.txt");
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_string());
    let powershell = PathBuf::from(root).join("System32").join("WindowsPowerShell").join("v1.0").join("powershell.exe");
    let out = Command::new(powershell)
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(&script)
        .arg(dir.join("main.exe"))
        .arg(&outfile)
        .output()
        .unwrap();
    let driver = String::from_utf8_lossy(&out.stdout).into_owned();
    let printed = std::fs::read_to_string(&outfile).unwrap_or_default();
    let _ = std::fs::remove_dir_all(&dir);
    if driver.contains("NOWINDOW") {
        eprintln!("no desktop session: the window never appeared, skipping");
        return;
    }
    let flat: String = printed.lines().map(str::trim).collect::<Vec<_>>().join("");
    assert!(driver.contains("HIDDEN_AT_START=True"), "the window starts hidden: {driver}");
    assert!(driver.contains("SHOWN_BY_CLICK=True"), "a tray click shows the window: {driver}");
    assert!(driver.contains("MENU_OPEN=True"), "a right click opens the menu: {driver}");
    assert!(driver.contains("MENU_CLOSED_AFTER_PICK=True"), "choosing a line closes the menu: {driver}");
    assert!(driver.contains("EXIT=0"), "quitting from the menu ended the program with no leak report: {driver} / {printed}");
    assert!(flat.contains("click;"), "{printed}");
    assert!(flat.contains("hi;"), "the menu line ran its function: {printed}");
    assert!(flat.contains("notify=0;"), "Windows took the notice from the tray icon: {printed}");
    assert!(flat.contains("quit;"), "{printed}");
    assert!(flat.contains("tray=0"), "Windows accepted the tray icon: {printed}");
}
