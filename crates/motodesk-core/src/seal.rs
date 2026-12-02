//! Text that has to be written where anyone able to read the disk could read it, a session's
//! tokens: it is sealed for the Windows account that writes it (DPAPI). Another account of the
//! PC, or someone holding a copy of the file, cannot read it.
//!
//! The app is made for Windows. Elsewhere (the tests run on other systems) there is nothing to
//! seal with, and the text is only marked as left as it was.

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;

#[cfg(windows)]
const MARK: &str = "dpapi:";
#[cfg(not(windows))]
const MARK: &str = "plain:";

/// `text` as it can be written down. `None` when the system refuses to seal it: it must then
/// not be written at all.
pub fn seal(text: &str) -> Option<String> {
    system::protect(text.as_bytes()).map(|sealed| format!("{MARK}{}", STANDARD.encode(sealed)))
}

/// What [`seal`] was given. `None` for anything else, and for what another account sealed.
pub fn open(sealed: &str) -> Option<String> {
    let bytes = STANDARD.decode(sealed.strip_prefix(MARK)?).ok()?;
    String::from_utf8(system::unprotect(&bytes)?).ok()
}

#[cfg(windows)]
mod system {
    use std::ptr::{null, null_mut};

    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    pub fn protect(bytes: &[u8]) -> Option<Vec<u8>> {
        // SAFETY: the pointers given are valid for the call, and it writes only to `out`.
        run(bytes, |input, out| unsafe {
            CryptProtectData(input, null(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, out)
        })
    }

    pub fn unprotect(bytes: &[u8]) -> Option<Vec<u8>> {
        // SAFETY: as above; no description is asked for.
        run(bytes, |input, out| unsafe {
            CryptUnprotectData(input, null_mut(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, out)
        })
    }

    fn run(bytes: &[u8], call: impl FnOnce(*const CRYPT_INTEGER_BLOB, *mut CRYPT_INTEGER_BLOB) -> i32) -> Option<Vec<u8>> {
        let input = CRYPT_INTEGER_BLOB { cbData: u32::try_from(bytes.len()).ok()?, pbData: bytes.as_ptr().cast_mut() };
        let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
        if call(&input, &mut out) == 0 || out.pbData.is_null() {
            return None;
        }
        // SAFETY: on success the system hands back `cbData` bytes it allocated, freed here once
        // they are copied.
        let answer = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize) }.to_vec();
        unsafe { LocalFree(out.pbData.cast()) };
        Some(answer)
    }
}

#[cfg(not(windows))]
mod system {
    pub fn protect(bytes: &[u8]) -> Option<Vec<u8>> {
        Some(bytes.to_vec())
    }

    pub fn unprotect(bytes: &[u8]) -> Option<Vec<u8>> {
        Some(bytes.to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_sealed_is_found_again_and_nothing_else_opens() {
        let text = "un jeton de session — é";
        let sealed = seal(text).unwrap();
        assert_eq!(open(&sealed).as_deref(), Some(text));
        assert_eq!(open(text), None);
        assert_eq!(open("dpapi:pas du base64"), None);
        assert_eq!(open(""), None);
    }

    #[cfg(windows)]
    #[test]
    fn what_is_sealed_cannot_be_read_and_cannot_be_changed() {
        let sealed = seal("jeton-très-secret").unwrap();
        let bytes = STANDARD.decode(sealed.strip_prefix(MARK).unwrap()).unwrap();
        assert!(!bytes.windows(5).any(|part| part == b"jeton"));
        let mut changed = bytes.clone();
        let last = changed.len() - 1;
        changed[last] ^= 1;
        assert_eq!(open(&format!("{MARK}{}", STANDARD.encode(changed))), None);
    }
}
