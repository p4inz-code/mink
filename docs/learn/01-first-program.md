# 1. Your first program

This course starts from zero and ends with threads, a database, a web server and calling Windows directly.
Every complete program in it is run by the test suite, and the output shown under it is what it printed.

You need Windows 10 or newer, 64-bit, and a text editor. No other tools.

## What a program is

A program is a text file of instructions. The **compiler**, `mink`, reads the file and turns it into an
`.exe` that Windows can run by itself.

## Install

Download the setup file from the Download page and run it, or, if you have Node.js:

```powershell
npm install -g @p4inz-code/mink
```

Open a new terminal and check:

```powershell
mink --version
```

## Hello

Save this as `hello.mink`:

```mink
fn main() {
    rt_print_str("Hello, MINK!");
}
```

```text
Hello, MINK!
```

Run it:

```powershell
mink run hello.mink
```

Or build a program you can give to someone else:

```powershell
mink build hello.mink
.\hello.exe
```

What each part means:

- `fn main()` is a **function** named `main`. Every program starts there.
- `{ }` holds the instructions of the function.
- `rt_print_str("...")` prints a piece of text on its own line. The `rt_` names are built into the language.
- Each instruction ends with `;`.
- `//` starts a comment, a note for people that the compiler ignores.

## When something is wrong

The compiler explains mistakes with a code. This program uses a name that does not exist:

```mink
fn main() {
    rt_print_str(greeting);
}
```

```error
E-S01
```

Read what a code means with:

```powershell
mink explain E-S01
```

Next: [values, decisions and loops](02-basics.md).
