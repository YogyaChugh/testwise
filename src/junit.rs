//! Reads the XML files Gradle writes for each test class.

use crate::results::{CaseResult, CaseStatus, ClassResult};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::time::SystemTime;

const MAX_OUTPUT: usize = 20_000;

/// Every `TEST-*.xml` in `dir` written at `not_before` or later (none given: any), by test class name. A class with no file
/// has no entry; a leftover file from an earlier run is no result, so it can never be read as a pass. The file of a nested class
/// (`Outer$Inner`, JUnit 5's `@Nested`) is part of its outermost class: its cases are added to that class as `Inner > case`.
pub fn read_directory(dir: &Path, not_before: Option<SystemTime>) -> BTreeMap<String, ClassResult> {
    let mut results: BTreeMap<String, ClassResult> = BTreeMap::new();
    let Ok(entries) = fs::read_dir(dir) else { return results };
    let mut files: Vec<_> = entries.flatten().map(|entry| entry.path()).collect();
    files.sort();
    for path in files {
        let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        if !(name.starts_with("TEST-") && name.ends_with(".xml")) {
            continue;
        }
        let written = fs::metadata(&path).and_then(|metadata| metadata.modified());
        if not_before.is_some_and(|start| written.map_or(true, |written| written < start)) {
            continue;
        }
        let Some(result) = fs::read_to_string(&path).ok().and_then(|text| parse(&text)) else { continue };
        let (outer, label) = match result.test_class.split_once('$') {
            Some((outer, nested)) => (outer.to_string(), Some(nested.replace('$', " > "))),
            None => (result.test_class.clone(), None),
        };
        let target = results.entry(outer.clone()).or_insert_with(|| ClassResult { test_class: outer, cases: Vec::new(), flaky_cases: Vec::new() });
        match label {
            Some(label) => target.cases.extend(result.cases.into_iter().map(|case| CaseResult { name: format!("{label} > {}", case.name), ..case })),
            None => target.cases.extend(result.cases),
        }
    }
    results
}

pub fn parse(xml: &str) -> Option<ClassResult> {
    let document = roxmltree::Document::parse(xml).ok()?;
    let suite = document.root_element();
    let test_class = suite.attribute("name")?.to_string();
    let cases = suite.children().filter(|node| node.has_tag_name("testcase")).map(|node| to_case(&node)).collect();
    Some(ClassResult { test_class, cases, flaky_cases: Vec::new() })
}

fn to_case(node: &roxmltree::Node) -> CaseResult {
    let child = |tag: &str| node.children().find(|c| c.has_tag_name(tag));
    let failure = child("failure").or_else(|| child("error"));
    let status = if failure.is_some() {
        CaseStatus::Failed
    } else if child("skipped").is_some() {
        CaseStatus::Skipped
    } else {
        CaseStatus::Passed
    };
    let output: Vec<String> = ["system-out", "system-err"]
        .iter()
        .filter_map(|tag| child(tag))
        .map(|n| n.text().unwrap_or("").trim_matches('\n').to_string())
        .collect();
    let output: String = output.join("\n").chars().take(MAX_OUTPUT).collect();
    CaseResult {
        name: node.attribute("name").unwrap_or("").to_string(),
        status,
        time_ms: (node.attribute("time").and_then(|t| t.parse::<f64>().ok()).unwrap_or(0.0) * 1000.0) as u64,
        message: failure.and_then(clean_message),
        stack: failure.map(|f| f.text().unwrap_or("").trim().to_string()),
        output,
    }
}

