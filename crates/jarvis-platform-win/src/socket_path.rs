use std::{io, path::PathBuf};
pub fn data_dir() -> io::Result<PathBuf> {
    if let Some(p) = std::env::var_os("JARVIS_DATA_DIR").filter(|s| !s.is_empty()) {
        return Ok(p.into());
    }
    Ok(std::env::home_dir()
        .ok_or_else(|| io::Error::other("HOME unavailable"))?
        .join("Library/Application Support/Jarvis"))
}
pub fn normalize_pipe_name(name: &str) -> io::Result<String> {
    let dir = data_dir()?;
    let suffix = name.strip_prefix(r"\\.\pipe\").unwrap_or(name);
    // The short fallback still lives in a private directory. A predictable
    // world-writable socket parent could allow a fake server to capture the token.
    let private_dir = || -> io::Result<PathBuf> {
        use std::os::unix::fs::{DirBuilderExt, MetadataExt};
        let user = std::process::Command::new("/usr/bin/id")
            .arg("-u")
            .output()?;
        let uid = String::from_utf8_lossy(&user.stdout)
            .trim()
            .parse::<u32>()
            .map_err(io::Error::other)?;
        let path = PathBuf::from(format!("/tmp/jarvis-{uid}"));
        match std::fs::DirBuilder::new().mode(0o700).create(&path) {
            Ok(()) => (),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(e),
        }
        let m = path.symlink_metadata()?;
        if !m.is_dir() || m.uid() != uid || m.mode() & 0o077 != 0 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(path)
    };
    if name.starts_with("/tmp/jarvis-")
        && PathBuf::from(name).parent() == Some(private_dir()?.as_path())
        && name.ends_with(".sock")
        && name.len() < 100
    {
        return Ok(name.into());
    }
    if name.ends_with(".sock")
        && PathBuf::from(name).parent() == Some(dir.as_path())
        && name.len() < 100
    {
        return Ok(name.into());
    }
    if suffix.is_empty()
        || suffix.starts_with('-')
        || suffix.contains(['\\', '/', '\0'])
        || suffix.len() > 240
    {
        return Err(io::Error::other("invalid pipe name"));
    }
    let mut path = dir.join(format!("{suffix}.sock"));
    if path.as_os_str().len() >= 100 {
        let hash = path
            .as_os_str()
            .as_encoded_bytes()
            .iter()
            .fold(14695981039346656037u64, |h, b| {
                (h ^ u64::from(*b)).wrapping_mul(1099511628211)
            });
        path = private_dir()?.join(format!("{hash:016x}.sock"));
    }
    path.into_os_string()
        .into_string()
        .map_err(|_| io::Error::other("invalid socket path"))
}

// Do not send the IPC token to a different user, even when a custom data
// directory is configured.
pub fn connect(name: &str) -> io::Result<std::os::unix::net::UnixStream> {
    let socket = std::os::unix::net::UnixStream::connect(normalize_pipe_name(name)?)?;
    #[cfg(target_os = "macos")]
    {
        use std::os::fd::AsRawFd;
        unsafe extern "C" {
            fn geteuid() -> u32;
            fn getpeereid(fd: i32, uid: *mut u32, gid: *mut u32) -> i32;
        }
        let (mut uid, mut gid) = (0, 0);
        // Both output pointers and the socket descriptor remain live during the call.
        if unsafe { getpeereid(socket.as_raw_fd(), &mut uid, &mut gid) != 0 || uid != geteuid() } {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
    }
    Ok(socket)
}
