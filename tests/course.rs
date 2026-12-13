//! The course on the website (`docs/learn`) stays true: every complete program in it is run and must print
//! what is written under it, and every program shown as a mistake must fail with the code shown.
//!
//! A ```mink fence is a whole program. A ```mink file=name.mink fence is a module saved beside the next
//! program. The fence after a program is ```text (its output) or ```error (the code it fails with).

use std::path::PathBuf;
use std::process::Command;

struct Fence {
    info: String,
    body: String,
}

fn fences(text: &str) -> Vec<Fence> {
    let mut out: Vec<Fence> = Vec::new();
    let mut open: Option<Fence> = None;
    for line in text.lines() {
        match (&mut open, line.strip_prefix("```")) {
            (Some(_), Some(_)) => out.extend(open.take()),
            (None, Some(info)) => open = Some(Fence { info: info.trim().to_string(), body: String::new() }),
            (Some(fence), None) => {
                fence.body.push_str(line);
                fence.body.push('\n');
            }
            (None, None) => {}
        }
    }
    out
}

fn tidy(text: &str) -> String {
    text.lines().map(str::trim_end).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n")
}

#[test]
fn every_program_in_the_course_does_what_the_page_says() {
    let course = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("docs/learn");
    let mut chapters: Vec<PathBuf> = std::fs::read_dir(course).unwrap().map(|e| e.unwrap().path()).collect();
    chapters.sort();
    // The guide handed to coding agents is held to the same standard.
    chapters.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("docs/ai/MINK_AGENT_GUIDE.md"));
    let work = std::env::temp_dir().join(format!("mink-course-{}", std::process::id()));
    let mut problems = Vec::new();
    let mut ran = 0;
    for chapter in chapters {
        let name = chapter.file_stem().unwrap().to_string_lossy().into_owned();
        let parts = fences(&std::fs::read_to_string(&chapter).unwrap());
        let mut modules: Vec<(String, String)> = Vec::new();
        for (index, fence) in parts.iter().enumerate() {
            if let Some(file) = fence.info.strip_prefix("mink file=") {
                modules.push((file.to_string(), fence.body.clone()));
                continue;
            }
            if fence.info != "mink" {
                continue;
            }
            let expected = parts.get(index + 1).filter(|f| f.info == "text" || f.info == "error");
            let Some(expected) = expected else {
                problems.push(format!("{name} #{index}: no output or error shown under the program"));
                continue;
            };
            let dir = work.join(format!("{name}-{index}"));
            std::fs::create_dir_all(&dir).unwrap();
            for (file, body) in modules.drain(..) {
                std::fs::write(dir.join(file), body).unwrap();
            }
            std::fs::write(dir.join("main.mink"), &fence.body).unwrap();
            // The library is looked for under the working folder when it is not beside the compiler.
            std::fs::create_dir_all(dir.join("stdlib")).unwrap();
            for file in std::fs::read_dir(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("stdlib")).unwrap() {
                let file = file.unwrap().path();
                std::fs::copy(&file, dir.join("stdlib").join(file.file_name().unwrap())).unwrap();
            }
            let out = Command::new(env!("CARGO_BIN_EXE_mink"))
                .arg("run")
                .arg("main.mink")
                .current_dir(&dir)
                .env_remove("NoDefaultCurrentDirectoryInExePath")
                .output()
                .unwrap();
            ran += 1;
            let printed = String::from_utf8_lossy(&out.stdout).replace('\r', "");
            let errors = String::from_utf8_lossy(&out.stderr).replace('\r', "");
            if expected.info == "error" {
                let code = expected.body.trim();
                if out.status.success() || !errors.contains(code) {
                    problems.push(format!("{name} #{index}: expected {code}, got: {errors}{printed}"));
                }
            } else if !out.status.success() || tidy(&printed) != tidy(&expected.body) {
                problems.push(format!("{name} #{index}: printed [{printed}] stderr [{errors}]"));
            }
        }
    }
    let _ = std::fs::remove_dir_all(work);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    assert!(ran > 30, "only {ran} programs were found");
}
