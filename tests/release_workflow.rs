//! The release workflow. The repository has immutable releases, so files can be attached to a release only before it is
//! published: the release is made as a draft, every build uploads to it, and a last job publishes it.

fn workflow() -> String {
    std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/.github/workflows/release.yml")).unwrap()
}

/// The lines of one job under `jobs:`: from its `  name:` line up to the next line indented by exactly two spaces.
fn job(text: &str, name: &str) -> String {
    let header = format!("  {name}:");
    let mut lines = text.lines().skip_while(|line| line.trim_end() != header);
    let first = lines.next().unwrap_or_else(|| panic!("no job {name}"));
    let body: Vec<&str> = lines.take_while(|line| line.is_empty() || line.starts_with("   ")).collect();
    format!("{first}\n{}", body.join("\n"))
}

#[test]
fn the_release_is_a_draft_until_every_file_is_attached() {
    let text = workflow();
    let create = job(&text, "create-release");
    assert!(create.contains("gh release create") && create.contains("--draft"), "the release must start as a draft:\n{create}");
    let build = job(&text, "build");
    assert!(build.contains("needs: create-release") && build.contains("gh release upload"), "{build}");
    assert!(!build.contains("--draft=false"), "a build must not publish:\n{build}");
    let publish = job(&text, "publish");
    assert!(publish.contains("needs: build"), "publish waits for every build:\n{publish}");
    assert!(publish.contains("gh release edit") && publish.contains("--draft=false"), "{publish}");
}
