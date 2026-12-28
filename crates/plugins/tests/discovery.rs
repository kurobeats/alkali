use alkali_plugins::{find_bundles, search_paths};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

// All tests that read or mutate HOME / CLAP_PATH hold this lock.
static ENV_LOCK: Mutex<()> = Mutex::new(());

fn env_lock() -> std::sync::MutexGuard<'static, ()> {
    ENV_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

struct EnvGuard {
    home: Option<OsString>,
    userprofile: Option<OsString>,
    clap_path: Option<OsString>,
}

impl EnvGuard {
    fn set(home: Option<&Path>, clap_path: Option<&str>) -> Self {
        let previous = Self {
            home: std::env::var_os("HOME"),
            userprofile: std::env::var_os("USERPROFILE"),
            clap_path: std::env::var_os("CLAP_PATH"),
        };
        match home {
            Some(value) => {
                std::env::set_var("HOME", value);
                std::env::set_var("USERPROFILE", value);
            }
            None => {
                std::env::remove_var("HOME");
                std::env::remove_var("USERPROFILE");
            }
        }
        match clap_path {
            Some(value) => std::env::set_var("CLAP_PATH", value),
            None => std::env::remove_var("CLAP_PATH"),
        }
        previous
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        match &self.home {
            Some(value) => std::env::set_var("HOME", value),
            None => std::env::remove_var("HOME"),
        }
        match &self.userprofile {
            Some(value) => std::env::set_var("USERPROFILE", value),
            None => std::env::remove_var("USERPROFILE"),
        }
        match &self.clap_path {
            Some(value) => std::env::set_var("CLAP_PATH", value),
            None => std::env::remove_var("CLAP_PATH"),
        }
    }
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "alkali-plugins-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn search_paths_includes_home_clap_and_system_dirs() {
    let _lock = env_lock();
    let home = TempDir::new("home-paths");
    let _env = EnvGuard::set(Some(home.path()), None);

    let paths = search_paths();

    assert_eq!(
        paths,
        vec![
            home.path().join(".clap"),
            PathBuf::from("/usr/lib/clap"),
            PathBuf::from("/usr/local/lib/clap"),
        ]
    );
}

#[test]
fn search_paths_without_home_keeps_system_dirs() {
    let _lock = env_lock();
    let _env = EnvGuard::set(None, None);

    let paths = search_paths();

    assert_eq!(
        paths,
        vec![
            PathBuf::from("/usr/lib/clap"),
            PathBuf::from("/usr/local/lib/clap"),
        ]
    );
}

#[test]
fn search_paths_splits_clap_path_and_ignores_empty_entries() {
    let _lock = env_lock();
    let home = TempDir::new("home-clap-path");
    let sep = if cfg!(windows) { ";" } else { ":" };
    let clap_path = format!("{sep}{sep}/opt/clap-one{sep}{sep}/opt/clap-two{sep}");
    let _env = EnvGuard::set(Some(home.path()), Some(&clap_path));

    let paths = search_paths();

    assert_eq!(
        paths,
        vec![
            home.path().join(".clap"),
            PathBuf::from("/opt/clap-one"),
            PathBuf::from("/opt/clap-two"),
            PathBuf::from("/usr/lib/clap"),
            PathBuf::from("/usr/local/lib/clap"),
        ]
    );
}

#[test]
fn find_bundles_resolves_files_and_bundle_dirs_and_ignores_others() {
    let _lock = env_lock();
    let root = TempDir::new("bundles-root");
    let home = TempDir::new("bundles-home");
    let clap_dir = root.path().join("clap");
    fs::create_dir_all(&clap_dir).unwrap();

    let foo = clap_dir.join("foo.clap");
    fs::write(&foo, b"bundle placeholder").unwrap();

    let inner = clap_dir
        .join("bar.clap")
        .join("Contents")
        .join("x86_64-linux");
    fs::create_dir_all(&inner).unwrap();
    let libbar = inner.join("libbar.so");
    fs::write(&libbar, b"library placeholder").unwrap();
    let inner_readme = inner.join("readme.txt");
    fs::write(&inner_readme, b"not a library").unwrap();

    let ignored = [
        clap_dir.join("readme.txt"),
        clap_dir.join("plugin.so"),
        clap_dir.join("foo.clap.bak"),
        inner_readme.clone(),
    ];
    for path in &ignored {
        fs::write(path, b"ignored").unwrap();
    }

    let _env = EnvGuard::set(
        Some(home.path()),
        Some(clap_dir.to_str().expect("UTF-8 temp path")),
    );

    let found = find_bundles();

    assert!(
        found.windows(2).all(|pair| pair[0] <= pair[1]),
        "not sorted: {found:?}"
    );
    let mut expected = vec![foo.clone(), libbar.clone()];
    expected.sort();
    let local: Vec<PathBuf> = found
        .iter()
        .filter(|path| path.starts_with(root.path()))
        .cloned()
        .collect();
    assert_eq!(local, expected);
    for path in &ignored {
        assert!(!found.contains(path), "ignored file was returned: {path:?}");
    }
    assert!(
        !found
            .iter()
            .any(|path| path.file_name() == Some(OsStr::new("bar.clap"))),
        "bundle directory itself should not be returned"
    );
}

#[test]
fn find_bundles_handles_nonexistent_search_path() {
    let _lock = env_lock();
    let root = TempDir::new("bundles-missing-root");
    let home = TempDir::new("bundles-missing-home");
    let missing = root.path().join("does-not-exist");
    let _env = EnvGuard::set(
        Some(home.path()),
        Some(missing.to_str().expect("UTF-8 temp path")),
    );

    let found = find_bundles();

    assert!(
        found.windows(2).all(|pair| pair[0] <= pair[1]),
        "not sorted: {found:?}"
    );
    assert!(!found.iter().any(|path| path.starts_with(&missing)));
    assert!(!found.iter().any(|path| path.starts_with(home.path())));
}
