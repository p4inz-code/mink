//! A module that marks anything `pub` keeps its other items to itself when they are named through the
//! module; a module with no `pub` stays fully visible, so older programs are not affected.

use std::process::Command;

fn check(name: &str, library: &str, program: &str) -> (bool, String) {
    let dir = std::env::temp_dir().join(format!("mink-private-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("shapes.mink"), library).unwrap();
    std::fs::write(dir.join("main.mink"), program).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mink")).arg("check").arg(dir.join("main.mink")).output().unwrap();
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    let _ = std::fs::remove_dir_all(dir);
    (out.status.success(), text)
}

const MARKED: &str = "pub fn area(n: Int) -> Int { return double(n); }\nfn double(n: Int) -> Int { return n * 2; }\n";
const UNMARKED: &str = "fn area(n: Int) -> Int { return double(n); }\nfn double(n: Int) -> Int { return n * 2; }\n";

#[test]
fn a_public_item_is_reachable_and_its_private_helper_still_works_inside() {
    let (ok, text) = check("public", MARKED, "mod shapes;\nfn main() -> Int { return shapes::area(0); }\n");
    assert!(ok, "{text}");
}

#[test]
fn naming_a_private_item_through_the_module_is_refused() {
    for (name, program) in [
        ("call", "mod shapes;\nfn main() -> Int { return shapes::double(0); }\n"),
        ("import", "mod shapes;\nuse shapes::double;\nfn main() -> Int { return 0; }\n"),
    ] {
        let (ok, text) = check(name, MARKED, program);
        assert!(!ok, "{name} was accepted");
        assert!(text.contains("is private to module `shapes`"), "{text}");
    }
}

#[test]
fn a_module_without_pub_behaves_as_before() {
    let (ok, text) = check("unmarked", UNMARKED, "mod shapes;\nuse shapes::area;\nfn main() -> Int { return shapes::double(0); }\n");
    assert!(ok, "{text}");
}
