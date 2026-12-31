//! Reads the shared memory of other programs.

use std::time::{SystemTime, UNIX_EPOCH};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows::Win32::Globalization::{MultiByteToWideChar, CP_ACP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS};
use windows::Win32::System::Memory::{
    MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, VirtualQuery, FILE_MAP_READ,
    MEMORY_BASIC_INFORMATION,
};
use windows::Win32::System::Threading::{
    OpenMutexW, ReleaseMutex, WaitForSingleObject, MUTEX_MODIFY_STATE, SYNCHRONIZATION_SYNCHRONIZE,
};

/// More than any program shares.
const LARGEST: usize = 64 << 20;

struct Owned(HANDLE);

impl Drop for Owned {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// A copy of everything in it, taken while its owner isn't writing. Without a
/// lock, two looks at the start show whether it was.
pub fn copy(name: PCWSTR, lock: Option<PCWSTR>) -> Option<Vec<u8>> {
    unsafe {
        let mapping = Owned(OpenFileMappingW(FILE_MAP_READ.0, false, name).ok()?);
        let rights = SYNCHRONIZATION_SYNCHRONIZE | MUTEX_MODIFY_STATE;
        let mutex = lock.and_then(|name| OpenMutexW(rights, false, name).ok());
        let mutex = mutex.map(Owned);
        if let Some(mutex) = &mutex {
            let wait = WaitForSingleObject(mutex.0, 50);
            if wait != WAIT_OBJECT_0 && wait != WAIT_ABANDONED {
                return None;
            }
        }
        let view = MapViewOfFile(mapping.0, FILE_MAP_READ, 0, 0, 0);
        let mut copy = None;
        if !view.Value.is_null() {
            let mut region = MEMORY_BASIC_INFORMATION::default();
            let known = VirtualQuery(
                Some(view.Value),
                &mut region,
                std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
            );
            if known != 0 && region.RegionSize <= LARGEST {
                let bytes = std::slice::from_raw_parts(view.Value.cast::<u8>(), region.RegionSize);
                let first = bytes.to_vec();
                let intact = mutex.is_some() || bytes.get(..48) == first.get(..48);
                copy = intact.then_some(first);
            }
            let _ = UnmapViewOfFile(view);
        }
        if let Some(mutex) = &mutex {
            let _ = ReleaseMutex(mutex.0);
        }
        copy
    }
}

/// These programs store names in the system's legacy encoding.
pub fn decode(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    let mut wide = vec![0u16; bytes.len()];
    let length = unsafe {
        MultiByteToWideChar(
            CP_ACP,
            MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0),
            bytes,
            Some(&mut wide),
        )
    };
    String::from_utf16_lossy(&wide[..length.max(0) as usize])
}

/// Seconds since 1970.
pub fn unix_time() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::w;
    use windows::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows::Win32::System::Memory::{CreateFileMappingW, FILE_MAP_WRITE, PAGE_READWRITE};

    #[test]
    fn copies_what_another_program_shares() {
        let name = w!("Local\\barometer-test-shared");
        assert!(copy(name, None).is_none());
        unsafe {
            let mapping =
                CreateFileMappingW(INVALID_HANDLE_VALUE, None, PAGE_READWRITE, 0, 5000, name);
            let mapping = Owned(mapping.unwrap());
            let view = MapViewOfFile(mapping.0, FILE_MAP_WRITE, 0, 0, 0);
            view.Value.cast::<[u8; 5]>().write(*b"hello");
            let bytes = copy(name, Some(w!("Local\\barometer-test-no-lock"))).unwrap();
            assert_eq!((&bytes[..5], bytes.len()), (&b"hello"[..], 8192));
            let _ = UnmapViewOfFile(view);
        }
        assert_eq!(decode(b"plain"), "plain");
        assert_eq!(decode(b""), "");
    }
}
