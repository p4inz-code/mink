# Debugging a MINK program

`mink build main.mink --debug` writes `main.exe` and `main.pdb`. The database holds the function names and
which machine code came from which source line, so a Windows debugger can stop on lines, step through the
source and show the call stack.

## In VS Code

Install Microsoft's C/C++ extension, build with `--debug`, and add this to `.vscode/launch.json`:

```json
{
  "version": "0.2.0",
  "configurations": [
    { "name": "Debug MINK", "type": "cppvsdbg", "request": "launch",
      "program": "${fileDirname}/${fileBasenameNoExtension}.exe", "cwd": "${fileDirname}" }
  ]
}
```

VS Code only lets you click a breakpoint into a file whose language it expects; turn on
`debug.allowBreakpointsEverywhere` in its settings.

Visual Studio and WinDbg read the same database.

## What is not there yet

- Variables and their types are not recorded, so the Variables view stays empty. `rt_print_int` and
  `rt_print_str` remain the way to see a value.
- The runtime's own routines have no names or lines.
- A build without `--debug` is exactly what it was before.

`tests/debug_info.rs` is a small debugger that checks this on every run of the test suite: it reads the
database, sets breakpoints on three lines and checks the order the program reaches them.
