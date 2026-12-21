//! Windows: per-user registry settings and non-roaming Credential Manager entries.
use super::{Error, Result};
use std::ptr::null_mut;
use windows_sys::Win32::{
    Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS},
    Security::Credentials::{
        CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree,
        CredReadW, CredWriteW,
    },
    System::Registry::{
        HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
    },
};
use zeroize::Zeroize;

/// Encode a native application-owned name or JSON string, including its terminating NUL.
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// Read the exact UTF-16 registry value, handling a missing key separately from access errors.
pub(super) fn read_preference(domain: &str, key: &str) -> Result<Option<String>> {
    let path = wide(&format!(r"Software\{domain}"));
    let name = wide(key);
    let mut size = 0;
    // SAFETY: both names are NUL-terminated. The first call requests the required buffer size only.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            path.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            null_mut(),
            &mut size,
        )
    };
    if status == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    if status != ERROR_SUCCESS || size == 0 || !size.is_multiple_of(2) {
        return Err(Error::Preferences);
    }
    let mut buf = vec![0u16; size as usize / 2];
    // SAFETY: the buffer has exactly size bytes. A growing value returns an error instead of overflowing.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            path.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            buf.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if status != ERROR_SUCCESS || !size.is_multiple_of(2) {
        return Err(Error::Preferences);
    }
    buf.truncate(size as usize / 2);
    if buf.pop() != Some(0) {
        return Err(Error::Preferences);
    }
    String::from_utf16(&buf)
        .map(Some)
        .map_err(|_| Error::Preferences)
}

/// Replace the single per-user preference value. No JSON file is created beside business data.
pub(super) fn write_preference(domain: &str, key: &str, value: Option<&str>) -> Result<()> {
    let path = wide(&format!(r"Software\{domain}"));
    let name = wide(key);
    let status = if let Some(text) = value {
        let bytes = wide(text);
        let size = u32::try_from(std::mem::size_of_val(bytes.as_slice()))
            .map_err(|_| Error::Preferences)?;
        // SAFETY: the names and REG_SZ data are terminated and valid for this synchronous call.
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                path.as_ptr(),
                name.as_ptr(),
                REG_SZ,
                bytes.as_ptr().cast(),
                size,
            )
        }
    } else {
        // SAFETY: only the named value under the application subkey is removed.
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, path.as_ptr(), name.as_ptr()) }
    };
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(Error::Preferences)
    }
}

/// Store an opaque blob for the current user on this machine, with no command-line exposure.
pub(in crate::storage) fn put_secret(service: &str, account: &str, bytes: &[u8]) -> Result<()> {
    let mut name = wide(&format!("{service}/{account}"));
    let entry = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: name.as_mut_ptr(),
        CredentialBlobSize: bytes.len().try_into().map_err(|_| Error::KeyStore)?,
        CredentialBlob: bytes.as_ptr().cast_mut(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        ..Default::default()
    };
    // SAFETY: CredWriteW consumes input only; name and bytes live throughout the call.
    if unsafe { CredWriteW(&entry, 0) } == 0 {
        Err(Error::KeyStore)
    } else {
        Ok(())
    }
}

/// Copy the exact Credential Manager blob and release the OS allocation on every successful read.
pub(super) fn get_secret(service: &str, account: &str) -> Result<Vec<u8>> {
    read_blob(service, account).map_err(|_| Error::KeyStore)
}

pub(in crate::storage) fn read_blob(
    service: &str,
    account: &str,
) -> std::result::Result<Vec<u8>, u32> {
    let name = wide(&format!("{service}/{account}"));
    let mut entry = null_mut::<CREDENTIALW>();
    // SAFETY: CredReadW returns a single OS-owned allocation including the indicated blob.
    unsafe {
        if CredReadW(name.as_ptr(), CRED_TYPE_GENERIC, 0, &mut entry) == 0 {
            return Err(windows_sys::Win32::Foundation::GetLastError());
        }
        if entry.is_null() {
            return Err(windows_sys::Win32::Foundation::ERROR_INVALID_DATA);
        }
        let data = &*entry;
        let result = if data.CredentialBlob.is_null() || data.CredentialBlobSize == 0 {
            Err(windows_sys::Win32::Foundation::ERROR_INVALID_DATA)
        } else {
            let bytes = std::slice::from_raw_parts_mut(
                data.CredentialBlob,
                data.CredentialBlobSize as usize,
            );
            let copy = bytes.to_vec();
            bytes.zeroize();
            Ok(copy)
        };
        CredFree(entry.cast());
        result
    }
}

/// Remove only this app's exact generic credential from the current user's vault.
pub(super) fn remove_secret(service: &str, account: &str) -> Result<()> {
    let name = wide(&format!("{service}/{account}"));
    // SAFETY: the generated name is NUL-terminated and remains live for the call.
    if unsafe { CredDeleteW(name.as_ptr(), CRED_TYPE_GENERIC, 0) } == 0 {
        Err(Error::KeyStore)
    } else {
        Ok(())
    }
}

/// Install a protected owner-only DACL on the empty temporary file before
/// writing any data. Reopen by handle, not by a replaceable path.
pub(in crate::storage) fn protect(file: &std::fs::File) -> Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::{
        Foundation::{CloseHandle, INVALID_HANDLE_VALUE, LocalFree},
        Security::{
            Authorization::{
                ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
            },
            DACL_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION,
            SetKernelObjectSecurity,
        },
        Storage::FileSystem::{
            FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, ReOpenFile, WRITE_DAC,
        },
    };
    let sddl = wide("D:P(A;;FA;;;OW)");
    let mut descriptor = null_mut();
    // SAFETY: valid NUL-terminated SDDL. The descriptor and the second handle
    // are both released here; ownership of the original File never changes.
    unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            null_mut(),
        ) == 0
        {
            return Err(Error::UnsafePath);
        }
        let h = ReOpenFile(
            file.as_raw_handle(),
            WRITE_DAC,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            0,
        );
        let ok = h != INVALID_HANDLE_VALUE
            && SetKernelObjectSecurity(
                h,
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                descriptor,
            ) != 0;
        if h != INVALID_HANDLE_VALUE {
            CloseHandle(h);
        }
        LocalFree(descriptor);
        if !ok {
            return Err(Error::UnsafePath);
        }
    }
    Ok(())
}
