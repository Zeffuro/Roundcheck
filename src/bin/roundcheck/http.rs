use std::{
    ffi::c_void,
    io::{self, Read},
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows_sys::{Win32::Networking::WinHttp::*, w};

pub(super) fn download(host: &str, path: &str, limit: u64) -> io::Result<Vec<u8>> {
    let host: Vec<_> = host.encode_utf16().chain([0]).collect();
    let deadline = Instant::now() + Duration::from_secs(15);
    let session = session()?;
    let connection = Handle::new(unsafe { WinHttpConnect(session.0, host.as_ptr(), 443, 0) })?;
    let body = response(&connection, path, deadline)?;
    let mut bytes = Vec::new();
    body.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(bytes)
}
pub fn roster() -> io::Result<Vec<u8>> {
    download(
        "raw.githubusercontent.com",
        "/Zeffuro/Roundcheck/main/data/roster.json",
        crate::roster::LIMIT,
    )
}
pub fn move_data() -> io::Result<Vec<u8>> {
    download(
        "raw.githubusercontent.com",
        "/Zeffuro/Roundcheck/main/data/moves.json",
        crate::move_data::LIMIT,
    )
}
pub fn dustloop(path: &str) -> Result<Vec<u8>, String> {
    download("www.dustloop.com", path, 1_048_576).map_err(|e| format!("Dustloop unavailable ({e})"))
}
pub(super) struct Handle(*mut c_void);

impl Handle {
    fn new(raw: *mut c_void) -> io::Result<Self> {
        if raw.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self(raw))
        }
    }

    fn option(&self, key: u32, value: u32) -> io::Result<()> {
        check(unsafe {
            WinHttpSetOption(
                self.0,
                key,
                (&raw const value).cast(),
                size_of::<u32>() as u32,
            )
        })
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn check(ok: i32) -> io::Result<()> {
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

pub(super) fn session() -> io::Result<Handle> {
    unsafe {
        let session = Handle::new(WinHttpOpen(
            w!("Roundcheck"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            null(),
            null(),
            0,
        ))?;
        check(WinHttpSetTimeouts(session.0, 4000, 5000, 5000, 5000))?;
        session.option(WINHTTP_OPTION_CONNECT_RETRIES, 1)?;
        Ok(session)
    }
}

pub(super) fn connect(session: &Handle) -> io::Result<Handle> {
    Handle::new(unsafe { WinHttpConnect(session.0, w!("www.guiltygear.com"), 443, 0) })
}

pub(super) struct Response {
    pub(super) request: Handle,
    pub(super) deadline: Instant,
}

impl Read for Response {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if Instant::now() >= self.deadline {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let mut read = 0;
        check(unsafe {
            WinHttpReadData(
                self.request.0,
                buf.as_mut_ptr().cast(),
                buf.len().min(16384) as u32,
                &mut read,
            )
        })?;
        Ok(read as usize)
    }
}

pub(super) fn request(connection: &Handle, name: &str) -> io::Result<Handle> {
    let path: Vec<_> = name.encode_utf16().chain([0]).collect();
    let request = Handle::new(unsafe {
        WinHttpOpenRequest(
            connection.0,
            w!("GET"),
            path.as_ptr(),
            null(),
            null(),
            null(),
            WINHTTP_FLAG_SECURE | WINHTTP_FLAG_REFRESH,
        )
    })?;
    request.option(
        WINHTTP_OPTION_DISABLE_FEATURE,
        WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_AUTHENTICATION | WINHTTP_DISABLE_COOKIES,
    )?;
    Ok(request)
}

pub(super) fn response(connection: &Handle, name: &str, deadline: Instant) -> io::Result<Response> {
    let (status, response) = receive(connection, name, deadline)?;
    check_status(status)?;
    Ok(response)
}

fn receive(connection: &Handle, name: &str, deadline: Instant) -> io::Result<(u32, Response)> {
    if Instant::now() >= deadline {
        return Err(io::ErrorKind::TimedOut.into());
    }
    let request = request(connection, name)?;
    let mut status = 0u32;
    let mut size = size_of::<u32>() as u32;
    unsafe {
        check(WinHttpSendRequest(request.0, null(), 0, null(), 0, 0, 0))?;
        check(WinHttpReceiveResponse(request.0, null_mut()))?;
        check(WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            (&raw mut status).cast(),
            &mut size,
            null_mut(),
        ))?;
    }
    Ok((status, Response { request, deadline }))
}

pub(super) fn release_asset(path: &str, size: usize) -> io::Result<Vec<u8>> {
    let session = session()?;
    let deadline = Instant::now() + Duration::from_secs(90);
    let connect = |host: &str| {
        let wide = host.encode_utf16().chain([0]).collect::<Vec<_>>();
        Handle::new(unsafe { WinHttpConnect(session.0, wide.as_ptr(), 443, 0) })
    };
    let origin = connect("github.com")?;
    let (status, resp) = receive(&origin, path, deadline)?;
    let cdn;
    let body = if matches!(status, 301 | 302 | 303 | 307 | 308) {
        let mut buf = [0u16; 8192];
        let mut n = size_of_val(&buf) as u32;
        check(unsafe {
            WinHttpQueryHeaders(
                resp.request.0,
                WINHTTP_QUERY_LOCATION,
                null(),
                buf.as_mut_ptr().cast(),
                &mut n,
                null_mut(),
            )
        })?;
        let url =
            String::from_utf16(&buf[..n as usize / 2]).map_err(|_| io::ErrorKind::InvalidData)?;
        let (host, path) = url
            .strip_prefix("https://")
            .and_then(|s| s.split_once('/'))
            .ok_or(io::ErrorKind::InvalidData)?;
        if !matches!(
            host,
            "release-assets.githubusercontent.com" | "objects.githubusercontent.com"
        ) || !path.bytes().all(|b| b.is_ascii_graphic() && b != b'\\')
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        cdn = connect(host)?;
        response(&cdn, &format!("/{path}"), deadline)?
    } else {
        check_status(status)?;
        resp
    };
    let mut bytes = Vec::new();
    body.take(size as u64 + 1).read_to_end(&mut bytes)?;
    Ok(bytes)
}

pub(super) fn check_status(status: u32) -> io::Result<()> {
    match status {
        200 => Ok(()),
        404 | 410 => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("HTTP {status}"),
        )),
        _ => Err(io::Error::other(format!("HTTP {status}"))),
    }
}
