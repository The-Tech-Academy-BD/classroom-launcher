//! Windows Credential Manager interoperability with Classroom v2.
use crate::identity::Role;

pub fn target(role: Role) -> String {
    format!("net.thetechacademy.ct183.classroom/{}/{}", role.name(), role.purpose())
}

pub fn valid_token(value: &str) -> bool {
    value.len() == 43 && value.bytes().all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'_' | b'-'))
}

#[cfg(windows)]
mod native {
    use std::{ffi::c_void, io, mem, ptr, slice};
    use super::{target, valid_token, Role};

    #[repr(C)]
    struct Credential {
        flags: u32,
        kind: u32,
        target: *mut u16,
        comment: *mut u16,
        last_written: [u32; 2],
        blob_size: u32,
        blob: *mut u8,
        persist: u32,
        attribute_count: u32,
        attributes: *mut c_void,
        alias: *mut u16,
        user: *mut u16,
    }

    #[link(name = "Advapi32")]
    extern "system" {
        fn CredReadW(target: *const u16, kind: u32, flags: u32, credential: *mut *mut Credential) -> i32;
        fn CredWriteW(credential: *const Credential, flags: u32) -> i32;
        fn CredDeleteW(target: *const u16, kind: u32, flags: u32) -> i32;
        fn CredFree(buffer: *mut c_void);
    }

    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain([0]).collect()
    }

    fn missing() -> bool {
        io::Error::last_os_error().raw_os_error() == Some(1168)
    }

    pub fn read(role: Role) -> Result<Option<String>, String> {
        let path = wide(&target(role));
        let mut credential = ptr::null_mut();
        // The target buffer outlives the call. Only the documented allocated
        // result is dereferenced and it is released by the same Windows API.
        if unsafe { CredReadW(path.as_ptr(), 1, 0, &mut credential) } == 0 {
            return if missing() { Ok(None) } else { Err("Windows could not read the saved Classroom approval.".into()) };
        }
        if credential.is_null() {
            return Err("Windows returned an invalid Classroom approval.".into());
        }
        let value = unsafe {
            let record = &*credential;
            let value = if record.blob_size == 43 && !record.blob.is_null() {
                std::str::from_utf8(slice::from_raw_parts(record.blob, 43))
                    .ok().filter(|value| valid_token(value)).map(str::to_owned)
            } else {
                None
            };
            CredFree(credential.cast());
            value
        };
        value.map(Some).ok_or_else(|| "Windows returned an invalid Classroom approval.".into())
    }

    pub fn write(role: Role, refresh: &str) -> Result<(), String> {
        if !valid_token(refresh) {
            return Err("The portal returned an invalid Classroom approval.".into());
        }
        let mut path = wide(&target(role));
        let mut username = wide(role.name());
        let mut blob = refresh.as_bytes().to_vec();
        // CREDENTIALW is plain C data with optional pointers initialized to
        // NULL. Every non-null field points to a buffer owned by this call.
        let mut credential: Credential = unsafe { mem::zeroed() };
        credential.kind = 1;
        credential.target = path.as_mut_ptr();
        credential.blob_size = blob.len() as u32;
        credential.blob = blob.as_mut_ptr();
        credential.persist = 2;
        credential.user = username.as_mut_ptr();
        if unsafe { CredWriteW(&credential, 0) } == 0 {
            return Err("Windows could not remember this Classroom approval.".into());
        }
        Ok(())
    }

    pub fn delete(role: Role) -> Result<(), String> {
        let path = wide(&target(role));
        if unsafe { CredDeleteW(path.as_ptr(), 1, 0) } == 0 && !missing() {
            return Err("Windows could not remove the saved Classroom approval.".into());
        }
        Ok(())
    }
}

#[cfg(target_os = "macos")]
mod native {
    pub use crate::mac_keychain::{delete, read, write};
}

#[cfg(not(any(windows, target_os = "macos")))]
mod native {
    use super::Role;
    pub fn read(_: Role) -> Result<Option<String>, String> {
        Err("Private-device storage requires Windows Credential Manager.".into())
    }
    pub fn write(_: Role, _: &str) -> Result<(), String> {
        Err("Private-device storage requires Windows Credential Manager.".into())
    }
    pub fn delete(_: Role) -> Result<(), String> {
        Err("Private-device storage requires Windows Credential Manager.".into())
    }
}

pub use native::{delete, read, write};
