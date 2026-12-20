use std::env;
use std::ffi::OsStr;
use std::fs::{self, Metadata};
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;
use std::time::SystemTime;

use crate::CleanerError;

pub(crate) enum PathIssue {
    Reparse(PathBuf),
    Error(CleanerError),
}

impl From<io::Error> for PathIssue {
    fn from(error: io::Error) -> Self {
        Self::Error(error.into())
    }
}

impl From<CleanerError> for PathIssue {
    fn from(error: CleanerError) -> Self {
        Self::Error(error)
    }
}

#[cfg(windows)]
pub(crate) fn is_reparse_point(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| has_reparse_attribute(&metadata))
}

fn has_reparse_attribute(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

pub(crate) fn metadata(path: &Path) -> Result<Metadata, PathIssue> {
    let metadata = fs::symlink_metadata(path)?;
    if has_reparse_attribute(&metadata) {
        return Err(PathIssue::Reparse(path.to_path_buf()));
    }
    Ok(metadata)
}

fn blocked(path: &Path) -> CleanerError {
    CleanerError::BlockedPath(path.display().to_string())
}

/// Reject ambiguous components before passing a path to any Win32 file API.
pub(crate) fn absolute_path(path: &Path) -> Result<PathBuf, CleanerError> {
    if !path.is_absolute() {
        return Err(blocked(path));
    }

    let mut clean = PathBuf::new();
    for component in path.components() {
        match component {
            #[cfg(windows)]
            Component::Prefix(prefix) => {
                use std::path::Prefix;
                match prefix.kind() {
                    Prefix::Disk(drive) | Prefix::VerbatimDisk(drive) => {
                        clean.push(format!("{}:", char::from(drive)));
                    }
                    _ => return Err(blocked(path)),
                }
            }
            Component::RootDir => clean.push(component.as_os_str()),
            Component::Normal(name) if valid_component(name) => clean.push(name),
            _ => return Err(blocked(path)),
        }
    }
    Ok(clean)
}

fn valid_component(name: &OsStr) -> bool {
    let name = name.to_string_lossy();
    if name.contains('\0') {
        return false;
    }
    #[cfg(windows)]
    {
        // Disallow alternate streams, wildcards and DOS normalization aliases.
        !name.contains([':', '*', '?', '\\', '/'])
            && !name.ends_with(['.', ' '])
            && !matches!(
                name.split('.')
                    .next()
                    .unwrap_or("")
                    .trim_end()
                    .to_ascii_uppercase()
                    .as_str(),
                "CON"
                    | "CONIN$"
                    | "CONOUT$"
                    | "PRN"
                    | "AUX"
                    | "NUL"
                    | "COM1"
                    | "COM2"
                    | "COM3"
                    | "COM4"
                    | "COM5"
                    | "COM6"
                    | "COM7"
                    | "COM8"
                    | "COM9"
                    | "LPT1"
                    | "LPT2"
                    | "LPT3"
                    | "LPT4"
                    | "LPT5"
                    | "LPT6"
                    | "LPT7"
                    | "LPT8"
                    | "LPT9"
                    | "COM¹"
                    | "COM²"
                    | "COM³"
                    | "LPT¹"
                    | "LPT²"
                    | "LPT³"
            )
    }
    #[cfg(not(windows))]
    {
        true
    }
}

pub(crate) fn path_key(path: &Path) -> String {
    #[cfg(windows)]
    {
        path.to_string_lossy().to_lowercase()
    }
    #[cfg(not(windows))]
    {
        path.to_string_lossy().into_owned()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Access {
    Rule,
    ExtraFile,
    LargeFileScan,
}

pub(crate) fn validate_safe_target(path: &Path) -> Result<(), CleanerError> {
    validate(path, Access::Rule)
}

pub(crate) fn validate_extra_file(path: &Path) -> Result<(), CleanerError> {
    validate(path, Access::ExtraFile)
}

pub(crate) fn validate_scan_root(path: &Path) -> Result<(), CleanerError> {
    validate(path, Access::LargeFileScan)
}

pub(crate) fn is_sensitive_scan_dir(path: &Path) -> bool {
    validate_scan_root(path).is_err()
}

pub(crate) fn sensitive(name: &str) -> bool {
    matches!(
        name,
        "msg"
            | "filestorage"
            | "cindy"
            | "agy"
            | "antigravity"
            | ".gemini"
            | ".claude"
            | ".codex"
            | ".agents"
            | "orca"
            | "jarvis"
            | "jarvisgateway"
            | "jarvis-cargo-target"
            | ".ssh"
            | ".aws"
            | ".gnupg"
            | ".kube"
            | ".docker"
            | ".git-credentials"
            | ".npmrc"
            | ".pypirc"
            | "protect"
            | "credentials"
            | "startup"
            | "system volume information"
            | "$recycle.bin"
            | "recovery"
            | "boot"
            | "pagefile.sys"
            | "hiberfil.sys"
            | "swapfile.sys"
    ) || [
        "cindy-",
        "agy-",
        "orca-",
        "codex-",
        "claude-",
        "program files",
    ]
    .iter()
    .any(|prefix| name.starts_with(prefix))
}

// Resolve the host process's directory layout once, not for every file
// visited by the parallel drive scan.
struct HostRoots {
    profile: Option<String>,
    windows: Option<String>,
    program_data: Option<String>,
    program_files: Vec<String>,
    app_data: Vec<String>,
}

fn env_root(variable: &str) -> Option<String> {
    let base = absolute_path(Path::new(&env::var_os(variable)?)).ok()?;
    Some(path_key(&base).to_lowercase())
}

static HOST: LazyLock<HostRoots> = LazyLock::new(|| HostRoots {
    profile: env_root("USERPROFILE"),
    windows: env_root("WINDIR"),
    program_data: env_root("PROGRAMDATA"),
    program_files: ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"]
        .into_iter()
        .filter_map(env_root)
        .collect(),
    app_data: ["LOCALAPPDATA", "APPDATA"]
        .into_iter()
        .filter_map(env_root)
        .collect(),
});

fn relative_to<'a>(key: &'a str, base: &str) -> Option<&'a str> {
    let rest = key.strip_prefix(base)?;
    if rest.is_empty() {
        Some(rest)
    } else {
        rest.strip_prefix(std::path::MAIN_SEPARATOR)
    }
}

// Check both the requested spelling and the canonical spelling at public
// entry points. Children enumerated under guarded directories use long names.
fn validate(path: &Path, access: Access) -> Result<(), CleanerError> {
    let path = absolute_path(path)?;
    let key = path_key(&path);
    #[cfg(not(windows))]
    let key = key.to_lowercase();
    // absolute_path has already normalized the disk prefix and separators.
    let (_, tail) = key
        .split_once(std::path::MAIN_SEPARATOR)
        .ok_or_else(|| blocked(&path))?;
    if tail.is_empty() {
        return if access == Access::LargeFileScan {
            Ok(())
        } else {
            Err(blocked(&path))
        };
    }
    let mut parts = tail.split(std::path::MAIN_SEPARATOR);
    if parts.clone().any(|name| {
        sensitive(name) || (access != Access::Rule && matches!(name, "windows" | "programdata"))
    }) {
        return Err(blocked(&path));
    }
    let first = parts.next().unwrap_or_default();
    let relative = |base: &str| relative_to(&key, base);
    let profile = HOST.profile.as_deref().and_then(relative);
    if first == "users" && parts.clone().next().is_some() && profile.is_none() {
        return Err(blocked(&path));
    }
    if HOST
        .program_files
        .iter()
        .any(|base| relative(base).is_some())
    {
        return Err(blocked(&path));
    }

    let windows = HOST.windows.as_deref().and_then(relative);
    let program_data = HOST.program_data.as_deref().and_then(relative);
    if access != Access::Rule && (windows.is_some() || program_data.is_some()) {
        return Err(blocked(&path));
    }
    if access == Access::LargeFileScan {
        return Ok(());
    }

    if first == "users" && parts.clone().nth(1).is_none()
        || profile.is_some_and(|relative| {
            relative.is_empty()
                || relative
                    .split(std::path::MAIN_SEPARATOR)
                    .next()
                    .is_some_and(personal_folder)
        })
        || HOST.app_data.contains(&key)
    {
        return Err(blocked(&path));
    }
    #[cfg(windows)]
    if access == Access::ExtraFile && profile.is_none() {
        let system_drive = env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
        if key.starts_with(&system_drive.to_lowercase()) {
            return Err(blocked(&path));
        }
    }

    // Only category rules may use these specific system caches.
    let suffix = tail
        .split_once(std::path::MAIN_SEPARATOR)
        .map_or("", |(_, rest)| rest);
    if first == "programdata" || program_data.is_some() {
        validate_cache(
            &path,
            program_data.unwrap_or(suffix),
            &[r"microsoft\windows\wer\reportarchive"],
        )?;
    }
    if first == "windows" || windows.is_some() {
        validate_cache(
            &path,
            windows.unwrap_or(suffix),
            &[r"temp", r"softwaredistribution\download", r"prefetch"],
        )?;
    }
    Ok(())
}

fn personal_folder(folder: &str) -> bool {
    matches!(
        folder,
        "desktop" | "documents" | "pictures" | "music" | "videos" | "favorites"
    ) || folder.starts_with("onedrive")
}

fn validate_cache(path: &Path, relative: &str, caches: &[&str]) -> Result<(), CleanerError> {
    if caches.iter().any(|cache| {
        relative == *cache
            || relative
                .strip_prefix(cache)
                .is_some_and(|rest| rest.starts_with('\\'))
    }) {
        return Ok(());
    }
    Err(blocked(path))
}

/// Keep each traversed Windows directory open without write/delete sharing
/// while using its children. This prevents its replacement or conversion into
/// a junction between inspection and the eventual file operation.
pub(crate) struct DirectoryGuard {
    #[cfg(windows)]
    _handle: fs::File,
}

impl DirectoryGuard {
    pub(crate) fn open(path: &Path) -> Result<Self, PathIssue> {
        if !metadata(path)?.is_dir() {
            return Err(io::Error::from(io::ErrorKind::NotADirectory).into());
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            use windows_sys::Win32::Storage::FileSystem::{
                FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
            };

            let handle = fs::OpenOptions::new()
                .access_mode(0)
                .share_mode(FILE_SHARE_READ)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
                .open(path)?;
            let opened = handle.metadata()?;
            if has_reparse_attribute(&opened) {
                return Err(PathIssue::Reparse(path.to_path_buf()));
            }
            if !opened.is_dir() {
                return Err(io::Error::from(io::ErrorKind::NotADirectory).into());
            }
            Ok(Self { _handle: handle })
        }
        #[cfg(not(windows))]
        {
            Ok(Self {})
        }
    }
}

pub(crate) struct InspectedPath {
    pub(crate) path: PathBuf,
    pub(crate) metadata: Metadata,
    _ancestors: Vec<DirectoryGuard>,
    _directory: Option<DirectoryGuard>,
}

#[cfg(windows)]
impl InspectedPath {
    // Keep all parents pinned while removing the empty leaf.
    pub(crate) fn remove_empty(mut self) -> io::Result<()> {
        self._directory.take();
        if is_reparse_point(&self.path) {
            return Err(io::Error::other("目录已变为重解析点"));
        }
        fs::remove_dir(&self.path)
    }
}

pub(crate) fn inspect(path: &Path) -> Result<InspectedPath, PathIssue> {
    let path = absolute_path(path)?;
    let mut parent = path.parent();
    let mut ancestors = Vec::new();
    while let Some(directory) = parent {
        ancestors.push(directory);
        parent = directory.parent();
    }
    let guards = ancestors
        .into_iter()
        .rev()
        .map(DirectoryGuard::open)
        .collect::<Result<Vec<_>, _>>()?;
    let initial = metadata(&path)?;
    let directory = if initial.is_dir() {
        Some(DirectoryGuard::open(&path)?)
    } else {
        None
    };

    // Resolve short names while both the leaf and its parents are pinned. A
    // file's pin is released before returning so the caller can delete it.
    #[cfg(windows)]
    let _file = if directory.is_none() {
        Some(pin_file(&path)?)
    } else {
        None
    };
    let canonical = absolute_path(&path.canonicalize()?)?;
    let metadata = self::metadata(&path)?;
    Ok(InspectedPath {
        path: canonical,
        metadata,
        _ancestors: guards,
        _directory: directory,
    })
}

#[cfg(windows)]
pub(crate) fn pin_file(path: &Path) -> Result<fs::File, PathIssue> {
    open_leaf(path, false)
}

pub(crate) fn pin_for_delete(path: &Path) -> Result<fs::File, PathIssue> {
    open_leaf(path, true)
}

fn open_leaf(path: &Path, delete: bool) -> Result<fs::File, PathIssue> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        DELETE, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_READ,
        FILE_SHARE_WRITE,
    };

    let (access, share) = if delete {
        (FILE_READ_ATTRIBUTES | DELETE, FILE_SHARE_READ)
    } else {
        (FILE_READ_ATTRIBUTES, FILE_SHARE_READ | FILE_SHARE_WRITE)
    };
    let file = fs::OpenOptions::new()
        .access_mode(access)
        .share_mode(share)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    if has_reparse_attribute(&file.metadata()?) {
        return Err(PathIssue::Reparse(path.to_path_buf()));
    }
    Ok(file)
}

pub(crate) fn old_enough(metadata: &Metadata, now: SystemTime, min_age_secs: u64) -> bool {
    min_age_secs == 0
        || metadata
            .modified()
            .ok()
            .and_then(|modified| now.duration_since(modified).ok())
            .is_some_and(|age| age.as_secs() >= min_age_secs)
}
