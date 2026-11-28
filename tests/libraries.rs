//! A library on the classpath whose contents change while its file name stays the same: a `-SNAPSHOT` dependency, a local
//! jar with a fixed name, a file replaced in place. The stored passes of the tests that use it must not be served.

mod common;

use common::Fixture;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// A JDK tool (`javac`, `jar`) of the JDK the tests run Gradle with: the one under `JAVA_HOME`, or the one on the path.
fn jdk_tool(name: &str) -> PathBuf {
    let program = if cfg!(windows) { format!("{name}.exe") } else { name.to_string() };
    match std::env::var_os("JAVA_HOME").filter(|home| !home.is_empty()) {
        Some(home) if Path::new(&home).join("bin").join(&program).exists() => Path::new(&home).join("bin").join(program),
        _ => PathBuf::from(program),
    }
}

/// Writes `jar`: one class, `lib.Greeting`, whose `text()` returns `text`.
fn build_library(jar: &Path, text: &str) {
    let work = jar.with_extension("work");
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(work.join("src/lib")).unwrap();
    fs::write(work.join("src/lib/Greeting.java"), format!("package lib;\n\npublic class Greeting {{\n    public static String text() {{ return \"{text}\"; }}\n}}\n")).unwrap();
    let run = |command: &mut Command| {
        let output = command.output().unwrap_or_else(|e| panic!("could not start {command:?}: {e}"));
        assert!(output.status.success(), "{command:?}: {}", String::from_utf8_lossy(&output.stderr));
    };
    run(Command::new(jdk_tool("javac")).args(["--release", "17", "-d"]).arg(work.join("classes")).arg(work.join("src/lib/Greeting.java")));
    fs::create_dir_all(jar.parent().unwrap()).unwrap();
    let _ = fs::remove_file(jar);
    // A fixed time in the entries, so the same source gives the same bytes.
    run(Command::new(jdk_tool("jar")).args(["--create", "--date", "2020-01-01T00:00:02Z", "--file"]).arg(jar).arg("-C").arg(work.join("classes")).arg("."));
    let _ = fs::remove_dir_all(&work);
}

#[test]
fn a_library_replaced_under_the_same_name_runs_its_tests_again() {
    let fixture = Fixture::of("local-jar");
    let jar = fixture.root.parent().unwrap().join("libs/greeting.jar");
    build_library(&jar, "hello");

    let (text, code) = fixture.testwise(&["test", "--no-daemon"]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("1 passed, 0 failed"), "{text}");
    let (text, code) = fixture.testwise(&["test", "--no-daemon"]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("ran 0 test classes"), "nothing changed, so the stored pass is served:\n{text}");

    // Other contents under the same name, outside the project: no changed file points to it, only the fingerprint can.
    build_library(&jar, "goodbye");
    let (text, code) = fixture.testwise(&["test", "--no-daemon"]);
    assert_eq!(code, 1, "the old pass must not be served for a library that changed:\n{text}");
    assert!(text.contains("ran 1 test class"), "{text}");
    assert!(text.contains("FAILED  GreetingTest > theLibraryGreets()"), "{text}");
    assert!(text.contains("expected: <hello> but was: <goodbye>"), "{text}");

    // And back: the same contents give the fingerprint of the first run, whose pass is stored.
    build_library(&jar, "hello");
    let (text, code) = fixture.testwise(&["test", "--no-daemon"]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("ran 0 test classes"), "{text}");
}
