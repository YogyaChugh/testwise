//! Small helpers shared by every part: paths with forward slashes, hashing, atomic file writes.

use sha2::{Digest, Sha256};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// The one form every path testwise compares is brought to: absolute, forward slashes, and the folders as the disk spells them.
/// That settles links and, on Windows, the short 8.3 names (`RUNNER~1`) that a temporary folder can be given while Gradle
/// reports the long ones. The part of the path that does not exist (a deleted file) is kept as written below the folder that does.
pub fn slashed(path: &Path) -> String {
    canonical_with(path, &mut |folder| fs::canonicalize(folder).ok())
}

/// `slashed` for many paths: a folder asked for twice is resolved once.
#[derive(Default)]
pub struct Canonicalizer {
    folders: std::collections::HashMap<PathBuf, Option<PathBuf>>,
}

impl Canonicalizer {
    pub fn slashed(&mut self, path: &Path) -> String {
        let folders = &mut self.folders;
        canonical_with(path, &mut |folder| folders.entry(folder.to_path_buf()).or_insert_with(|| fs::canonicalize(folder).ok()).clone())
    }
}

/// The absolute form of `path` with forward slashes, without asking the disk. For the files of a walk, which lie below a folder
/// that is already in the canonical form.
pub fn lexical(path: &Path) -> String {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    normalize(&absolute.to_string_lossy())
}

/// Resolves the nearest folder at or above `path` that exists with `resolve`, and puts the rest back. A file that is a link
/// stays where it lies: only its folder is resolved.
fn canonical_with(path: &Path, resolve: &mut dyn FnMut(&Path) -> Option<PathBuf>) -> String {
    let written = PathBuf::from(lexical(path));
    let mut rest: Vec<std::ffi::OsString> = Vec::new();
    let mut head = written.as_path();
    while !head.is_dir() {
        match (head.parent(), head.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_os_string());
                head = parent;
            }
            _ => return lexical(path),
        }
    }
    let Some(resolved) = resolve(head) else { return lexical(path) };
    let mut text = normalize(&resolved.to_string_lossy());
    // A network share resolves to `\\?\UNC\server\share`, which `normalize` cannot write as a plain path; keep what was given.
    if text.starts_with("UNC/") {
        return lexical(path);
    }
    for name in rest.iter().rev() {
        if !text.ends_with('/') {
            text.push('/');
        }
        text.push_str(&name.to_string_lossy());
    }
    text
}

/// Forward slashes, no trailing slash (except for a bare root), no `.` or empty parts, `..` resolved.
pub fn normalize(text: &str) -> String {
    let text = text.replace('\\', "/");
    let text = text.strip_prefix("//?/").unwrap_or(&text);
    let mut parts: Vec<&str> = Vec::new();
    for part in text.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    let joined = parts.join("/");
    if text.starts_with('/') {
        format!("/{joined}")
    } else {
        joined
    }
}

/// True when `path` is `dir` or lies below it. Both are absolute and slashed.
pub fn is_inside(dir: &str, path: &str) -> bool {
    let base = dir.trim_end_matches('/');
    path == base || path.strip_prefix(base).is_some_and(|rest| rest.starts_with('/'))
}

