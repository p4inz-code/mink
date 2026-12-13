//! A key pressed in a window before anything was clicked used to end the program with E-R05: the window
//! started with widget 0 "focused" and treated it as a text box.

#![cfg(windows)]

use std::path::PathBuf;
use std::process::Command;

const SCRIPT: &str = r#"
param($Exe)
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class W {
 public delegate bool Cb(IntPtr h, IntPtr l);
 [DllImport("user32.dll")] static extern bool EnumWindows(Cb c, IntPtr l);
 [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint p);
 [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
 public static IntPtr Find(uint pid) { IntPtr found = IntPtr.Zero; EnumWindows((h,l)=>{ uint p; GetWindowThreadProcessId(h, out p); if (p==pid && found==IntPtr.Zero) found=h; return true; }, IntPtr.Zero); return found; }
}
'@
$p = Start-Process -FilePath $Exe -PassThru
$null = $p.Handle
$h = [IntPtr]::Zero
for ($i = 0; $i -lt 60 -and $h -eq [IntPtr]::Zero; $i++) { Start-Sleep -Milliseconds 50; $h = [W]::Find($p.Id) }
if ($h -eq [IntPtr]::Zero) { 'NOWINDOW'; if (-not $p.HasExited) { Stop-Process -Id $p.Id -Force }; exit }
Start-Sleep -Milliseconds 300
foreach ($c in 97, 8, 13, 32) { [void][W]::PostMessage($h, 0x102, [IntPtr]$c, [IntPtr]::Zero) }
Start-Sleep -Milliseconds 500
if ($p.HasExited) { "EXITED=$($p.ExitCode)" } else { 'ALIVE'; Stop-Process -Id $p.Id -Force }
"#;

#[test]
fn keys_in_a_window_with_nothing_focused_are_ignored() {
    let dir = std::env::temp_dir().join(format!("mink_ui_keys_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let example = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("examples/ui_counter/main.mink");
    let program = dir.join("main.mink");
    std::fs::copy(example, &program).unwrap();
    let built = Command::new(env!("CARGO_BIN_EXE_mink")).arg("build").arg(&program).output().unwrap();
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let script = dir.join("keys.ps1");
    std::fs::write(&script, SCRIPT).unwrap();
    let out = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(&script)
        .arg(dir.join("main.exe"))
        .env_remove("NoDefaultCurrentDirectoryInExePath")
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let _ = std::fs::remove_dir_all(&dir);
    if text.contains("NOWINDOW") {
        eprintln!("no desktop session: skipped");
        return;
    }
    assert!(text.contains("ALIVE"), "{text}");
}
