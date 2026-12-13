//! `mink doc`: documentation pages from doc comments.
//!
//! ```text
//! mink doc <path> [--out <folder>] [--check]
//! ```
//!
//! `<path>` is a `.mink` file or a folder searched for `.mink` files. For every file it lists the functions, structs,
//! enums and constants with their signatures and the doc comment above them (the `///` lines directly above the
//! declaration). The output is plain HTML with no scripts and no network access, and two runs on the same source write
//! the same bytes. `--check` writes nothing and fails when a public function (one whose name does not start with `_`) has
//! no doc comment.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// The usage text of `mink doc`.
pub const USAGE: &str = "usage: mink doc <path> [--out <folder>] [--check]

  <path>          a .mink file, or a folder searched for .mink files
  --out <folder>  where the pages go (default: ./mink-doc)
  --check         write nothing; fail if a public function has no doc comment";

/// What kind of declaration an entry documents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// `fn`.
    Function,
    /// `struct`.
    Struct,
    /// `enum`.
    Enum,
    /// `const`.
    Constant,
}

impl Kind {
    fn word(self) -> &'static str {
        match self {
            Kind::Function => "function",
            Kind::Struct => "struct",
            Kind::Enum => "enum",
            Kind::Constant => "constant",
        }
    }
}

/// One documented declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Its kind.
    pub kind: Kind,
    /// Its name.
    pub name: String,
    /// The declaration up to the opening brace or the semicolon.
    pub signature: String,
    /// The doc comment lines with the `///` and one space removed.
    pub doc: Vec<String>,
    /// The line number (1 is the first).
    pub line: usize,
}

impl Entry {
    /// Whether the name starts with `_`: a helper, not part of what the file offers.
    pub fn is_private(&self) -> bool {
        self.name.starts_with('_')
    }
}

fn strip_visibility(line: &str) -> &str {
    line.strip_prefix("pub ").unwrap_or(line)
}

/// Reads the declarations of a source text.
pub fn entries_of(source: &str) -> Vec<Entry> {
    let mut out = Vec::new();
    let mut doc: Vec<String> = Vec::new();
    for (index, raw) in source.lines().enumerate() {
        let line = raw.trim_end();
        if let Some(rest) = line.trim_start().strip_prefix("///") {
            doc.push(rest.strip_prefix(' ').unwrap_or(rest).to_string());
            continue;
        }
        // Declarations start at the left edge.
        let head = strip_visibility(line);
        let kind = if head.starts_with("fn ") {
            Some((Kind::Function, "fn "))
        } else if head.starts_with("struct ") {
            Some((Kind::Struct, "struct "))
        } else if head.starts_with("enum ") {
            Some((Kind::Enum, "enum "))
        } else if head.starts_with("const ") {
            Some((Kind::Constant, "const "))
        } else {
            None
        };
        if let Some((kind, prefix)) = kind {
            let after = &head[prefix.len()..];
            let name: String = after.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
            if !name.is_empty() {
                let mut signature = head.to_string();
                if let Some(at) = signature.find('{') {
                    signature.truncate(at);
                }
                let signature = signature.trim_end().trim_end_matches(';').trim_end().to_string();
                out.push(Entry { kind, name, signature, doc: std::mem::take(&mut doc), line: index + 1 });
                continue;
            }
        }
        // A blank line or any other line ends a doc comment block that is not followed by a declaration.
        doc.clear();
    }
    out
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            other => out.push(other),
        }
    }
    out
}

/// Inline `code` between backticks.
fn inline(text: &str) -> String {
    let mut out = String::new();
    let mut open = false;
    for part in text.split('`') {
        if open {
            out.push_str("<code>");
            out.push_str(&escape(part));
            out.push_str("</code>");
        } else {
            out.push_str(&escape(part));
        }
        open = !open;
    }
    out
}