/// `path` relative to `root`, or `path` itself when it is not below `root`.
pub fn relative_to(root: &str, path: &str) -> String {
    let base = root.trim_end_matches('/');
    path.strip_prefix(base).and_then(|rest| rest.strip_prefix('/')).unwrap_or(path).to_string()
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn sha256_file(path: &Path) -> String {
    sha256_hex(&fs::read(path).unwrap_or_default())
}

/// Folders that hold generated or tool files and never count as the project's own.
const IGNORED_FOLDERS: [&str; 7] = [".git", ".gradle", "build", ".kotlin", ".idea", "node_modules", ".testwise"];

/// True when a project-relative path lies inside a folder that holds generated or tool files.
pub fn is_ignored_path(relative: &str) -> bool {
    relative.split('/').any(|part| IGNORED_FOLDERS.contains(&part))
}

/// Every file below `root` outside the ignored folders, as slashed absolute paths in sorted order.
pub fn walk_project(root: &Path) -> Vec<String> {
    let mut found = Vec::new();
    walk(root, &mut found, true);
    found.sort();
    found
}

/// Every file below `dir`, with no folder skipped. Used for source and resource folders the model names.
pub fn walk_all(dir: &Path) -> Vec<String> {
    let mut found = Vec::new();
    walk(dir, &mut found, false);
    found.sort();
    found
}

fn walk(dir: &Path, found: &mut Vec<String>, skip_ignored: bool) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            let name = entry.file_name().to_string_lossy().to_string();
            if !(skip_ignored && IGNORED_FOLDERS.contains(&name.as_str())) {
                // The model names a linked folder by where the link leads, so its files are listed by that name too.
                let linked = entry.file_type().is_ok_and(|kind| kind.is_symlink());
                walk(&if linked { PathBuf::from(slashed(&path)) } else { path }, found, skip_ignored);
            }
        } else {
            found.push(lexical(&path));
        }
    }
}

/// `f` of every item, in order, on up to eight threads. For work that reads many files: on Windows the first read of a file
/// written moments ago waits for the virus scanner, and one file after another a few thousand of them took over a minute.
pub fn parallel_map<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).clamp(1, 8).min(items.len());
    if threads <= 1 {
        return items.iter().map(&f).collect();
    }
    let f = &f;
    std::thread::scope(|scope| {
        let parts: Vec<_> = items.chunks(items.len().div_ceil(threads)).map(|part| scope.spawn(move || part.iter().map(f).collect::<Vec<R>>())).collect();
        parts.into_iter().flat_map(|handle| handle.join().expect("a worker thread failed")).collect()
    })
}

/// True for the files that decide how a Gradle build is put together. `relative` is relative to the project root.
pub fn is_build_file(relative: &str) -> bool {
    let name = relative.rsplit('/').next().unwrap_or(relative);
    name.ends_with(".gradle")
        || name.ends_with(".gradle.kts")
        || name == "gradle.properties"
        || name.ends_with(".versions.toml")
        || relative.starts_with("gradle/wrapper/")
        || relative.contains("/gradle/wrapper/")
        || relative.starts_with("buildSrc/")
}

/// Writes to a temporary name and moves into place, so a reader never sees half a file.
pub fn write_atomic(path: &Path, content: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    // Two threads or two programs may write the same file at once, so the temporary name is unique to this call.
    static CALLS: AtomicU64 = AtomicU64::new(0);
    let unique = format!("{}-{}.tmp", std::process::id(), CALLS.fetch_add(1, Ordering::Relaxed));
    let temporary: PathBuf = path.with_file_name(format!("{}.{unique}", path.file_name().and_then(|n| n.to_str()).unwrap_or("file")));
    let mut file = fs::File::create(&temporary)?;
    file.write_all(content)?;
    file.sync_all().ok();
    drop(file);
    // On Windows a rename can fail for a moment while another program has the target open.
    let mut attempt = 0;
    loop {
        match fs::rename(&temporary, path) {
            Ok(()) => return Ok(()),
            Err(_) if attempt < 10 => {
                attempt += 1;
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(error) => {
                let _ = fs::remove_file(&temporary);
                return Err(error);
            }
        }
    }
}

/// A path in the temporary folder that no other call, thread or program gets. The daemon reads the models of several
/// folders at once in one process, so the process number and the time alone would give two of them the same file.
pub fn unique_temp_path(stem: &str, extension: &str) -> PathBuf {
    static CALLS: AtomicU64 = AtomicU64::new(0);
    let call = CALLS.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("{stem}-{}-{call}-{}.{extension}", std::process::id(), now_seconds()))
}

