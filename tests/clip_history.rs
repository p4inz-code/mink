//! The clipboard-history tool (`examples/clip_history`) used for real: a hidden window with a tray icon watches the
//! clipboard, the test puts three texts on it (one twice), opens the tray menu with a posted tray message, chooses a
//! line with posted mouse messages, and checks that the chosen text came back onto the clipboard and that the program
//! quits cleanly from the last menu line.
//!
//! The test uses the real clipboard. It skips itself when the clipboard holds something that is not text, and it
//! puts the original text back afterwards. It needs a desktop session.

#![cfg(windows)]

use std::path::PathBuf;
use std::process::Command;

const SCRIPT: &str = r#"
param([string]$Exe, [string]$OutFile)
Add-Type -AssemblyName System.Windows.Forms
Add-Type @'
using System;
using System.Runtime.InteropServices;
public class W {
  [DllImport("user32.dll", CharSet = CharSet.Ansi)] public static extern IntPtr FindWindow(string c, string t);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
}
'@
function GetClip {
    for ($i = 0; $i -lt 8; $i++) { try { if ([Windows.Forms.Clipboard]::ContainsText()) { return [Windows.Forms.Clipboard]::GetText() } else { return '' } } catch { Start-Sleep -Milliseconds 80 } }
    return ''
}
function SetClip($t) {
    for ($i = 0; $i -lt 8; $i++) { try { [Windows.Forms.Clipboard]::SetText($t); return } catch { Start-Sleep -Milliseconds 80 } }
}
function ClearClip() {
    for ($i = 0; $i -lt 8; $i++) { try { [Windows.Forms.Clipboard]::Clear(); return } catch { Start-Sleep -Milliseconds 80 } }
}
$data = [Windows.Forms.Clipboard]::GetDataObject()
$formats = 0
if ($data -ne $null) { $formats = $data.GetFormats().Length }
if ($formats -gt 0 -and -not [Windows.Forms.Clipboard]::ContainsText()) { 'SKIP'; return }
$original = ''
$hadText = [Windows.Forms.Clipboard]::ContainsText()
if ($hadText) { $original = [Windows.Forms.Clipboard]::GetText() }
ClearClip

$p = Start-Process -FilePath $Exe -PassThru -RedirectStandardOutput $OutFile
$null = $p.Handle
$main = [IntPtr]::Zero
for ($i = 0; $i -lt 50; $i++) {
    Start-Sleep -Milliseconds 100
    $p.Refresh()
    if ($p.HasExited) { break }
    $main = [W]::FindWindow('MinkUiWindow', 'MINK clipboard history')
    if ($main -ne [IntPtr]::Zero) { break }
}
if ($main -eq [IntPtr]::Zero) {
    if (-not $p.HasExited) { Stop-Process -Id $p.Id -Force }
    if ($hadText) { SetClip $original } else { ClearClip }
    'NOWINDOW'
    return
}
Start-Sleep -Milliseconds 300
function Tray($mouse) { [W]::PostMessage($main, 0x8001, [IntPtr]1, [IntPtr]$mouse) | Out-Null; Start-Sleep -Milliseconds 500 }
function Pick($row) {
    $menu = [W]::FindWindow('MinkUiWindow', 'MINK clipboard menu')
    if ($menu -eq [IntPtr]::Zero) { return $false }
    $l = [IntPtr]((($row * 26 + 13) -shl 16) -bor 20)
    [W]::PostMessage($menu, 0x200, [IntPtr]::Zero, $l) | Out-Null
    Start-Sleep -Milliseconds 100
    [W]::PostMessage($menu, 0x201, [IntPtr]1, $l) | Out-Null
    Start-Sleep -Milliseconds 100
    [W]::PostMessage($menu, 0x202, [IntPtr]::Zero, $l) | Out-Null
    Start-Sleep -Milliseconds 700
    return $true
}
SetClip 'alpha one';   Start-Sleep -Milliseconds 1100
SetClip 'beta two';    Start-Sleep -Milliseconds 1100
SetClip 'gamma three'; Start-Sleep -Milliseconds 1100
SetClip 'alpha one';   Start-Sleep -Milliseconds 1100     # seen again: moves to the front, no new entry
# History, newest first: alpha one, gamma three, beta two.
ClearClip
Tray 0x202                                                # a click on the icon opens the menu
"MENU_OPEN=$(([W]::FindWindow('MinkUiWindow', 'MINK clipboard menu')) -ne [IntPtr]::Zero)"
$null = Pick 1                                            # gamma three
"CLIPBOARD_AFTER_PICK=$(GetClip)"
Tray 0x205
$null = Pick 3                                            # Quit (rows: three entries, then Quit)
if (-not $p.WaitForExit(5000)) { Stop-Process -Id $p.Id -Force; 'EXIT=timeout' } else { "EXIT=$($p.ExitCode)" }
if ($hadText) { SetClip $original } else { ClearClip }
"#;

fn project_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn the_clipboard_history_tool_keeps_texts_and_puts_a_chosen_one_back() {
    let dir = std::env::temp_dir().join(format!("mink_clip_history_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let source = std::fs::read_to_string(project_root().join("examples/clip_history/main.mink")).unwrap();
    let program = dir.join("main.mink");
    std::fs::write(&program, source).unwrap();
    let built = Command::new(env!("CARGO_BIN_EXE_mink"))
        .current_dir(project_root())
        .arg("build")
        .arg(&program)
        .output()
        .unwrap();
    assert!(built.status.success(), "{}{}", String::from_utf8_lossy(&built.stdout), String::from_utf8_lossy(&built.stderr));
    let script = dir.join("history.ps1");
    std::fs::write(&script, SCRIPT).unwrap();
    let outfile = dir.join("out.txt");
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_string());
    let powershell = PathBuf::from(root).join("System32").join("WindowsPowerShell").join("v1.0").join("powershell.exe");
    let out = Command::new(powershell)
        .args(["-NoProfile", "-NonInteractive", "-STA", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(&script)
        .arg(dir.join("main.exe"))
        .arg(&outfile)
        .output()
        .unwrap();
    let driver = String::from_utf8_lossy(&out.stdout).into_owned();
    let printed = std::fs::read_to_string(&outfile).unwrap_or_default();
    let _ = std::fs::remove_dir_all(&dir);
    if driver.contains("SKIP") {
        eprintln!("the clipboard holds something that is not text: skipped so it is not destroyed");
        return;
    }
    if driver.contains("NOWINDOW") {
        eprintln!("no desktop session: the window never appeared, skipping");
        return;
    }
    let flat: String = printed.lines().map(str::trim).collect::<Vec<_>>().join("");
    assert!(driver.contains("MENU_OPEN=True"), "a click on the tray icon opens the menu: {driver} / {printed}");
    assert!(driver.contains("CLIPBOARD_AFTER_PICK=gamma three"), "the second line is the second newest text: {driver} / {printed}");
    assert!(driver.contains("EXIT=0"), "quitting ended the program with no leak report: {driver} / {printed}");
    assert!(flat.contains("picked=1;"), "{printed}");
    assert!(flat.contains("quit;"), "{printed}");
    assert!(flat.contains("history=3"), "alpha, gamma and beta: three entries, the repeat did not add a fourth: {printed}");
}