/// Gradle writes the exception class in front of the message (`org.opentest4j.AssertionFailedError: expected ...`). People want the message.
fn clean_message(failure: roxmltree::Node) -> Option<String> {
    let message = failure.attribute("message").filter(|m| !m.is_empty())?;
    let prefix = failure.attribute("type").map(|kind| format!("{kind}: "));
    let trimmed = prefix.and_then(|p| message.strip_prefix(p.as_str())).unwrap_or(message);
    Some(trimmed.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<testsuite name="sample.core.PricingTest" tests="3" skipped="1" failures="1" errors="0" timestamp="2026-11-27T10:00:00" hostname="h" time="0.05">
  <properties/>
  <testcase name="taxIsAdded()" classname="sample.core.PricingTest" time="0.012"/>
  <testcase name="totalMultiplies()" classname="sample.core.PricingTest" time="0.003">
    <failure message="org.opentest4j.AssertionFailedError: expected: &lt;900&gt; but was: &lt;750&gt;" type="org.opentest4j.AssertionFailedError">org.opentest4j.AssertionFailedError: expected
	at sample.core.PricingTest.totalMultiplies(PricingTest.kt:16)</failure>
    <system-out><![CDATA[computing total
]]></system-out>
  </testcase>
  <testcase name="later()" classname="sample.core.PricingTest" time="0"><skipped/></testcase>
</testsuite>"#;

    #[test]
    fn reads_passed_failed_and_skipped_cases() {
        let result = parse(XML).unwrap();
        assert_eq!(result.test_class, "sample.core.PricingTest");
        let statuses: Vec<CaseStatus> = result.cases.iter().map(|c| c.status).collect();
        assert_eq!(statuses, vec![CaseStatus::Passed, CaseStatus::Failed, CaseStatus::Skipped]);
        assert_eq!(result.cases[1].message.as_deref(), Some("expected: <900> but was: <750>"));
        assert!(result.cases[1].stack.as_deref().unwrap().contains("PricingTest.kt:16"));
        assert_eq!(result.cases[1].output, "computing total");
        assert_eq!(result.cases[0].time_ms, 12);
    }

    fn suite(name: &str, case: &str, failing: bool) -> String {
        let failure = if failing { r#"<failure message="boom" type="java.lang.AssertionError">trace</failure>"# } else { "" };
        format!(r#"<testsuite name="{name}" tests="1" failures="0" errors="0" time="0.01"><testcase name="{case}" classname="{name}" time="0.001">{failure}</testcase></testsuite>"#)
    }

    #[test]
    fn a_nested_class_is_reported_under_its_outermost_class() {
        let dir = std::env::temp_dir().join(format!("testwise-junit-nested-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("TEST-sample.OuterTest$Inner.xml"), suite("sample.OuterTest$Inner", "works()", false)).unwrap();
        fs::write(dir.join("TEST-sample.OuterTest$Inner$Deep.xml"), suite("sample.OuterTest$Inner$Deep", "breaks()", true)).unwrap();
        fs::write(dir.join("TEST-sample.OtherTest.xml"), suite("sample.OtherTest", "plain()", false)).unwrap();
        let results = read_directory(&dir, None);
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(results.keys().cloned().collect::<Vec<_>>(), vec!["sample.OtherTest", "sample.OuterTest"]);
        let outer = &results["sample.OuterTest"];
        let mut names: Vec<&str> = outer.cases.iter().map(|c| c.name.as_str()).collect();
        names.sort();
        assert_eq!(names, vec!["Inner > Deep > breaks()", "Inner > works()"]);
        assert!(outer.failed(), "a failure in a nested class fails the class around it");
        assert!(!results["sample.OtherTest"].failed());
    }

    #[test]
    fn a_result_file_older_than_the_run_is_no_result() {
        let dir = std::env::temp_dir().join(format!("testwise-junit-stale-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("TEST-sample.OldTest.xml"), suite("sample.OldTest", "left over()", false)).unwrap();
        let after_it = SystemTime::now() + std::time::Duration::from_secs(60);
        let results = read_directory(&dir, Some(after_it));
        let any_time = read_directory(&dir, None);
        let _ = fs::remove_dir_all(&dir);
        assert!(results.is_empty(), "a leftover file must not turn into a pass: {results:?}");
        assert_eq!(any_time.len(), 1);
    }

    #[test]
    fn broken_xml_gives_nothing_rather_than_a_pass() {
        assert!(parse("<testsuite").is_none());
    }
}
