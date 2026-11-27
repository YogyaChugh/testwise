//! Reads the XML files Gradle writes for each test class.

use crate::results::{CaseResult, CaseStatus, ClassResult};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

const MAX_OUTPUT: usize = 20_000;

/// Every `TEST-*.xml` in `dir`, by test class name. A class with no file has no entry.
pub fn read_directory(dir: &Path) -> BTreeMap<String, ClassResult> {
    let mut results = BTreeMap::new();
    let Ok(entries) = fs::read_dir(dir) else { return results };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with("TEST-") && name.ends_with(".xml") {
            if let Some(result) = fs::read_to_string(entry.path()).ok().and_then(|text| parse(&text)) {
                results.insert(result.test_class.clone(), result);
            }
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

    #[test]
    fn broken_xml_gives_nothing_rather_than_a_pass() {
        assert!(parse("<testsuite").is_none());
    }
}
