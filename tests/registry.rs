//! Registry v1 end to end, offline: `mink pack` makes a package file, a registry folder (the same format as the public
//! index, read from `MINK_REGISTRY`) lists it, and `mink add <name>` downloads it, checks its SHA-256, unpacks it under
//! `.mink/registry`, declares it, and a program that uses it builds and runs. A wrong hash, an unknown name and a
//! version that does not exist are refused without leaving anything behind.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn mink(dir: &Path, registry: Option<&Path>, args: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_mink"));
    command.current_dir(dir).args(args);
    match registry {
        Some(path) => {
            command.env("MINK_REGISTRY", path);
        }
        None => {
            command.env_remove("MINK_REGISTRY");
        }
    }
    command.output().unwrap()
}

fn text(output: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr))
}

fn scratch(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("mink_registry_{label}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// A package folder whose `greeter_value` function returns `value`.
fn write_package(dir: &Path, version: &str, value: i64) {
    fs::create_dir_all(dir.join(".git")).unwrap();
    fs::write(dir.join("mink.toml"), format!("[package]\nname = \"greeter\"\nversion = \"{version}\"\n")).unwrap();
    fs::write(dir.join("greeter.mink"), format!("fn greeter_value() -> Int {{ return {value}; }}\n")).unwrap();
    fs::write(dir.join("README.md"), "A tiny package.\n").unwrap();
    fs::write(dir.join("greeter.exe"), "MZ not a source file").unwrap();
    fs::write(dir.join(".git").join("config"), "hidden").unwrap();
}

fn sha_of(output: &Output) -> String {
    text(output).lines().find_map(|l| l.strip_prefix("sha256: ")).unwrap_or("").trim().to_string()
}

fn index_json(entries: &[(&str, &str)]) -> String {
    let versions: Vec<String> = entries
        .iter()
        .map(|(version, sha)| format!("\"{version}\": {{ \"file\": \"greeter-{version}.minkpkg\", \"sha256\": \"{sha}\" }}"))
        .collect();
    format!(
        "{{ \"format\": 1, \"packages\": {{ \"greeter\": {{ \"description\": \"says hello for tests\", \"versions\": {{ {} }} }} }} }}",
        versions.join(", ")
    )
}

fn project(dir: &Path) {
    fs::write(dir.join("mink.toml"), "[package]\nname = \"app\"\nversion = \"0.1.0\"\n").unwrap();
    fs::write(dir.join("main.mink"), "mod greeter;\nfn main() -> Int {\n    rt_print_int(greeter_value());\n    return 0;\n}\n").unwrap();
}

#[test]
fn pack_then_add_from_a_registry_folder_checks_the_hash_and_builds() {
    let root = scratch("flow");
    let (v12, v13) = (root.join("greeter12"), root.join("greeter13"));
    fs::create_dir_all(&v12).unwrap();
    fs::create_dir_all(&v13).unwrap();
    write_package(&v12, "1.2.0", 42);
    write_package(&v13, "1.3.0", 43);

    let packed12 = mink(&v12, None, &["pack"]);
    assert!(packed12.status.success(), "{}", text(&packed12));
    let packed13 = mink(&v13, None, &["pack", "."]);
    assert!(packed13.status.success(), "{}", text(&packed13));
    let (sha12, sha13) = (sha_of(&packed12), sha_of(&packed13));
    assert_eq!(sha12.len(), 64, "{}", text(&packed12));
    let file12 = v12.join("dist").join("greeter-1.2.0.minkpkg");
    let bytes = fs::read(&file12).unwrap();
    let body = String::from_utf8_lossy(&bytes).into_owned();
    assert!(body.starts_with("MINKPKG1\n"));
    assert!(body.contains("mink.toml") && body.contains("greeter.mink") && body.contains("README.md"));
    assert!(!body.contains("greeter.exe") && !body.contains(".git"), "programs and hidden folders are left out");

    // The registry folder: the two package files and an index.
    let registry = root.join("registry");
    fs::create_dir_all(&registry).unwrap();
    fs::copy(&file12, registry.join("greeter-1.2.0.minkpkg")).unwrap();
    fs::copy(v13.join("dist").join("greeter-1.3.0.minkpkg"), registry.join("greeter-1.3.0.minkpkg")).unwrap();
    fs::write(registry.join("index.json"), index_json(&[("1.2.0", &sha12), ("1.3.0", &sha13)])).unwrap();

    let found = mink(&root, Some(&registry), &["search", "hello"]);
    assert!(found.status.success() && text(&found).contains("greeter 1.3.0"), "{}", text(&found));
    let none = mink(&root, Some(&registry), &["search", "zzzz"]);
    assert!(text(&none).contains("nothing matches"), "{}", text(&none));

    // Newest by default.
    let app = root.join("app");
    fs::create_dir_all(&app).unwrap();
    project(&app);
    let added = mink(&app, Some(&registry), &["add", "greeter"]);
    assert!(added.status.success(), "{}", text(&added));
    assert!(text(&added).contains("downloaded greeter 1.3.0"), "{}", text(&added));
    let manifest = fs::read_to_string(app.join("mink.toml")).unwrap();
    assert!(manifest.contains("greeter = \"^1.3.0\""), "{manifest}");
    assert!(manifest.contains("registry = \".mink/registry\""), "{manifest}");
    assert!(app.join(".mink/registry/greeter/1.3.0/greeter.mink").is_file());
    assert!(!app.join(".mink/registry/greeter/1.3.0/greeter.exe").exists());
    let run = mink(&app, Some(&registry), &["run", "main.mink"]);
    assert!(run.status.success() && text(&run).contains("43"), "{}", text(&run));

    // An exact older version in a second project.
    let old = root.join("old");
    fs::create_dir_all(&old).unwrap();
    project(&old);
    let added = mink(&old, Some(&registry), &["add", "greeter", "--version", "=1.2.0"]);
    assert!(added.status.success(), "{}", text(&added));
    assert!(text(&added).contains("downloaded greeter 1.2.0"), "{}", text(&added));
    let run = mink(&old, Some(&registry), &["run", "main.mink"]);
    assert!(run.status.success() && text(&run).contains("42"), "{}", text(&run));

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_wrong_hash_an_unknown_name_and_a_missing_version_leave_nothing_behind() {
    let root = scratch("refuse");
    let pkg = root.join("greeter");
    fs::create_dir_all(&pkg).unwrap();
    write_package(&pkg, "1.2.0", 42);
    let packed = mink(&pkg, None, &["pack"]);
    assert!(packed.status.success(), "{}", text(&packed));
    let registry = root.join("registry");
    fs::create_dir_all(&registry).unwrap();
    fs::copy(pkg.join("dist").join("greeter-1.2.0.minkpkg"), registry.join("greeter-1.2.0.minkpkg")).unwrap();
    let wrong = "0".repeat(64);
    fs::write(registry.join("index.json"), index_json(&[("1.2.0", &wrong)])).unwrap();

    let app = root.join("app");
    fs::create_dir_all(&app).unwrap();
    project(&app);
    let before = fs::read_to_string(app.join("mink.toml")).unwrap();

    let tampered = mink(&app, Some(&registry), &["add", "greeter"]);
    assert!(!tampered.status.success());
    assert!(text(&tampered).contains("does not match the registry's SHA-256"), "{}", text(&tampered));
    assert!(!app.join(".mink/registry").exists(), "nothing was unpacked");
    assert_eq!(fs::read_to_string(app.join("mink.toml")).unwrap(), before, "the manifest is untouched");

    // Fix the hash; now an unknown name and an unsatisfiable version.
    fs::write(registry.join("index.json"), index_json(&[("1.2.0", &sha_of(&packed))])).unwrap();
    let unknown = mink(&app, Some(&registry), &["add", "nothing-here"]);
    assert!(!unknown.status.success());
    assert!(text(&unknown).contains("no package named 'nothing-here'"), "{}", text(&unknown));
    let missing = mink(&app, Some(&registry), &["add", "greeter", "--version", "9.0.0"]);
    assert!(!missing.status.success());
    assert!(text(&missing).contains("no version of 'greeter' matches"), "{}", text(&missing));
    assert_eq!(fs::read_to_string(app.join("mink.toml")).unwrap(), before);

    // A package file that lies about its own name is refused even with a right hash.
    let liar = root.join("liar");
    fs::create_dir_all(&liar).unwrap();
    write_package(&liar, "1.2.0", 1);
    fs::write(liar.join("mink.toml"), "[package]\nname = \"other\"\nversion = \"1.2.0\"\n").unwrap();
    fs::write(liar.join("other.mink"), "fn other() {}\n").unwrap();
    let lied = mink(&liar, None, &["pack"]);
    assert!(lied.status.success(), "{}", text(&lied));
    let liar_file = liar.join("dist").join("other-1.2.0.minkpkg");
    fs::copy(&liar_file, registry.join("greeter-1.2.0.minkpkg")).unwrap();
    fs::write(registry.join("index.json"), index_json(&[("1.2.0", &sha_of(&lied))])).unwrap();
    let refused = mink(&app, Some(&registry), &["add", "greeter"]);
    assert!(!refused.status.success());
    assert!(text(&refused).contains("says it is other 1.2.0"), "{}", text(&refused));
    assert!(!app.join(".mink/registry").exists());

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn pack_needs_a_manifest_and_the_entry_file() {
    let root = scratch("pack");
    let none = mink(&root, None, &["pack"]);
    assert!(!none.status.success());
    fs::write(root.join("mink.toml"), "[package]\nname = \"thing\"\nversion = \"0.1.0\"\n").unwrap();
    let missing = mink(&root, None, &["pack"]);
    assert!(!missing.status.success());
    assert!(text(&missing).contains("needs its entry file 'thing.mink'"), "{}", text(&missing));
    let _ = fs::remove_dir_all(&root);
}
