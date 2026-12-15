use super::AiError;
use std::{
    fs::File,
    io,
    os::windows::io::AsRawHandle,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::{
        Authorization::{SetSecurityInfo, SE_FILE_OBJECT},
        Cryptography::*,
        *,
    },
    Storage::FileSystem::FILE_ALL_ACCESS,
};

pub(super) fn random<const N: usize>() -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    let status = unsafe {
        BCryptGenRandom(
            null_mut(),
            bytes.as_mut_ptr(),
            N as u32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    if status < 0 {
        return Err(io::Error::other(format!("BCryptGenRandom: {status}")));
    }
    Ok(bytes)
}

fn check(ok: i32) -> io::Result<()> {
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

// Set an explicit, non-inheriting allow list on the same handle that writes the file.
pub(super) fn restrict(file: &File) -> io::Result<()> {
    let mut token = [0usize; 32];
    let mut acl_buf = [0u32; 128];
    let acl = acl_buf.as_mut_ptr().cast();
    let mut len = 0;
    // Buffers are aligned and large enough for TOKEN_USER + SECURITY_MAX_SID_SIZE
    // and three ACCESS_ALLOWED_ACEs. AddAccessAllowedAce copies the SID.
    unsafe {
        // GetCurrentProcessToken() is the Windows pseudo-handle (HANDLE)-4.
        check(GetTokenInformation(
            -4isize as _,
            TokenUser,
            token.as_mut_ptr().cast(),
            size_of_val(&token) as u32,
            &mut len,
        ))?;
        let user = (*token.as_ptr().cast::<TOKEN_USER>()).User.Sid;
        check(InitializeAcl(
            acl,
            size_of_val(&acl_buf) as u32,
            ACL_REVISION,
        ))?;
        check(AddAccessAllowedAce(
            acl,
            ACL_REVISION,
            FILE_ALL_ACCESS,
            user,
        ))?;
        for kind in [WinLocalSystemSid, WinBuiltinAdministratorsSid] {
            let mut sid = [0u32; 17];
            len = size_of_val(&sid) as u32;
            check(CreateWellKnownSid(
                kind,
                null_mut(),
                sid.as_mut_ptr().cast(),
                &mut len,
            ))?;
            check(AddAccessAllowedAce(
                acl,
                ACL_REVISION,
                FILE_ALL_ACCESS,
                sid.as_mut_ptr().cast(),
            ))?;
        }
        let code = SetSecurityInfo(
            file.as_raw_handle(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            acl,
            null(),
        );
        if code != 0 {
            return Err(io::Error::from_raw_os_error(code as i32));
        }
    }
    Ok(())
}

pub(super) const PREFIX: &str = "dpapi:v1:";

fn invalid() -> AiError {
    AiError::Invalid("DPAPI 密钥解密失败，请检查 Windows 用户和密钥文件".into())
}

fn crypt(data: &[u8], encrypt: bool, history: bool) -> Result<Vec<u8>, AiError> {
    let blob = |b: &[u8]| CRYPT_INTEGER_BLOB {
        cbData: b.len() as u32,
        pbData: b.as_ptr().cast_mut(),
    };
    let input = blob(data);
    // Keep the history key outside the configuration decryption domain.
    let salt = blob(b"Jarvis.D/history/v1");
    let entropy = if history { &salt } else { null() };
    let mut output = blob(&[]);
    unsafe {
        if encrypt {
            check(CryptProtectData(
                &input,
                null(),
                entropy,
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            ))?;
        } else {
            check(CryptUnprotectData(
                &input,
                null_mut(),
                entropy,
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            ))
            .map_err(|_| invalid())?;
        }
        // DPAPI returns a LocalAlloc buffer on success.
        let bytes = if output.cbData == 0 {
            vec![]
        } else {
            std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec()
        };
        LocalFree(output.pbData.cast());
        Ok(bytes)
    }
}

pub(super) fn seal(data: &[u8], history: bool) -> Result<String, AiError> {
    let bytes = crypt(data, true, history)?;
    let mut len = (bytes.len().div_ceil(3) * 4 + 1) as u32;
    let mut buf = vec![0; len as usize];
    unsafe {
        check(CryptBinaryToStringA(
            bytes.as_ptr(),
            bytes.len() as u32,
            CRYPT_STRING_BASE64 | CRYPT_STRING_NOCRLF,
            buf.as_mut_ptr(),
            &mut len,
        ))?
    }
    buf.truncate(len as usize);
    Ok(format!(
        "{PREFIX}{}",
        String::from_utf8(buf).map_err(|_| invalid())?
    ))
}

pub(super) fn unseal(text: &str, history: bool) -> Result<Vec<u8>, AiError> {
    let b = text
        .strip_prefix(PREFIX)
        .filter(|s| !s.is_empty())
        .ok_or_else(invalid)?;
    let mut len = b.len() as u32;
    let mut buf = vec![0; b.len()];
    unsafe {
        check(CryptStringToBinaryA(
            b.as_ptr(),
            len,
            CRYPT_STRING_BASE64 | CRYPT_STRING_STRICT,
            buf.as_mut_ptr(),
            &mut len,
            null_mut(),
            null_mut(),
        ))
        .map_err(|_| invalid())?
    }
    buf.truncate(len as usize);
    crypt(&buf, false, history)
}
