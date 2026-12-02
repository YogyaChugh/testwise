//! The fingerprint of a test: the same for the same code, new when anything the test touches changes, and cheap to work out
//! again when little has changed.

mod common;

use common::Fixture;
use std::fs;
use std::time::{Duration, UNIX_EPOCH};
use testwise::config::ProjectConfig;
use testwise::fingerprint::Fingerprinter;

fn set_time(path: &std::path::Path, seconds: u64) {
    fs::File::options().write(true).open(path).unwrap().set_modified(UNIX_EPOCH + Duration::from_secs(seconds)).unwrap();
}

#[test]
fn a_resource_is_read_again_only_when_its_size_or_time_changed() {
    let fixture = Fixture::new();
    let resource = fixture.root.join("core/src/main/resources/sample/core/discounts.properties");
    let original = fs::read_to_string(&resource).unwrap();
    set_time(&resource, 1_600_000_000);
    let (model, index) = fixture.build();
    let config = ProjectConfig::default();
    let cache = fixture.home.dir.join("file-hashes.json");
    let pricing = index.tests.iter().find(|t| t.name.ends_with("PricingTest")).unwrap();

    let first = Fingerprinter::new(&model, &index, &config).with_hash_cache(cache.clone());
    let before = first.fingerprint(pricing);
    assert_eq!(before, first.fingerprint(pricing), "the same test, the same fingerprint");
    first.save_hash_cache();

    // Other contents of the same size, and the same time: the remembered hash stands, so the file was not read. This is
    // the bargain every build tool makes, and the one testwise already makes to find the changed files.
    let same_size: String = original.chars().map(|c| if c.is_ascii_digit() { if c == '9' { '8' } else { '9' } } else { c }).collect();
    assert_ne!(same_size, original, "the resource has a digit to change");
    fs::write(&resource, &same_size).unwrap();
    set_time(&resource, 1_600_000_000);
    assert_eq!(Fingerprinter::new(&model, &index, &config).with_hash_cache(cache.clone()).fingerprint(pricing), before, "an unchanged file is not read again");

    // A new time: read again, and the new contents give a new fingerprint.
    set_time(&resource, 1_600_000_100);
    let after = Fingerprinter::new(&model, &index, &config).with_hash_cache(cache.clone()).fingerprint(pricing);
    assert_ne!(after, before, "a changed resource changes the fingerprint");
    // Without the remembered hashes the contents decide, whatever the time says.
    assert_eq!(Fingerprinter::new(&model, &index, &config).fingerprint(pricing), after);
}