fn doc_html(doc: &[String]) -> String {
    let mut out = String::new();
    let mut paragraph: Vec<&str> = Vec::new();
    let flush = |paragraph: &mut Vec<&str>, out: &mut String| {
        if !paragraph.is_empty() {
            out.push_str("<p>");
            out.push_str(&inline(&paragraph.join(" ")));
            out.push_str("</p>\n");
            paragraph.clear();
        }
    };
    for line in doc {
        if line.trim().is_empty() {
            flush(&mut paragraph, &mut out);
        } else {
            paragraph.push(line.trim());
        }
    }
    flush(&mut paragraph, &mut out);
    out
}

const STYLE: &str = "body{margin:0;background:#000;color:#edebe2;font:17px/1.6 system-ui,sans-serif}\
main{max-width:52rem;margin:0 auto;padding:2rem 1.2rem 4rem}a{color:#4fd1d6}\
h1{font-size:1.8rem;margin:0 0 .3rem}h2{font-size:1.15rem;margin:2.2rem 0 .3rem;border-top:1px solid #2a2a26;padding-top:1rem}\
pre{margin:.4rem 0;padding:.7rem .9rem;border:1px solid #46463f;background:#0c0c0a;overflow-x:auto;font:14px/1.5 ui-monospace,Consolas,monospace}\
code{font:14px ui-monospace,Consolas,monospace}.kind{color:#7d7b70;font-size:.85rem;text-transform:uppercase;letter-spacing:.08em}\
footer{margin-top:3rem;color:#7d7b70;font-size:.9rem}";

fn page(title: &str, body: &str) -> String {
    format!(
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>{}</title>\n<style>{}</style>\n</head>\n<body>\n<main>\n{}<footer>Written by mink doc {}.</footer>\n</main>\n</body>\n</html>\n",
        escape(title),
        STYLE,
        body,
        env!("CARGO_PKG_VERSION")
    )
}

fn anchor(entry: &Entry) -> String {
    format!("{}-{}", entry.kind.word(), entry.name)
}

/// The page for one source file.
pub fn file_page(name: &str, entries: &[Entry]) -> String {
    let mut body = format!("<p><a href=\"index.html\">All files</a></p>\n<h1>{}</h1>\n", escape(name));
    let public: Vec<&Entry> = entries.iter().filter(|e| !e.is_private()).collect();
    if public.is_empty() {
        body.push_str("<p>Nothing public is declared in this file.</p>\n");
    }
    for entry in public {
        body.push_str(&format!(
            "<h2 id=\"{}\"><span class=\"kind\">{}</span> {}</h2>\n<pre>{}</pre>\n{}",
            escape(&anchor(entry)),
            entry.kind.word(),
            escape(&entry.name),
            escape(&entry.signature),
            doc_html(&entry.doc)
        ));
        if entry.doc.is_empty() {
            body.push_str("<p><em>No documentation yet.</em></p>\n");
        }
    }
    page(name, &body)
}

/// The index page.
pub fn index_page(files: &[(String, usize, usize)]) -> String {
    let mut body = String::from("<h1>Documentation</h1>\n<ul>\n");
    for (name, total, documented) in files {
        body.push_str(&format!(
            "<li><a href=\"{}\">{}</a>: {} public item(s), {} documented</li>\n",
            escape(&page_name(name)),
            escape(name),
            total,
            documented
        ));
    }
    body.push_str("</ul>\n");
    page("Documentation", &body)
}

/// `dir/file.mink` becomes `dir_file.html`.
fn page_name(name: &str) -> String {
    let stem = name.trim_end_matches(".mink");
    let mut out: String = stem.chars().map(|c| if c.is_alphanumeric() || c == '-' { c } else { '_' }).collect();
    out.push_str(".html");
    out
}

fn collect(path: &Path, base: &Path, out: &mut Vec<(String, PathBuf)>) -> Result<(), String> {
    if path.is_dir() {
        let mut children: Vec<PathBuf> = fs::read_dir(path)
            .map_err(|e| format!("{}: {e}", path.display()))?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .collect();
        children.sort();
        for child in children {
            let name = child.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if child.is_dir() && (name.starts_with('.') || name == "target" || name == "mink-doc") {
                continue;
            }
            collect(&child, base, out)?;
        }
    } else if path.extension().is_some_and(|e| e == "mink") {
        let relative = path.strip_prefix(base).unwrap_or(path);
        out.push((relative.to_string_lossy().replace('\\', "/"), path.to_path_buf()));
    }
    Ok(())
}

