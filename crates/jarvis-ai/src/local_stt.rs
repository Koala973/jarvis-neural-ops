//! Shared by the configuration writer and the voice process launcher.
#[cfg(windows)]
use std::{os::windows::fs::MetadataExt, path::Path};
#[cfg(windows)]
use windows_sys::Win32::{
    Foundation::LocalFree,
    Storage::FileSystem::{GetDriveTypeW, FILE_ATTRIBUTE_REPARSE_POINT},
    UI::Shell::CommandLineToArgvW,
};

const INVALID: &str =
    "本地识别命令必须使用受支持的离线识别程序的本地绝对路径，不能包含链接或上级目录";
const PROGRAMS: [&str; 8] = [
    "whisper-cli.exe",
    "whisper.exe",
    "whisper-main.exe",
    "main.exe",
    "faster-whisper-xxl.exe",
    "sherpa-onnx-offline.exe",
    "funasr-onnx.exe",
    "vosk-transcriber.exe",
];

#[cfg(windows)]
pub(crate) fn parse(template: &str) -> Result<Vec<String>, &'static str> {
    let template = template.trim();
    if template.is_empty() || template.contains('\0') {
        return Err(INVALID);
    }
    // Tokenize the template before substituting the filename as argument data.
    let wide: Vec<_> = template.encode_utf16().chain([0]).collect();
    let mut n = 0;
    let mut args = Vec::new();
    unsafe {
        let argv = CommandLineToArgvW(wide.as_ptr(), &mut n);
        if argv.is_null() {
            return Err(INVALID);
        }
        for &arg in std::slice::from_raw_parts(argv, n as usize) {
            let mut len = 0;
            while *arg.add(len) != 0 {
                len += 1;
            }
            args.push(String::from_utf16_lossy(std::slice::from_raw_parts(
                arg, len,
            )));
        }
        LocalFree(argv.cast());
    }

    let name = args.first().ok_or(INVALID)?;
    let bytes = name.as_bytes();
    if bytes.len() < 4
        || !bytes[0].is_ascii_alphabetic()
        || bytes[1] != b':'
        || !matches!(bytes[2], b'\\' | b'/')
        || name[3..].contains(':')
        || name.contains("..")
        || name.ends_with(['\\', '/'])
    {
        return Err(INVALID);
    }
    let path = Path::new(name);
    let base = path.file_name().and_then(|s| s.to_str()).ok_or(INVALID)?;
    if !PROGRAMS.iter().any(|p| base.eq_ignore_ascii_case(p)) {
        return Err(INVALID);
    }
    let root = [bytes[0] as u16, 58, 92, 0];
    if !matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 2 | 3 | 5 | 6) {
        return Err(INVALID);
    }
    // Check parents first so traversal never follows a junction to a remote share.
    let mut current = std::path::PathBuf::new();
    for part in path.components() {
        current.push(part);
        if !current.is_absolute() {
            continue;
        }
        let meta = current.symlink_metadata().map_err(|_| INVALID)?;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(INVALID);
        }
    }
    if !path.is_file() {
        return Err(INVALID);
    }
    Ok(args)
}

#[cfg(not(windows))]
pub(crate) fn parse(template: &str) -> Result<Vec<String>, &'static str> {
    let s = template.trim();
    let (program, rest) = if let Some(quoted) = s.strip_prefix('"') {
        quoted.split_once('"').ok_or(INVALID)?
    } else {
        s.split_once(' ').unwrap_or((s, ""))
    };
    let path = std::path::Path::new(program);
    if !path.is_absolute()
        || path
            .components()
            .any(|c| c == std::path::Component::ParentDir)
        || !path.symlink_metadata().is_ok_and(|m| m.is_file())
        || !path.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
            PROGRAMS.iter().any(|p| {
                p.eq_ignore_ascii_case(n) || p.trim_end_matches(".exe").eq_ignore_ascii_case(n)
            })
        })
    {
        return Err(INVALID);
    }
    Ok(std::iter::once(program)
        .chain(rest.split_whitespace())
        .map(String::from)
        .collect())
}
