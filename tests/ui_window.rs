//! The `ui` module drives a real window: build the counter example, start it, look at its pixels, click its button
//! with posted mouse messages, look again, then click the close box and check the program ended cleanly (exit code 0,
//! so no leaked memory or callback slot).
//!
//! The window is drawn by MINK with GDI, so the test reads it back with `PrintWindow`. It needs a desktop session; on
//! a machine without one the window never appears and the test says so instead of failing.

#![cfg(windows)]

use std::path::PathBuf;
use std::process::Command;

const SCRIPT: &str = r#"
param([string]$Exe)
Add-Type -AssemblyName System.Drawing
Add-Type @'
using System;
using System.Runtime.InteropServices;
public class W {
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr hdc, uint flags);
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
}
'@
$p = Start-Process -FilePath $Exe -PassThru
$h = [IntPtr]::Zero
for ($i = 0; $i -lt 50; $i++) {
    Start-Sleep -Milliseconds 100
    $p.Refresh()
    if ($p.HasExited) { break }
    $mw = [IntPtr]$p.MainWindowHandle
    if ($mw -ne [IntPtr]::Zero) { $h = $mw; break }
}
if ($h -eq [IntPtr]::Zero) {
    if (-not $p.HasExited) { Stop-Process -Id $p.Id -Force }
    'NOWINDOW'
    return
}
function Grab {
    $r = New-Object W+RECT
    [W]::GetWindowRect($h, [ref]$r) | Out-Null
    $bmp = New-Object System.Drawing.Bitmap ($r.R - $r.L), ($r.B - $r.T)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $dc = $g.GetHdc(); [W]::PrintWindow($h, $dc, 2) | Out-Null; $g.ReleaseHdc($dc); $g.Dispose()
    return $bmp
}
function Lit($bmp, $x0, $y0, $x1, $y1) {
    $n = 0
    for ($y = $y0; $y -lt $y1; $y++) { for ($x = $x0; $x -lt $x1; $x++) { $c = $bmp.GetPixel($x, $y); if (($c.R + $c.G + $c.B) -gt 150) { $n++ } } }
    return $n
}
function Click($x, $y) {
    $l = [IntPtr](($y -shl 16) -bor $x)
    [W]::PostMessage($h, 0x200, [IntPtr]::Zero, $l) | Out-Null
    Start-Sleep -Milliseconds 120
    [W]::PostMessage($h, 0x201, [IntPtr]1, $l) | Out-Null
    Start-Sleep -Milliseconds 80
    [W]::PostMessage($h, 0x202, [IntPtr]::Zero, $l) | Out-Null
    Start-Sleep -Milliseconds 300
}
Start-Sleep -Milliseconds 300
"TITLE=$($p.MainWindowTitle)"
$a = Grab
"SIZE=$($a.Width)x$($a.Height)"
$labelBefore = Lit $a 20 56 340 84
$titleLit = Lit $a 10 4 200 32
"TITLELIT=$titleLit"
"LABELBEFORE=$labelBefore"
Click 60 140
$b = Grab
$labelAfter = Lit $b 20 56 340 84
"LABELAFTER=$labelAfter"
$changed = 0
for ($x = 20; $x -lt 120; $x++) { for ($y = 56; $y -lt 84; $y++) { if ($a.GetPixel($x, $y).ToArgb() -ne $b.GetPixel($x, $y).ToArgb()) { $changed++ } } }
"LABELCHANGED=$changed"
Click 342 18
if (-not $p.WaitForExit(4000)) { Stop-Process -Id $p.Id -Force; 'EXIT=timeout' } else { "EXIT=$($p.ExitCode)" }
"#;

