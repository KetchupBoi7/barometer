//! Fetches things with Windows' own web client, which also brings its
//! certificate checks and proxy settings.

use std::ffi::c_void;
use std::ptr::null_mut;

use windows::core::{w, Error, Result, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Networking::WinHttp::*;

/// How long each step may take, in milliseconds.
const PATIENCE: i32 = 15_000;
const NEAR_PATIENCE: i32 = 2_000;

struct Handle(*mut c_void);

impl Handle {
    fn new(handle: *mut c_void) -> Result<Self> {
        if handle.is_null() {
            return Err(Error::from_thread());
        }
        Ok(Self(handle))
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

struct Address {
    secure: bool,
    host: HSTRING,
    port: u16,
    /// With the part after a question mark.
    path: HSTRING,
}

impl Address {
    fn parse(url: &str) -> Result<Self> {
        let url: Vec<u16> = url.encode_utf16().collect();
        // Lengths other than zero ask for pointers into the address itself.
        let mut parts = URL_COMPONENTS {
            dwStructSize: std::mem::size_of::<URL_COMPONENTS>() as u32,
            dwHostNameLength: u32::MAX,
            dwUrlPathLength: u32::MAX,
            dwExtraInfoLength: u32::MAX,
            ..Default::default()
        };
        unsafe { WinHttpCrackUrl(&url, 0, &mut parts)? };
        let text = |start: PWSTR, length: u32| {
            if start.is_null() || length == 0 {
                return HSTRING::new();
            }
            let words = unsafe { std::slice::from_raw_parts(start.0, length as usize) };
            HSTRING::from_wide(words)
        };
        Ok(Self {
            secure: parts.nScheme == WINHTTP_INTERNET_SCHEME_HTTPS,
            host: text(parts.lpszHostName, parts.dwHostNameLength),
            port: parts.nPort,
            // The rest of the address follows the path.
            path: text(
                parts.lpszUrlPath,
                parts.dwUrlPathLength + parts.dwExtraInfoLength,
            ),
        })
    }
}

/// Why nothing came back.
pub enum Problem {
    Unreachable(Error),
    TooLarge,
    Stopped,
}

pub struct Reply {
    pub status: u32,
    pub body: Vec<u8>,
}

/// Where the other side is, which decides about proxies and patience.
#[derive(Clone, Copy, PartialEq)]
pub enum Place {
    Internet,
    /// This PC or the home network.
    Near,
}

/// Fetches at most `limit` bytes. `progress` hears how many arrived so far, and
/// returns false to stop.
pub fn fetch(
    url: &str,
    place: Place,
    limit: usize,
    mut progress: impl FnMut(usize) -> bool,
) -> std::result::Result<Reply, Problem> {
    let request = send(url, place).map_err(Problem::Unreachable)?;
    let mut reply = Reply {
        status: status(&request).map_err(Problem::Unreachable)?,
        body: Vec::new(),
    };
    let mut chunk = vec![0u8; 64 * 1024];
    loop {
        let mut read = 0;
        unsafe {
            WinHttpReadData(
                request.request.0,
                chunk.as_mut_ptr().cast(),
                chunk.len() as u32,
                &mut read,
            )
        }
        .map_err(Problem::Unreachable)?;
        if read == 0 {
            return Ok(reply);
        }
        reply.body.extend_from_slice(&chunk[..read as usize]);
        if reply.body.len() > limit {
            return Err(Problem::TooLarge);
        }
        if !progress(reply.body.len()) {
            return Err(Problem::Stopped);
        }
    }
}

/// What another program on this PC or on the home network answers.
pub fn fetch_near(url: &str) -> Option<Vec<u8>> {
    let reply = fetch(url, Place::Near, 8 << 20, |_| true).ok()?;
    (reply.status == 200).then_some(reply.body)
}

/// Closed in this order.
struct Request {
    request: Handle,
    _connection: Handle,
    _session: Handle,
}

fn send(url: &str, place: Place) -> Result<Request> {
    let address = Address::parse(url)?;
    // Says which program asks, as GitHub wants, and nothing about the user.
    let agent = HSTRING::from(concat!("barometer/", env!("CARGO_PKG_VERSION")));
    let none = PCWSTR::null();
    unsafe {
        let (proxy, patience) = match place {
            Place::Internet => (WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PATIENCE),
            Place::Near => (WINHTTP_ACCESS_TYPE_NO_PROXY, NEAR_PATIENCE),
        };
        let session = Handle::new(WinHttpOpen(&agent, proxy, none, none, 0))?;
        WinHttpSetTimeouts(session.0, patience, patience, patience, patience)?;
        let connection = WinHttpConnect(session.0, &address.host, address.port, 0);
        let connection = Handle::new(connection)?;
        let secure = if address.secure {
            WINHTTP_FLAG_SECURE
        } else {
            Default::default()
        };
        // Follows GitHub to where it keeps the files, but never from HTTPS to
        // HTTP: that is how Windows does it unless told otherwise.
        let request = Handle::new(WinHttpOpenRequest(
            connection.0,
            w!("GET"),
            &address.path,
            none,
            none,
            std::ptr::null(),
            secure,
        ))?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0)?;
        WinHttpReceiveResponse(request.0, null_mut())?;
        Ok(Request {
            request,
            _connection: connection,
            _session: session,
        })
    }
}

fn status(request: &Request) -> Result<u32> {
    let mut status = 0u32;
    let mut size = std::mem::size_of_val(&status) as u32;
    unsafe {
        WinHttpQueryHeaders(
            request.request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&raw mut status).cast()),
            &mut size,
            null_mut(),
        )?;
    }
    Ok(status)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_addresses_apart() {
        let address = Address::parse("https://example.com/a/b?c=d").unwrap();
        assert!(address.secure && address.port == 443);
        assert_eq!(address.host.to_string_lossy(), "example.com");
        assert_eq!(address.path.to_string_lossy(), "/a/b?c=d");
        let address = Address::parse("http://localhost:8123/x").unwrap();
        assert!(!address.secure && address.port == 8123);
        assert!(Address::parse("not an address").is_err());
    }
}
