//! The fixture projects themselves: each one must start on every system the tests run on.

use std::process::Command;

#[test]
fn every_fixture_wrapper_is_executable_in_git() {
    // A fixture added on Windows gets a gradlew without the executable bit, which Windows does not need and Linux and macOS
    // refuse to start ("Permission denied"). Git keeps the bit, so it is checked there, on any system.
    let root = env!("CARGO_MANIFEST_DIR");
    let output = match Command::new("git").args(["ls-files", "-s", "--", "tests/fixtures/*/gradlew"]).current_dir(root).output() {
        Ok(output) if output.status.success() => output,
        _ => {
            eprintln!("not a git checkout; the modes cannot be checked here");
            return;
        }
    };
    let listing = String::from_utf8_lossy(&output.stdout);
    let fixtures: Vec<String> = std::fs::read_dir(format!("{root}/tests/fixtures"))
        .unwrap()
        .flatten()
        .filter(|entry| entry.path().join("gradlew").is_file())
        .map(|entry| entry.file_name().to_string_lossy().to_string())
        .collect();
    assert!(!fixtures.is_empty());
    for fixture in fixtures {
        let path = format!("tests/fixtures/{fixture}/gradlew");
        let line = listing.lines().find(|line| line.ends_with(&format!("\t{path}"))).unwrap_or_else(|| panic!("{path} is not in git"));
        assert!(line.starts_with("100755 "), "{path} must be executable in git (git update-index --chmod=+x {path}): {line}");
    }
}