/// Entry point of `mink doc`.
pub fn main(args: &[String]) -> ExitCode {
    let mut path: Option<PathBuf> = None;
    let mut out_dir = PathBuf::from("mink-doc");
    let mut check = false;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--help" | "-h" => {
                println!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            "--check" => check = true,
            "--out" => {
                index += 1;
                match args.get(index) {
                    Some(value) => out_dir = PathBuf::from(value),
                    None => {
                        eprintln!("mink: error: missing value after '--out'\n{USAGE}");
                        return ExitCode::from(2);
                    }
                }
            }
            other if other.starts_with('-') => {
                eprintln!("mink: error: unknown option '{other}' for 'doc'\n{USAGE}");
                return ExitCode::from(2);
            }
            other => {
                if path.is_some() {
                    eprintln!("mink: error: unexpected argument '{other}' for 'doc'\n{USAGE}");
                    return ExitCode::from(2);
                }
                path = Some(PathBuf::from(other));
            }
        }
        index += 1;
    }
    let Some(path) = path else {
        eprintln!("mink: error: missing path for 'doc'\n{USAGE}");
        return ExitCode::from(2);
    };
    if !path.exists() {
        eprintln!("mink: error: '{}' does not exist", path.display());
        return ExitCode::from(1);
    }
    let base = if path.is_dir() { path.clone() } else { path.parent().map(Path::to_path_buf).unwrap_or_default() };
    let mut files = Vec::new();
    if let Err(why) = collect(&path, &base, &mut files) {
        eprintln!("mink: error: {why}");
        return ExitCode::from(1);
    }
    if files.is_empty() {
        eprintln!("mink: error: no .mink files found in '{}'", path.display());
        return ExitCode::from(1);
    }

    let mut missing = Vec::new();
    let mut summary = Vec::new();
    let mut pages = Vec::new();
    for (name, file) in &files {
        let source = match fs::read_to_string(file) {
            Ok(text) => text,
            Err(e) => {
                eprintln!("mink: error: {}: {e}", file.display());
                return ExitCode::from(1);
            }
        };
        let entries = entries_of(&source);
        let public: Vec<&Entry> = entries.iter().filter(|e| !e.is_private()).collect();
        let documented = public.iter().filter(|e| !e.doc.is_empty()).count();
        for e in &public {
            if e.kind == Kind::Function && e.doc.is_empty() {
                missing.push(format!("{name}:{}: function '{}' has no doc comment", e.line, e.name));
            }
        }
        summary.push((name.clone(), public.len(), documented));
        pages.push((page_name(name), file_page(name, &entries)));
    }
    if check {
        if missing.is_empty() {
            println!("every public function has a doc comment ({} file(s))", files.len());
            return ExitCode::SUCCESS;
        }
        for line in &missing {
            eprintln!("{line}");
        }
        eprintln!("mink: {} public function(s) without a doc comment", missing.len());
        return ExitCode::from(1);
    }
    if let Err(e) = fs::create_dir_all(&out_dir) {
        eprintln!("mink: error: {}: {e}", out_dir.display());
        return ExitCode::from(1);
    }
    let mut write = |name: &str, text: &str| -> Result<(), String> {
        fs::write(out_dir.join(name), text).map_err(|e| format!("{}: {e}", out_dir.join(name).display()))
    };
    if let Err(why) = write("index.html", &index_page(&summary)) {
        eprintln!("mink: error: {why}");
        return ExitCode::from(1);
    }
    for (name, text) in &pages {
        if let Err(why) = write(name, text) {
            eprintln!("mink: error: {why}");
            return ExitCode::from(1);
        }
    }
    println!("wrote {} page(s) to {}", pages.len() + 1, out_dir.display());
    ExitCode::SUCCESS
}
