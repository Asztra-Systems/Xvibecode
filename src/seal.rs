//! Makes bytes unreadable for everybody but this user of Windows. Windows has the keys and does all of it. Nothing here
//! falls back to anything else: what cannot be protected is not written.

#[cfg(windows)]
#[allow(unsafe_code)]
mod windows {
    use std::io;
    use std::ptr::{null, null_mut};

    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    };

    /// What Windows made. It is Windows that takes it back.
    struct Made(CRYPT_INTEGER_BLOB);

    impl Drop for Made {
        fn drop(&mut self) {
            // SAFETY: this came from the call below and goes nowhere else. Nothing is fine as well.
            unsafe { LocalFree(self.0.pbData.cast()) };
        }
    }

    fn call(bytes: &[u8], call: impl Fn(&CRYPT_INTEGER_BLOB, &mut CRYPT_INTEGER_BLOB) -> i32) -> io::Result<Vec<u8>> {
        let length = u32::try_from(bytes.len()).map_err(|_| io::Error::other("It is too large to be protected."))?;
        let given = CRYPT_INTEGER_BLOB { cbData: length, pbData: bytes.as_ptr().cast_mut() };
        let mut made = Made(CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() });
        if call(&given, &mut made.0) == 0 {
            return Err(io::Error::last_os_error());
        }
        if made.0.pbData.is_null() {
            return Ok(Vec::new());
        }
        // SAFETY: Windows says that so many bytes are there. They are copied before they are given back.
        Ok(unsafe { std::slice::from_raw_parts(made.0.pbData, made.0.cbData as usize) }.to_vec())
    }

    // For this user, not for everybody on the computer, without a name that says what it is, and Windows may not ask.
    pub fn protect(bytes: &[u8]) -> io::Result<Vec<u8>> {
        // SAFETY: both blobs outlive the call, and the first is only read. The rest may be null.
        call(bytes, |given, made| unsafe {
            CryptProtectData(given, null(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, made)
        })
    }

    pub fn open(bytes: &[u8]) -> io::Result<Vec<u8>> {
        // SAFETY: as above.
        call(bytes, |given, made| unsafe {
            CryptUnprotectData(given, null_mut(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, made)
        })
    }
}

#[cfg(windows)]
pub use windows::{open, protect};

/// Only Windows has this. Elsewhere unsaved text is not kept, which is better than to keep it for everybody to read.
#[cfg(not(windows))]
pub fn protect(_: &[u8]) -> std::io::Result<Vec<u8>> {
    Err(std::io::ErrorKind::Unsupported.into())
}

#[cfg(not(windows))]
pub use protect as open;

/// Whether there is protection at all.
pub const IS_THERE: bool = cfg!(windows);

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn what_is_protected_says_nothing_and_comes_back() {
        for text in [&b""[..], b"text", &[7; 70_000]] {
            let sealed = protect(text).unwrap();
            assert_eq!(open(&sealed).unwrap(), text);
            assert_ne!(protect(text).unwrap(), sealed, "each time another one");
        }
        let secret = b"some words that nobody else should read";
        let sealed = protect(secret).unwrap();
        assert!(!sealed.windows(5).any(|part| secret.windows(5).any(|word| word == part)));
        assert!(open(&sealed[..sealed.len() - 1]).is_err() && open(b"nothing").is_err() && open(b"").is_err());
    }
}
