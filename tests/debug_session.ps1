#Requires -Version 5.1
# A very small debugger, used by tests\debug_info.rs. It finds lines through the program database with
# dbghelp, puts breakpoints on them, runs the program and prints each line as it is reached, the way a
# debugger stepping through the source would.
param([string]$Exe, [string]$Source, [string]$Lines)
$ErrorActionPreference = 'Stop'
Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;

public static class MiniDebugger {
  [DllImport("dbghelp.dll")] static extern uint SymSetOptions(uint o);
  [DllImport("dbghelp.dll", CharSet=CharSet.Ansi, SetLastError=true)] static extern bool SymInitialize(IntPtr p, string path, bool invade);
  [DllImport("dbghelp.dll", CharSet=CharSet.Ansi, SetLastError=true)] static extern ulong SymLoadModuleEx(IntPtr p, IntPtr file, string image, string module, ulong baseAddr, uint size, IntPtr data, uint flags);
  [StructLayout(LayoutKind.Sequential)] struct Line { public uint SizeOfStruct; public IntPtr Key; public uint LineNumber; public IntPtr FileName; public ulong Address; }
  [DllImport("dbghelp.dll", CharSet=CharSet.Ansi, SetLastError=true)] static extern bool SymGetLineFromName64(IntPtr p, string module, string file, uint line, out int displacement, ref Line l);
  [StructLayout(LayoutKind.Sequential)] struct StartupInfo { public int cb; public IntPtr a, b, c; public int d, e, f, g, h, i, j, k; public short l, m; public IntPtr n, o, p, q; }
  [StructLayout(LayoutKind.Sequential)] struct ProcessInfo { public IntPtr Process, Thread; public int ProcessId, ThreadId; }
  [DllImport("kernel32.dll", CharSet=CharSet.Unicode, SetLastError=true)] static extern bool CreateProcessW(string app, StringBuilder cmd, IntPtr pa, IntPtr ta, bool inherit, uint flags, IntPtr env, string dir, ref StartupInfo si, out ProcessInfo pi);
  [DllImport("kernel32.dll", SetLastError=true)] static extern bool WaitForDebugEvent(IntPtr e, uint ms);
  [DllImport("kernel32.dll")] static extern bool ContinueDebugEvent(int pid, int tid, uint status);
  [DllImport("kernel32.dll")] static extern bool ReadProcessMemory(IntPtr p, IntPtr at, byte[] b, IntPtr n, out IntPtr read);
  [DllImport("kernel32.dll")] static extern bool WriteProcessMemory(IntPtr p, IntPtr at, byte[] b, IntPtr n, out IntPtr written);
  [DllImport("kernel32.dll")] static extern bool FlushInstructionCache(IntPtr p, IntPtr at, IntPtr n);
  [DllImport("kernel32.dll")] static extern IntPtr OpenThread(uint access, bool inherit, int tid);
  [DllImport("kernel32.dll")] static extern bool GetThreadContext(IntPtr t, IntPtr context);
  [DllImport("kernel32.dll")] static extern bool SetThreadContext(IntPtr t, IntPtr context);
  [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
  [DllImport("kernel32.dll")] static extern bool TerminateProcess(IntPtr p, uint code);

  static void Poke(IntPtr process, ulong at, byte value) {
    IntPtr n;
    WriteProcessMemory(process, (IntPtr)(long)at, new byte[] { value }, (IntPtr)1, out n);
    FlushInstructionCache(process, (IntPtr)(long)at, (IntPtr)1);
  }

  public static List<string> Run(string exe, string source, int[] lines) {
    var log = new List<string>();
    IntPtr symbols = (IntPtr)4242;
    SymSetOptions(0x10);
    if (!SymInitialize(symbols, System.IO.Path.GetDirectoryName(exe), false)) throw new Exception("SymInitialize");
    if (SymLoadModuleEx(symbols, IntPtr.Zero, exe, "prog", 0x140000000UL, 0, IntPtr.Zero, 0) == 0) throw new Exception("SymLoadModuleEx");
    var wanted = new Dictionary<ulong, int>();
    foreach (int line in lines) {
      var l = new Line(); l.SizeOfStruct = (uint)Marshal.SizeOf(typeof(Line));
      int displacement;
      if (!SymGetLineFromName64(symbols, "prog", source, (uint)line, out displacement, ref l)) throw new Exception("no code for line " + line);
      wanted[l.Address] = line;
    }

    var si = new StartupInfo(); si.cb = Marshal.SizeOf(typeof(StartupInfo));
    ProcessInfo pi;
    // DEBUG_ONLY_THIS_PROCESS
    if (!CreateProcessW(exe, new StringBuilder("\"" + exe + "\""), IntPtr.Zero, IntPtr.Zero, false, 2, IntPtr.Zero, null, ref si, out pi)) throw new Exception("CreateProcess");
    IntPtr ev = Marshal.AllocHGlobal(512);
    IntPtr raw = Marshal.AllocHGlobal(1232 + 16);
    IntPtr context = (IntPtr)((raw.ToInt64() + 15) & ~15L);
    var saved = new Dictionary<ulong, byte>();
    ulong rearm = 0;
    bool done = false;
    int hits = 0;
    try {
      while (!done) {
        if (!WaitForDebugEvent(ev, 20000)) throw new Exception("the program did not finish in time");
        int code = Marshal.ReadInt32(ev, 0), pid = Marshal.ReadInt32(ev, 4), tid = Marshal.ReadInt32(ev, 8);
        uint status = 0x00010002; // DBG_CONTINUE
        if (code == 3) { // process created: the image is mapped, so place the breakpoints
          foreach (ulong at in wanted.Keys) {
            var b = new byte[1]; IntPtr n;
            ReadProcessMemory(pi.Process, (IntPtr)(long)at, b, (IntPtr)1, out n);
            saved[at] = b[0];
            Poke(pi.Process, at, 0xCC);
          }
        } else if (code == 1) {
          uint exception = (uint)Marshal.ReadInt32(ev, 16);
          ulong at = (ulong)Marshal.ReadInt64(ev, 32);
          if (exception == 0x80000003 && saved.ContainsKey(at)) {
            if (++hits > 200) throw new Exception("too many breakpoint hits");
            log.Add("line " + wanted[at]);
            IntPtr thread = OpenThread(0x1FFFFF, false, tid);
            Marshal.WriteInt32(context, 0x30, 0x00100001);
            GetThreadContext(thread, context);
            Marshal.WriteInt64(context, 0xF8, (long)at);
            Marshal.WriteInt32(context, 0x44, Marshal.ReadInt32(context, 0x44) | 0x100); // step one instruction
            Poke(pi.Process, at, saved[at]);
            SetThreadContext(thread, context);
            CloseHandle(thread);
            rearm = at;
          } else if (exception == 0x80000004 && rearm != 0) {
            Poke(pi.Process, rearm, 0xCC);
            rearm = 0;
          } else if (exception != 0x80000003) {
            status = 0x80010001; // not ours
          }
        } else if (code == 5) {
          log.Add("exit " + Marshal.ReadInt32(ev, 16));
          done = true;
        }
        ContinueDebugEvent(pid, tid, status);
      }
    } finally {
      if (!done) TerminateProcess(pi.Process, 1);
      CloseHandle(pi.Thread); CloseHandle(pi.Process);
      Marshal.FreeHGlobal(ev); Marshal.FreeHGlobal(raw);
    }
    return log;
  }
}
'@
[int[]]$numbers = $Lines -split ','
[MiniDebugger]::Run($Exe, $Source, $numbers) | ForEach-Object { $_ }
