//! Private-device approval in the macOS Keychain. Never prompts during lookup.
use crate::{device::valid_token, identity::Role};
use std::ffi::c_void;

type Cf = *const c_void;
const NOT_FOUND: i32 = -25300;
const DUPLICATE: i32 = -25299;
const UTF8: u32 = 0x0800_0100;
const SERVICE: &str = "net.thetechacademy.ct183.classroom-native.v1";

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    static kCFBooleanTrue: Cf;
    static kCFTypeDictionaryKeyCallBacks: u8;
    static kCFTypeDictionaryValueCallBacks: u8;
    fn CFStringCreateWithBytes(
        allocator: Cf, value: *const u8, size: isize, encoding: u32, external: bool,
    ) -> Cf;
    fn CFDataCreate(allocator: Cf, bytes: *const u8, size: isize) -> Cf;
    fn CFDataGetLength(data: Cf) -> isize;
    fn CFDataGetBytePtr(data: Cf) -> *const u8;
    fn CFDictionaryCreate(
        allocator: Cf, keys: *const Cf, values: *const Cf, count: isize,
        key_callbacks: Cf, value_callbacks: Cf,
    ) -> Cf;
    fn CFGetTypeID(value: Cf) -> usize;
    fn CFDataGetTypeID() -> usize;
    fn CFRelease(value: Cf);
}

#[link(name = "Security", kind = "framework")]
extern "C" {
    static kSecClass: Cf;
    static kSecClassGenericPassword: Cf;
    static kSecAttrService: Cf;
    static kSecAttrAccount: Cf;
    static kSecValueData: Cf;
    static kSecReturnData: Cf;
    static kSecUseAuthenticationUI: Cf;
    static kSecUseAuthenticationUIFail: Cf;
    fn SecItemCopyMatching(query: Cf, result: *mut Cf) -> i32;
    fn SecItemAdd(query: Cf, result: *mut Cf) -> i32;
    fn SecItemUpdate(query: Cf, update: Cf) -> i32;
    fn SecItemDelete(query: Cf) -> i32;
}

struct Owned(Cf);
impl Owned {
    fn new(value: Cf) -> Result<Self, String> {
        if value.is_null() { Err("macOS Keychain is unavailable.".into()) } else { Ok(Self(value)) }
    }

    fn string(text: &str) -> Result<Self, String> {
        Self::new(unsafe { CFStringCreateWithBytes(std::ptr::null(), text.as_ptr(), text.len() as isize, UTF8, false) })
    }

    // The referenced CF keys/values outlive the associated immediate Security call.
    fn query(entries: &[(Cf, Cf)]) -> Result<Self, String> {
        let (keys, values): (Vec<_>, Vec<_>) = entries.iter().copied().unzip();
        Self::new(unsafe {
            CFDictionaryCreate(std::ptr::null(), keys.as_ptr(), values.as_ptr(), keys.len() as isize,
                               std::ptr::addr_of!(kCFTypeDictionaryKeyCallBacks).cast(),
                               std::ptr::addr_of!(kCFTypeDictionaryValueCallBacks).cast())
        })
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        unsafe { CFRelease(self.0) };
    }
}

fn scoped<T>(role: Role, operation: impl FnOnce(&[(Cf, Cf)]) -> Result<T, String>) -> Result<T, String> {
    let service = Owned::string(SERVICE)?;
    let account = Owned::string(&format!("{}/{}", role.name(), role.purpose()))?;
    operation(unsafe { &[
        (kSecClass, kSecClassGenericPassword), (kSecAttrService, service.0), (kSecAttrAccount, account.0),
        (kSecUseAuthenticationUI, kSecUseAuthenticationUIFail),
    ] })
}

pub fn read(role: Role) -> Result<Option<String>, String> {
    scoped(role, |identity| unsafe {
        let mut fields = identity.to_vec();
        fields.push((kSecReturnData, kCFBooleanTrue));
        let query = Owned::query(&fields)?;
        let mut result = std::ptr::null();
        let status = SecItemCopyMatching(query.0, &mut result);
        if status == NOT_FOUND { return Ok(None); }
        if status != 0 { return Err("Saved access could not be opened. Unlock your login Keychain or sign in for this session.".into()); }
        let data = Owned::new(result)?;
        if CFGetTypeID(data.0) != CFDataGetTypeID() {
            return Err("Saved Classroom approval is invalid.".into());
        }
        let length = CFDataGetLength(data.0);
        if !(1..=256).contains(&length) { return Err("Saved Classroom approval is invalid.".into()); }
        let bytes = CFDataGetBytePtr(data.0);
        if bytes.is_null() { return Err("Saved Classroom approval is invalid.".into()); }
        let value = std::str::from_utf8(std::slice::from_raw_parts(bytes, length as usize))
            .map_err(|_| "Saved Classroom approval is invalid.")?;
        if !valid_token(value) { return Err("Saved Classroom approval is invalid.".into()); }
        Ok(Some(value.to_owned()))
    })
}

pub fn write(role: Role, token: &str) -> Result<(), String> {
    if !valid_token(token) { return Err("This Classroom approval is invalid.".into()); }
    scoped(role, |identity| unsafe {
        let value = Owned::new(CFDataCreate(std::ptr::null(), token.as_ptr(), token.len() as isize))?;
        let mut fields = identity.to_vec();
        fields.push((kSecValueData, value.0));
        let query = Owned::query(&fields)?;
        let mut status = SecItemAdd(query.0, std::ptr::null_mut());
        if status == DUPLICATE {
            let key = Owned::query(identity)?;
            let update = Owned::query(&[(kSecValueData, value.0)])?;
            status = SecItemUpdate(key.0, update.0);
        }
        if status == 0 { Ok(()) } else { Err("macOS Keychain could not save this private approval.".into()) }
    })
}

pub fn delete(role: Role) -> Result<(), String> {
    scoped(role, |identity| unsafe {
        let key = Owned::query(identity)?;
        let status = SecItemDelete(key.0);
        if status == 0 || status == NOT_FOUND { Ok(()) } else { Err("macOS Keychain could not forget this private approval.".into()) }
    })
}
