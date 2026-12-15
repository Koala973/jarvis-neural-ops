//! Windows-only boundary for the user-bound ledger secret.
use std::{
    io,
    mem::size_of,
    os::windows::{
        ffi::OsStrExt,
        io::{FromRawHandle, OwnedHandle},
    },
    path::Path,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{LocalFree, HLOCAL},
    Security::{
        Authorization::{
            ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
            SetNamedSecurityInfoW, SDDL_REVISION_1, SE_FILE_OBJECT,
        },
        Cryptography::{
            BCryptGenRandom, CryptProtectData, CryptUnprotectData, BCRYPT_USE_SYSTEM_PREFERRED_RNG,
            CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
        },
        GetSecurityDescriptorDacl, GetTokenInformation, TokenUser, DACL_SECURITY_INFORMATION,
        PROTECTED_DACL_SECURITY_INFORMATION, TOKEN_QUERY, TOKEN_USER,
    },
    System::Threading::{GetCurrentProcess, OpenProcessToken},
};

struct Allocation(HLOCAL);
impl Drop for Allocation {
    fn drop(&mut self) {
        // All allocations wrapped here are returned by LocalAlloc-based Win32 APIs.
        unsafe {
            LocalFree(self.0);
        }
    }
}

fn check(ok: i32) -> io::Result<()> {
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn user_sid() -> io::Result<String> {
    let mut token = null_mut();
    // The query handle and aligned TokenUser buffer outlive the SID conversion.
    unsafe {
        check(OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_QUERY,
            &mut token,
        ))?;
        let _token = OwnedHandle::from_raw_handle(token);
        let mut length = 0;
        GetTokenInformation(token, TokenUser, null_mut(), 0, &mut length);
        if (length as usize) < size_of::<TOKEN_USER>() {
            return Err(io::Error::last_os_error());
        }
        let mut buf = vec![0usize; (length as usize).div_ceil(size_of::<usize>())];
        check(GetTokenInformation(
            token,
            TokenUser,
            buf.as_mut_ptr().cast(),
            length,
            &mut length,
        ))?;
        let sid = (*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid;
        let mut text = null_mut();
        check(ConvertSidToStringSidW(sid, &mut text))?;
        let _string = Allocation(text.cast());
        let mut n = 0;
        while *text.add(n) != 0 {
            n += 1;
        }
        Ok(String::from_utf16_lossy(std::slice::from_raw_parts(
            text, n,
        )))
    }
}

pub(super) fn restrict(path: &Path) -> io::Result<()> {
    let path: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    let sddl: Vec<_> = format!("D:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;FA;;;{})", user_sid()?)
        .encode_utf16()
        .chain([0])
        .collect();
    // The DACL borrows the descriptor. Never apply a null (allow-all) DACL.
    unsafe {
        let mut descriptor = null_mut();
        check(ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            null_mut(),
        ))?;
        let _security = Allocation(descriptor);
        let (mut present, mut defaulted, mut acl) = (0, 0, null_mut());
        check(GetSecurityDescriptorDacl(
            descriptor,
            &mut present,
            &mut acl,
            &mut defaulted,
        ))?;
        if present == 0 || acl.is_null() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let code = SetNamedSecurityInfoW(
            path.as_ptr(),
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

fn dpapi(bytes: &mut [u8], protect: bool) -> io::Result<Vec<u8>> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes
            .len()
            .try_into()
            .map_err(|_| io::ErrorKind::InvalidData)?,
        pbData: bytes.as_mut_ptr(),
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: null_mut(),
    };
    // DPAPI allocates the output and borrows input for this call only.
    unsafe {
        check(if protect {
            CryptProtectData(
                &input,
                null(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        })?;
        let _allocation = Allocation(output.pbData.cast());
        if output.pbData.is_null() || output.cbData == 0 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let data = std::slice::from_raw_parts_mut(output.pbData, output.cbData as usize);
        let result = data.to_vec();
        data.fill(0);
        Ok(result)
    }
}

pub(super) fn unseal(bytes: &mut [u8]) -> io::Result<[u8; 32]> {
    dpapi(bytes, false)?
        .try_into()
        .map_err(|_| io::ErrorKind::InvalidData.into())
}

pub(super) fn generate() -> io::Result<([u8; 32], Vec<u8>)> {
    let mut key = [0; 32];
    // The system-preferred RNG needs no algorithm handle.
    let status = unsafe {
        BCryptGenRandom(
            null_mut(),
            key.as_mut_ptr(),
            key.len() as u32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    if status < 0 {
        return Err(io::Error::other(format!("BCryptGenRandom: {status:#x}")));
    }
    let sealed = dpapi(&mut key, true)?;
    Ok((key, sealed))
}

#[cfg(test)]
pub(super) fn assert_restricted(path: &Path) {
    use windows_sys::Win32::Security::Authorization::{
        ConvertSecurityDescriptorToStringSecurityDescriptorW, GetNamedSecurityInfoW,
    };
    let path: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    // Inspect the final file after rename, including the inheritance flag.
    unsafe {
        let mut descriptor = null_mut();
        assert_eq!(
            GetNamedSecurityInfoW(
                path.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
                &mut descriptor
            ),
            0
        );
        let _descriptor = Allocation(descriptor);
        let mut text = null_mut();
        let mut length = 0;
        check(ConvertSecurityDescriptorToStringSecurityDescriptorW(
            descriptor,
            SDDL_REVISION_1,
            DACL_SECURITY_INFORMATION,
            &mut text,
            &mut length,
        ))
        .unwrap();
        let _text = Allocation(text.cast());
        let sddl = String::from_utf16_lossy(std::slice::from_raw_parts(text, length as usize));
        assert!(sddl.starts_with("D:P"));
        assert_eq!(sddl.matches('(').count(), 3);
        assert!(sddl.contains("(A;;FA;;;SY)") && sddl.contains("(A;;FA;;;BA)"));
        let sid = user_sid().unwrap();
        let has_user = sddl.contains(&format!("(A;;FA;;;{sid})"))
            || (sid.ends_with("-500") && sddl.contains("(A;;FA;;;LA)"));
        assert!(has_user, "unexpected DACL SDDL: {sddl}");
    }
}
