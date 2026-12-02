//! The only place that talks to Gradle. A project is built with its own wrapper (`gradlew`) if it has one, otherwise
//! with the Gradle named by `TESTWISE_GRADLE`, otherwise with `gradle` from the path. Gradle keeps its own warm daemon.

use crate::home::Home;
use crate::model::ProjectModel;
use crate::util::{no_window, slashed, write_atomic};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const INIT_SCRIPT: &str = include_str!("model.init.gradle");

/// A fingerprint of the init script. A model read by another version of the script may lack what this version needs.
pub fn init_script_hash() -> String {
    crate::util::sha256_hex(INIT_SCRIPT.as_bytes())
}

/// What came back from a Gradle run: whether it succeeded and what Gradle printed.
pub struct Outcome {
    pub succeeded: bool,
    pub output: String,
}

pub struct Gradle {
    root: PathBuf,
    init_script: PathBuf,
    selection_file: PathBuf,
    /// Project properties the user asked for (`-Pheavy`), given to every Gradle run.
    properties: Vec<String>,
}

impl Gradle {
    pub fn new(root: &Path, home: &Home, properties: &[String]) -> Gradle {
        Gradle {
            root: root.to_path_buf(),
            init_script: home.init_script(),
            selection_file: home.project_dir(root).join("selection.txt"),
            properties: properties.to_vec(),
        }
    }
    /// Reads the project's modules, source sets and test tasks by running Gradle with a small init script.
    pub fn read_model(&self) -> Result<ProjectModel, String> {
        self.write_init_script()?;
        let target = crate::util::unique_temp_path("testwise-model", "json");
        let outcome = self.run(&[
            "-I".to_string(),
            slashed(&self.init_script),
            format!("-Ptestwise.model={}", slashed(&target)),
            "testwiseModel".to_string(),
            // The model task reads the whole build while it runs, which the configuration cache refuses.
            "--no-configuration-cache".to_string(),
            "--quiet".to_string(),
        ])?;
        let text = std::fs::read_to_string(&target);
        let _ = std::fs::remove_file(&target);
        match text {
            Ok(text) if outcome.succeeded => serde_json::from_str::<ProjectModel>(&text).map(ProjectModel::canonical).map_err(|e| format!("Gradle described the project in a form testwise cannot read: {e}")),
            _ => Err(format!("Gradle could not describe the project:\n{}", tail(&outcome.output, 15))),
        }
    }

    /// Compiles every main and test class of every module, and the classes of any other source set a test task runs.
    pub fn compile(&self) -> Result<Outcome, String> {
        self.write_init_script()?;
        self.run(&["-I".to_string(), slashed(&self.init_script), "testClasses".to_string(), "testwiseClasses".to_string(), "--continue".to_string()])
    }

    /// Runs the given test classes, each task forced to run again. A failing test is not an error here;
    /// the caller reads the result files. The classes go to Gradle in a file read by the init script, because a build with
    /// hundreds of tests would not fit on a command line (Windows allows about 8,000 characters for a batch file). A task in
    /// `whole` runs every test it has, with no filter.
    pub fn run_tests(&self, classes_by_task: &BTreeMap<String, Vec<String>>, whole: &BTreeSet<String>) -> Result<Outcome, String> {
        self.write_init_script()?;
        let listing: String = classes_by_task
            .iter()
            .filter(|(task, _)| !whole.contains(*task))
            .flat_map(|(task, classes)| classes.iter().map(move |class| format!("{task}	{class}
")))
            .collect();
        write_atomic(&self.selection_file, listing.as_bytes()).map_err(|e| format!("Cannot write {}: {e}", self.selection_file.display()))?;
        let mut args = vec!["-I".to_string(), slashed(&self.init_script), format!("-Ptestwise.selection={}", slashed(&self.selection_file))];
        for task in classes_by_task.keys() {
            args.push(task.clone());
            args.push("--rerun".to_string());
        }
        args.push("--continue".to_string());
        self.run(&args)
    }

    /// Runs every test of every module with no filter and no shortcuts. The mutation check uses it as its judge.
    pub fn run_all_tests(&self) -> Result<Outcome, String> {
        self.write_init_script()?;
        self.run(&["-I".to_string(), slashed(&self.init_script), "test".to_string(), "--rerun".to_string(), "--continue".to_string()])
    }

    fn run(&self, args: &[String]) -> Result<Outcome, String> {
        let (program, is_wrapper) = self.program();
        let mut command = Command::new(&program);
        command.args(args).args(self.properties.iter().map(|property| format!("-P{property}"))).arg("--console=plain").current_dir(&self.root).stdin(Stdio::null());
        let output = no_window(&mut command)
            .output()
            .map_err(|e| {
                let hint = if is_wrapper { "" } else { " The project has no gradlew; put gradle on the path or set TESTWISE_GRADLE." };
                format!("Could not start Gradle ({}): {e}.{hint}", program.display())
            })?;
        let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&output.stderr));
        Ok(Outcome { succeeded: output.status.success(), output: text })
    }

    fn program(&self) -> (PathBuf, bool) {
        let wrapper = self.root.join(if cfg!(windows) { "gradlew.bat" } else { "gradlew" });
        if wrapper.exists() {
            return (wrapper, true);
        }
        match std::env::var_os("TESTWISE_GRADLE").filter(|v| !v.is_empty()) {
            Some(path) => (PathBuf::from(path), false),
            None => (PathBuf::from(if cfg!(windows) { "gradle.bat" } else { "gradle" }), false),
        }
    }

    fn write_init_script(&self) -> Result<(), String> {
        if std::fs::read_to_string(&self.init_script).is_ok_and(|text| text == INIT_SCRIPT) {
            return Ok(());
        }
        write_atomic(&self.init_script, INIT_SCRIPT.as_bytes()).map_err(|e| format!("Cannot write {}: {e}", self.init_script.display()))
    }
}

/// The last `lines` non-empty lines of `text`.
pub fn tail(text: &str, lines: usize) -> String {
    let all: Vec<&str> = text.lines().filter(|line| !line.trim().is_empty()).collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}
