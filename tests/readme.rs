//! The README's comparison with other test selection tools: it names each tool with a link to that tool's own
//! documentation, and it never claims that testwise is the first such tool.

fn readme() -> String {
    std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/README.md")).unwrap()
}

fn section(text: &str, heading: &str) -> String {
    let start = text.find(&format!("\n## {heading}\n")).unwrap_or_else(|| panic!("no section '{heading}'"));
    let rest = &text[start + 1..];
    rest[..rest[3..].find("\n## ").map(|end| end + 3).unwrap_or(rest.len())].to_string()
}

#[test]
fn the_comparison_names_each_tool_with_its_own_documentation() {
    let text = section(&readme(), "How it compares");
    for (tool, source) in [
        ("Ekstazi", "https://github.com/gliga/ekstazi"),
        ("STARTS", "https://github.com/TestingResearchIllinois/starts"),
        ("Develocity Predictive Test Selection", "https://docs.develocity.ai/predictive-test-selection/"),
    ] {
        assert!(text.contains(&format!("[{tool}]({source})")), "{tool} is linked to its own documentation:\n{text}");
    }
    for column in ["Open source", "Build tools", "Runs locally", "Needs a server"] {
        assert!(text.contains(column), "the table has the column {column}");
    }
}

#[test]
fn the_readme_never_claims_testwise_is_the_first() {
    let text = readme().to_lowercase();
    for claim in ["the first tool", "first tool to", "the first test selection", "is the first", "first of its kind", "for the first time"] {
        assert!(!text.contains(claim), "the README must not say '{claim}'");
    }
    assert!(text.contains("not the first"), "it says plainly that test selection is an established idea");
}
