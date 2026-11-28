//! Paths are compared in one form: the disk's own spelling, whichever way the path was handed over.

mod common;

use common::short_form;
use std::fs;
use std::path::{Path, PathBuf};
use testwise::model::{Module, ProjectModel};
use testwise::util::slashed;

/// A folder with a long name (so the disk gives it a short 8.3 name), with a module folder and a source file in it.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Scratch {
        let folder = std::env::temp_dir().join(format!("testwise-paths-test-folder-{}", std::process::id()));
        fs::create_dir_all(folder.join("application-module/src")).unwrap();
        fs::write(folder.join("application-module/src/Banner.kt"), "").unwrap();
        Scratch(folder)
    }

    /// The scratch folder spelled by its short names; none when this disk keeps no short names.
    fn short(&self) -> Option<PathBuf> {
        let short = short_form(&self.0.join("application-module"));
        (short != self.0.join("application-module")).then_some(short)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_path_in_short_names_is_the_same_path_as_in_full() {
    let scratch = Scratch::new();
    let Some(short) = scratch.short() else { return eprintln!("this disk keeps no short names; nothing to compare") };
    assert_ne!(short.to_string_lossy().to_lowercase(), scratch.0.join("application-module").to_string_lossy().to_lowercase());
    let in_full = slashed(&scratch.0.join("application-module/src/Banner.kt"));
    assert_eq!(slashed(&short.join("src/Banner.kt")), in_full);
    assert_eq!(slashed(&short), slashed(&scratch.0.join("application-module")));
}

#[test]
fn a_changed_file_in_short_names_belongs_to_the_module_gradle_names_in_full() {
    let scratch = Scratch::new();
    let Some(short) = scratch.short() else { return eprintln!("this disk keeps no short names; nothing to compare") };
    let module = |path: &str, dir: &Path| Module { path: path.into(), dir: slashed(dir), ..Module::default() };
    let model = ProjectModel { root_dir: slashed(&scratch.0), modules: vec![module(":app", &scratch.0.join("application-module"))] }.canonical();
    let changed = slashed(&short.join("src/Banner.kt"));
    assert_eq!(model.module_of(&changed).map(|m| m.path.as_str()), Some(":app"), "{changed} is not in {:?}", model.modules[0].dir);
}

#[test]
fn a_model_written_in_short_names_is_brought_to_the_full_form() {
    let scratch = Scratch::new();
    let Some(short) = scratch.short() else { return eprintln!("this disk keeps no short names; nothing to compare") };
    let written = |dir: &Path| dir.to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/");
    let mut module = Module { path: ":app".into(), dir: written(&short), ..Module::default() };
    module.source_sets.push(testwise::model::SourceSet { source_dirs: vec![written(&short.join("src"))], ..Default::default() });
    let model = ProjectModel { root_dir: written(&short), modules: vec![module] }.canonical();
    assert_eq!(model.modules[0].dir, slashed(&scratch.0.join("application-module")));
    assert_eq!(model.modules[0].source_sets[0].source_dirs, vec![slashed(&scratch.0.join("application-module/src"))]);
}

#[test]
fn a_deleted_file_is_placed_below_its_folder_as_the_disk_spells_it() {
    let scratch = Scratch::new();
    let folder = slashed(&scratch.0.join("application-module"));
    let gone = scratch.short().unwrap_or_else(|| scratch.0.join("application-module")).join("src/removed/Gone.kt");
    assert!(!gone.exists());
    assert_eq!(slashed(&gone), format!("{folder}/src/removed/Gone.kt"));
}

#[test]
fn a_path_with_dots_and_nothing_existing_is_kept_as_written() {
    let nothing = Path::new("definitely-not-here-1f3a/x/../y.kt");
    let text = slashed(nothing);
    assert!(text.ends_with("/definitely-not-here-1f3a/y.kt"), "{text}");
    assert!(Path::new(&text).is_absolute());
}

/// A module folder that is a link: Gradle names the folder the link leads to, and the files of a walk must be named the same way.
#[cfg(unix)]
#[test]
fn a_file_below_a_linked_module_folder_belongs_to_the_module_behind_the_link() {
    let scratch = Scratch::new();
    let link = scratch.0.join("linked-module");
    std::os::unix::fs::symlink(scratch.0.join("application-module"), &link).unwrap();
    let module = Module { path: ":app".into(), dir: link.to_string_lossy().into_owned(), ..Module::default() };
    let model = ProjectModel { root_dir: slashed(&scratch.0), modules: vec![module] }.canonical();
    let walked = testwise::util::walk_project(Path::new(&slashed(&scratch.0)));
    assert_eq!(walked.len(), 2, "{walked:?}");
    assert!(walked.iter().all(|file| model.module_of(file).is_some()), "{walked:?} against {}", model.modules[0].dir);
}