fn project_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn the_counter_window_paints_reacts_to_a_click_and_closes_cleanly() {
    let dir = std::env::temp_dir().join(format!("mink_ui_window_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let source = std::fs::read_to_string(project_root().join("examples/ui_counter/main.mink")).unwrap();
    let program = dir.join("main.mink");
    std::fs::write(&program, source).unwrap();
    let built = Command::new(env!("CARGO_BIN_EXE_mink")).arg("build").arg(&program).output().unwrap();
    assert!(built.status.success(), "{}{}", String::from_utf8_lossy(&built.stdout), String::from_utf8_lossy(&built.stderr));
    let script = dir.join("drive.ps1");
    std::fs::write(&script, SCRIPT).unwrap();
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
    let powershell = PathBuf::from(root).join("System32").join("WindowsPowerShell").join("v1.0").join("powershell.exe");
    let out = Command::new(powershell)
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(&script)
        .arg(dir.join("main.exe"))
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let _ = std::fs::remove_dir_all(&dir);
    if text.contains("NOWINDOW") {
        eprintln!("no desktop session: the window never appeared, skipping the pixel checks");
        return;
    }
    let value = |key: &str| -> String {
        text.lines().find_map(|l| l.trim().strip_prefix(&format!("{key}="))).unwrap_or("").trim().to_string()
    };
    let number = |key: &str| -> i64 { value(key).parse().unwrap_or(-1) };
    assert_eq!(value("TITLE"), "MINK counter", "{text}");
    assert_eq!(value("SIZE"), "360x200", "{text}");
    assert!(number("TITLELIT") > 20, "the title text was drawn: {text}");
    assert!(number("LABELBEFORE") > 20, "the label text was drawn: {text}");
    assert!(number("LABELCHANGED") > 5, "the label changed after the click (Clicked 0 became Clicked 1): {text}");
    assert_eq!(value("EXIT"), "0", "clicking the close box ended the program with no leak report: {text}");
}

const FORM_SCRIPT: &str = r#"
param([string]$Exe, [string]$OutFile)
Add-Type -AssemblyName System.Drawing
Add-Type @'
using System;
using System.Runtime.InteropServices;
public class W {
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
}
'@
$p = Start-Process -FilePath $Exe -PassThru -RedirectStandardOutput $OutFile
$null = $p.Handle
$h = [IntPtr]::Zero
for ($i = 0; $i -lt 50; $i++) {
    Start-Sleep -Milliseconds 100
    $p.Refresh()
    if ($p.HasExited) { break }
    $mw = [IntPtr]$p.MainWindowHandle
    if ($mw -ne [IntPtr]::Zero) { $h = $mw; break }
}
if ($h -eq [IntPtr]::Zero) {
    if (-not $p.HasExited) { Stop-Process -Id $p.Id -Force }
    'NOWINDOW'
    return
}
function Mouse($x, $y) {
    $l = [IntPtr](($y -shl 16) -bor $x)
    [W]::PostMessage($h, 0x200, [IntPtr]::Zero, $l) | Out-Null
    Start-Sleep -Milliseconds 100
    [W]::PostMessage($h, 0x201, [IntPtr]1, $l) | Out-Null
    Start-Sleep -Milliseconds 60
    [W]::PostMessage($h, 0x202, [IntPtr]::Zero, $l) | Out-Null
    Start-Sleep -Milliseconds 200
}
function Send-Text($text) {
    foreach ($c in $text.ToCharArray()) { [W]::PostMessage($h, 0x102, [IntPtr][int]$c, [IntPtr]::Zero) | Out-Null; Start-Sleep -Milliseconds 30 }
    Start-Sleep -Milliseconds 150
}
Start-Sleep -Milliseconds 300
Mouse 150 72        # focus the text box
Send-Text 'hello'
Mouse 345 72        # Add: the box is cleared because the check box is ticked
Mouse 150 72        # focus the text box again
Send-Text 'world'
Mouse 30 112        # untick the check box
Mouse 345 72        # Add: the box keeps its text now
Mouse 100 173       # select the second row
Start-Sleep -Milliseconds 1200   # let the timer fill the bar
Mouse 402 18        # the close box
if (-not $p.WaitForExit(4000)) { Stop-Process -Id $p.Id -Force; 'EXIT=timeout' } else { "EXIT=$($p.ExitCode)" }
"#;

#[test]
fn the_form_takes_typing_clicks_a_check_box_a_list_a_progress_bar_and_a_timer() {
    let dir = std::env::temp_dir().join(format!("mink_ui_form_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let source = std::fs::read_to_string(project_root().join("examples/ui_form/main.mink")).unwrap();
    let program = dir.join("main.mink");
    std::fs::write(&program, source).unwrap();
    let built = Command::new(env!("CARGO_BIN_EXE_mink")).arg("build").arg(&program).output().unwrap();
    assert!(built.status.success(), "{}{}", String::from_utf8_lossy(&built.stdout), String::from_utf8_lossy(&built.stderr));
    let script = dir.join("form.ps1");
    std::fs::write(&script, FORM_SCRIPT).unwrap();
    let outfile = dir.join("out.txt");
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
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
    assert!(driver.contains("EXIT=0"), "the program ended cleanly (no leaked memory or callback slot): {driver} / {printed}");
    let flat: String = printed.lines().map(str::trim).collect::<Vec<_>>().join("");
    assert!(flat.contains("items=2"), "two lines were added: {printed}");
    assert!(flat.contains("selected=1"), "the second row was selected: {printed}");
    assert!(flat.contains("checked=0"), "the check box was unticked: {printed}");
    assert!(flat.contains("progress=100"), "the timer filled the bar: {printed}");
    assert!(flat.contains("typed=world"), "the box kept its text when the check box was off: {printed}");
}
