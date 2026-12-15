use std::{
    fs::{self, File},
    io::{self, Read},
    os::unix::fs::PermissionsExt,
    path::Path,
};
const TAG: &[u8] = b"jarvis-unix-v1:";
pub(super) fn restrict(path: &Path) -> io::Result<()> {
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
}
pub(super) fn generate() -> io::Result<([u8; 32], Vec<u8>)> {
    let mut k = [0; 32];
    File::open("/dev/urandom")?.read_exact(&mut k)?;
    Ok((k, [TAG, &k].concat()))
}
pub(super) fn unseal(bytes: &mut [u8]) -> io::Result<[u8; 32]> {
    bytes
        .strip_prefix(TAG)
        .and_then(|b| b.try_into().ok())
        .ok_or_else(|| io::ErrorKind::InvalidData.into())
}
#[cfg(test)]
pub(super) fn assert_restricted(path: &Path) {
    assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600)
}
