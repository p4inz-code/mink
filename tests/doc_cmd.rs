//! `mink doc`: documentation pages from `///` doc comments (MINK 1.1).

use std::path::{Path, PathBuf};
use std::process::Command;

const SAMPLE: &str = "/// Adds two numbers.
///
/// The result is `a + b`, and <b>this</b> is escaped & safe.
fn add(a: Int, b: Int) -> Int {
    return a + b;
}

fn undocumented(x: Int) -> Int {
    return x;
}

/// A helper that is not listed.
fn _hidden() -> Int {
    return 0;
}

/// A colour.
enum Colour {
    Red,
    Blue,
}

/// How many wheels a car has.
const WHEELS = 4;
";

fn scratch(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("mink_doc_{label}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn doc(args: &[&str], cwd: &Path) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_mink")).current_dir(cwd).arg("doc").args(args).output().unwrap();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn a_page_lists_public_items_with_signatures_and_escaped_documentation() {
    let work = scratch("pages");
    std::fs::write(work.join("sample.mink"), SAMPLE).unwrap();
    let (code, out, err) = doc(&["sample.mink", "--out", "pages"], &work);
    assert_eq!(code, 0, "{out}{err}");
    let page = std::fs::read_to_string(work.join("pages").join("sample.html")).unwrap();
    assert!(page.contains("<h1>sample.mink</h1>"), "{page}");
    assert!(page.contains("fn add(a: Int, b: Int) -&gt; Int"), "the signature is shown, escaped: {page}");
    assert!(page.contains("<p>Adds two numbers.</p>"), "{page}");
    assert!(page.contains("<code>a + b</code>"), "inline code: {page}");
    assert!(page.contains("&lt;b&gt;this&lt;/b&gt; is escaped &amp; safe"), "text is escaped: {page}");
    assert!(page.contains("enum Colour"), "{page}");
    assert!(page.contains("const WHEELS = 4"), "{page}");
    assert!(!page.contains("_hidden"), "a helper that starts with an underscore is not listed: {page}");
    assert!(page.contains("No documentation yet."), "an item with no comment says so: {page}");
    assert!(!page.contains("<script"), "no scripts: {page}");
    assert!(!page.contains("http://") && !page.contains("https://"), "no network references: {page}");
    let index = std::fs::read_to_string(work.join("pages").join("index.html")).unwrap();
    assert!(index.contains("sample.mink") && index.contains("4 public item(s), 3 documented"), "{index}");
    let _ = std::fs::remove_dir_all(work);
}

#[test]
fn two_runs_write_the_same_bytes_and_a_folder_is_searched() {
    let work = scratch("same");
    std::fs::create_dir_all(work.join("lib")).unwrap();
    std::fs::write(work.join("lib").join("a.mink"), SAMPLE).unwrap();
    std::fs::write(work.join("b.mink"), "/// Says hi.\nfn hi() -> Int {\n    return 1;\n}\n").unwrap();
    assert_eq!(doc(&[".", "--out", "one"], &work).0, 0);
    assert_eq!(doc(&[".", "--out", "two"], &work).0, 0);
    let mut names: Vec<String> = std::fs::read_dir(work.join("one")).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    assert_eq!(names, vec!["b.html", "index.html", "lib_a.html"]);
    for name in &names {
        assert_eq!(
            std::fs::read(work.join("one").join(name)).unwrap(),
            std::fs::read(work.join("two").join(name)).unwrap(),
            "{name} is the same in both runs"
        );
    }
    let _ = std::fs::remove_dir_all(work);
}

#[test]
fn check_fails_on_a_public_function_with_no_doc_comment_and_passes_when_all_have_one() {
    let work = scratch("check");
    std::fs::write(work.join("sample.mink"), SAMPLE).unwrap();
    let (code, _out, err) = doc(&["sample.mink", "--check"], &work);
    assert_eq!(code, 1, "{err}");
    assert!(err.contains("sample.mink:8: function 'undocumented' has no doc comment"), "{err}");
    assert!(!work.join("mink-doc").exists(), "--check writes nothing");
    std::fs::write(work.join("sample.mink"), "/// Fine.\nfn ok() -> Int {\n    return 1;\n}\n\nfn _private() -> Int {\n    return 2;\n}\n").unwrap();
    let (code, out, err) = doc(&["sample.mink", "--check"], &work);
    assert_eq!(code, 0, "{out}{err}");
    let _ = std::fs::remove_dir_all(work);
}

#[test]
fn bad_arguments_are_refused_with_the_usage() {
    let work = scratch("args");
    let (code, _o, err) = doc(&[], &work);
    assert_eq!(code, 2);
    assert!(err.contains("usage: mink doc"), "{err}");
    let (code, _o, err) = doc(&["--wrong"], &work);
    assert_eq!(code, 2, "{err}");
    let (code, _o, err) = doc(&["missing.mink"], &work);
    assert_eq!(code, 1);
    assert!(err.contains("does not exist"), "{err}");
    let _ = std::fs::remove_dir_all(work);
}
