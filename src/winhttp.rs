//! Minimal HTTPS GET client built on WinHTTP (no TLS crate needed).

use std::ffi::c_void;
use std::mem::size_of;
use windows::Win32::Foundation::GetLastError;
use windows::Win32::Networking::WinHttp::{
    INTERNET_DEFAULT_HTTPS_PORT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ADDREQ_FLAG_ADD,
    WINHTTP_ADDREQ_FLAG_REPLACE, WINHTTP_FLAG_SECURE, WINHTTP_OPTION_REDIRECT_POLICY,
    WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
    WinHttpAddRequestHeaders, WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
    WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
    WinHttpSendRequest, WinHttpSetOption, WinHttpSetTimeouts,
};
use windows::core::PCWSTR;

fn last_error(context: &str) -> String {
    let code = unsafe { GetLastError().0 };
    format!("{context} 실패 (WinHTTP 오류 {code})")
}

/// GET an `https://` URL. Non-200 responses and bodies beyond `max_bytes` are errors.
pub fn http_get(url: &str, headers: &str, max_bytes: usize) -> Result<Vec<u8>, String> {
    let rest = url
        .strip_prefix("https://")
        .ok_or_else(|| "https URL만 지원합니다".to_string())?;
    let (host, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    if host.is_empty() {
        return Err("잘못된 URL입니다".to_string());
    }

    let host_w: Vec<u16> = host.encode_utf16().chain(std::iter::once(0)).collect();
    let path_w: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    let verb_w: Vec<u16> = "GET".encode_utf16().chain(std::iter::once(0)).collect();
    let agent_w: Vec<u16> = concat!("DalbearCleaner/", env!("CARGO_PKG_VERSION"))
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();

    unsafe {
        let session = WinHttpOpen(
            PCWSTR(agent_w.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if session.is_null() {
            return Err(last_error("WinHttpOpen"));
        }
        let _ = WinHttpSetTimeouts(session, 5_000, 10_000, 15_000, 30_000);
        let result = get_with_session(session, &host_w, &path_w, &verb_w, headers, max_bytes);
        let _ = WinHttpCloseHandle(session);
        result
    }
}

unsafe fn get_with_session(
    session: *mut c_void,
    host_w: &[u16],
    path_w: &[u16],
    verb_w: &[u16],
    headers: &str,
    max_bytes: usize,
) -> Result<Vec<u8>, String> {
    unsafe {
        let connection = WinHttpConnect(
            session,
            PCWSTR(host_w.as_ptr()),
            INTERNET_DEFAULT_HTTPS_PORT,
            0,
        );
        if connection.is_null() {
            return Err(last_error("WinHttpConnect"));
        }
        let result = (|| -> Result<Vec<u8>, String> {
            let request = WinHttpOpenRequest(
                connection,
                PCWSTR(verb_w.as_ptr()),
                PCWSTR(path_w.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                std::ptr::null(),
                WINHTTP_FLAG_SECURE,
            );
            if request.is_null() {
                return Err(last_error("WinHttpOpenRequest"));
            }
            let request_result = (|| -> Result<Vec<u8>, String> {
                // Follow redirects (GitHub release assets redirect to a CDN).
                let policy: u32 = WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS;
                let policy_bytes = std::slice::from_raw_parts(
                    (&policy as *const u32).cast::<u8>(),
                    size_of::<u32>(),
                );
                let _ = WinHttpSetOption(
                    Some(request as *const c_void),
                    WINHTTP_OPTION_REDIRECT_POLICY,
                    Some(policy_bytes),
                );

                if !headers.is_empty() {
                    let header_w: Vec<u16> = headers.encode_utf16().collect();
                    WinHttpAddRequestHeaders(
                        request,
                        &header_w,
                        WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE,
                    )
                    .map_err(|_| last_error("WinHttpAddRequestHeaders"))?;
                }

                WinHttpSendRequest(request, None, None, 0, 0, 0)
                    .map_err(|_| last_error("WinHttpSendRequest"))?;
                WinHttpReceiveResponse(request, std::ptr::null_mut())
                    .map_err(|_| last_error("WinHttpReceiveResponse"))?;

                let mut status: u32 = 0;
                let mut status_len = size_of::<u32>() as u32;
                WinHttpQueryHeaders(
                    request,
                    WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                    PCWSTR::null(),
                    Some((&mut status as *mut u32).cast::<c_void>()),
                    &mut status_len,
                    std::ptr::null_mut(),
                )
                .map_err(|_| last_error("WinHttpQueryHeaders"))?;

                if status != 200 {
                    return Err(format!("HTTP {status}"));
                }

                let mut body: Vec<u8> = Vec::new();
                loop {
                    let mut available: u32 = 0;
                    WinHttpQueryDataAvailable(request, &mut available)
                        .map_err(|_| last_error("WinHttpQueryDataAvailable"))?;
                    if available == 0 {
                        break;
                    }
                    let chunk = (available as usize).min(64 * 1024);
                    let start = body.len();
                    if start + chunk > max_bytes {
                        return Err("응답 크기가 제한을 초과했습니다".to_string());
                    }
                    body.resize(start + chunk, 0);
                    let mut read: u32 = 0;
                    WinHttpReadData(
                        request,
                        body[start..].as_mut_ptr().cast::<c_void>(),
                        chunk as u32,
                        &mut read,
                    )
                    .map_err(|_| last_error("WinHttpReadData"))?;
                    body.truncate(start + read as usize);
                    if read == 0 {
                        break;
                    }
                }
                Ok(body)
            })();
            let _ = WinHttpCloseHandle(request);
            request_result
        })();
        let _ = WinHttpCloseHandle(connection);
        result
    }
}
