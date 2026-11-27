//! The two settings files: `testwise.toml` in a project, and `config.toml` in the testwise home.

use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::Path;

/// What a project says in its own `testwise.toml`:
///
/// ```toml
/// [edges]
/// "src/main/kotlin/foo/Plugin.kt" = ["FooTest", "BarTest"]
///
/// [full-run]
/// every = 20
/// ```
///
/// `edges` adds a link that bytecode cannot show: when the file changes, the named tests run.
/// `build-files` names files, relative to the project folder, that the build reads as data (a list its build script turns
/// into test inputs, say): a change to one is treated like a change to a build file, so everything runs.
/// `every` makes every Nth run a full one, so a test that selection wrongly skipped shows up.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct ProjectConfig {
    #[serde(default)]
    pub edges: BTreeMap<String, Vec<String>>,
    #[serde(default, rename = "full-run")]
    pub full_run: FullRun,
    #[serde(default, rename = "build-files")]
    pub build_files: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct FullRun {
    pub every: Option<u32>,
}

impl ProjectConfig {
    /// A missing file means no settings. A file that does not parse is an error the user should see.
    pub fn load(root: &Path) -> Result<ProjectConfig, String> {
        let file = root.join("testwise.toml");
        if !file.exists() {
            return Ok(ProjectConfig::default());
        }
        let text = std::fs::read_to_string(&file).map_err(|e| format!("Cannot read testwise.toml: {e}"))?;
        toml::from_str(&text).map_err(|e| format!("testwise.toml is not valid: {e}"))
    }
}

/// The few things a person may want to change about the daemon and its queue, from `config.toml` in the home folder:
///
/// ```toml
/// idle_minutes = 30           # the daemon stops after this long without a request
/// max_runs = 2                # most runs at once (default: one per 4 GB of memory)
/// min_free_mb = 3072          # a run starts only while this much memory is free
/// starve_after_seconds = 60   # start anyway after this long if nothing else is running
/// ```
#[derive(Clone, Debug, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub idle_minutes: f64,
    pub max_runs: Option<usize>,
    pub min_free_mb: Option<u64>,
    pub starve_after_seconds: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { idle_minutes: 30.0, max_runs: None, min_free_mb: None, starve_after_seconds: 60 }
    }
}

impl Settings {
    pub fn load(file: &Path) -> Settings {
        std::fs::read_to_string(file).ok().and_then(|text| toml::from_str(&text).ok()).unwrap_or_default()
    }

    pub fn idle_millis(&self) -> u64 {
        (self.idle_minutes * 60_000.0) as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_edges_and_the_full_run_schedule() {
        let config: ProjectConfig = toml::from_str("[edges]\n\"src/Plugin.kt\" = [\"FooTest\"]\n[full-run]\nevery = 20\n").unwrap();
        assert_eq!(config.edges["src/Plugin.kt"], vec!["FooTest".to_string()]);
        assert_eq!(config.full_run.every, Some(20));
    }

    #[test]
    fn an_empty_file_is_fine() {
        let config: ProjectConfig = toml::from_str("").unwrap();
        assert!(config.edges.is_empty());
        assert_eq!(config.full_run.every, None);
    }

    #[test]
    fn settings_have_defaults() {
        let settings: Settings = toml::from_str("max_runs = 3").unwrap();
        assert_eq!(settings.max_runs, Some(3));
        assert_eq!(settings.idle_millis(), 30 * 60_000);
    }
}