/// The current time as seconds since 1970. Stored with runs; nothing the engine decides depends on it.
pub fn now_seconds() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// The flag that stops Windows from opening a console window for a child process.
#[cfg(windows)]
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Every child process testwise starts (Gradle, git) goes through this, so that on Windows no blank console window
/// flashes up each time an editor or an agent runs `testwise test`. The child's output is still piped to us.
/// On other systems it changes nothing.
pub fn no_window(command: &mut std::process::Command) -> &mut std::process::Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// On Windows a child process inherits every inheritable handle of its parent, including the pipe a shell gave us as
/// standard output. A Gradle daemon started by one of our children would then hold that pipe open for as long as it lives,
/// and `testwise test | cat` would not end until the daemon did. The children testwise starts get their own pipes or files,
/// so the originals can be marked as not inheritable.
#[cfg(windows)]
pub fn stop_leaking_standard_handles() {
    extern "system" {
        fn GetStdHandle(which: u32) -> isize;
        fn SetHandleInformation(handle: isize, mask: u32, flags: u32) -> i32;
    }
    const HANDLE_FLAG_INHERIT: u32 = 1;
    // STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE
    for which in [-10i32, -11, -12] {
        // SAFETY: both functions only read or change a flag on a handle this process owns, and tolerate invalid handles.
        unsafe {
            let handle = GetStdHandle(which as u32);
            if handle != 0 && handle != -1 {
                SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0);
            }
        }
    }
}

#[cfg(not(windows))]
pub fn stop_leaking_standard_handles() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parallel_map_keeps_the_order_whatever_the_number_of_items() {
        for count in [0usize, 1, 2, 7, 8, 9, 1000] {
            let items: Vec<usize> = (0..count).collect();
            assert_eq!(parallel_map(&items, |n| n * 2), items.iter().map(|n| n * 2).collect::<Vec<_>>());
        }
    }

    #[test]
    fn normalizes_windows_paths() {
        assert_eq!(normalize("C:\\Users\\me\\.\\work\\..\\proj\\"), "C:/Users/me/proj");
        assert_eq!(normalize("/a//b/./c"), "/a/b/c");
        assert_eq!(normalize("\\\\?\\C:\\x"), "C:/x");
    }

    #[test]
    fn inside_means_the_folder_or_below_it() {
        assert!(is_inside("/a/b", "/a/b"));
        assert!(is_inside("/a/b", "/a/b/c.txt"));
        assert!(!is_inside("/a/b", "/a/bc/d"));
        assert!(!is_inside("/a/b", "/a"));
    }

    #[test]
    fn relative_paths_drop_the_root() {
        assert_eq!(relative_to("/r", "/r/x/y.kt"), "x/y.kt");
        assert_eq!(relative_to("/r", "/other/y.kt"), "/other/y.kt");
    }

    #[test]
    fn a_child_started_without_a_window_still_runs_and_returns_its_output() {
        let output = no_window(std::process::Command::new("git").arg("--version")).output().unwrap();
        assert!(output.status.success());
        assert!(String::from_utf8_lossy(&output.stdout).starts_with("git version"));
    }

    #[test]
    fn build_files_are_recognised() {
        assert!(is_build_file("build.gradle.kts"));
        assert!(is_build_file("core/build.gradle"));
        assert!(is_build_file("gradle/libs.versions.toml"));
        assert!(is_build_file("gradle/wrapper/gradle-wrapper.properties"));
        assert!(is_build_file("buildSrc/src/main/kotlin/x.kt"));
        assert!(!is_build_file("core/src/main/kotlin/Pricing.kt"));
    }

    #[test]
    fn two_scratch_paths_asked_for_at_once_are_never_the_same() {
        let paths: std::collections::BTreeSet<PathBuf> = (0..50).map(|_| unique_temp_path("testwise-x", "json")).collect();
        assert_eq!(paths.len(), 50);
    }
}
