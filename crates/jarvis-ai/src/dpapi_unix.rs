use crate::AiError;
use std::{
    fs::{self, File},
    io::{self, Read},
    os::unix::fs::PermissionsExt,
};
pub(super) fn random<const N: usize>() -> io::Result<[u8; N]> {
    let mut b = [0; N];
    File::open("/dev/urandom")?.read_exact(&mut b)?;
    Ok(b)
}
pub(super) fn restrict(file: &File) -> io::Result<()> {
    file.set_permissions(fs::Permissions::from_mode(0o600))
}
// Encoding is not encryption. Confidentiality relies on Unix file permissions.
fn prefix(history: bool) -> &'static str {
    if history {
        "unix:history:"
    } else {
        "unix:key:"
    }
}
pub(super) fn seal(data: &[u8], history: bool) -> Result<String, AiError> {
    Ok(format!(
        "{}{}",
        prefix(history),
        data.iter().map(|x| format!("{x:02x}")).collect::<String>()
    ))
}
pub(super) fn unseal(text: &str, history: bool) -> Result<Vec<u8>, AiError> {
    let invalid = || AiError::Invalid("无效的本地密钥或不兼容的 DPAPI 数据".into());
    let hex = text
        .strip_prefix(prefix(history))
        .filter(|s| !s.is_empty() && s.len() % 2 == 0 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(invalid)?;
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).map_err(|_| invalid()))
        .collect()
}
