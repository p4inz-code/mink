//! `mod html`: building HTML with escaping and a small template (MINK 1.1). Builds and runs `examples/html_page`.

use std::path::PathBuf;
use std::process::Command;

#[test]
fn text_is_escaped_attributes_are_quoted_and_a_template_is_filled() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let built = Command::new(env!("CARGO_BIN_EXE_mink"))
        .current_dir(&root)
        .args(["build", "examples/html_page/main.mink"])
        .output()
        .unwrap();
    assert!(built.status.success(), "{}{}", String::from_utf8_lossy(&built.stdout), String::from_utf8_lossy(&built.stderr));
    let out = Command::new(root.join("examples").join("html_page").join("main.exe")).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "no leak: {}", String::from_utf8_lossy(&out.stdout));
    let text = String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n");
    let expected = "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>Fish &amp; Chips</title>\n</head>\n<body>\n\
<ul><li>Fish &amp; chips</li><li>&lt;b&gt;not bold&lt;/b&gt;</li></ul>\
<a href=\"/search?q=a&amp;b=&quot;c&quot;\"><span>Go</span></a>\n</body>\n</html>\n\n\
<h1>MINK</h1><p>MINK is a language.</p>\n";
    assert_eq!(text, expected);
}
