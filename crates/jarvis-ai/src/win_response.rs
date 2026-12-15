//! Shared synchronous WinHTTP body reader. A missing Content-Type means JSON.
use std::{
    ffi::c_void,
    ptr::{null, null_mut},
};
use windows_sys::Win32::Networking::WinHttp::*;

pub enum Frame<'a> {
    Start,
    Line(&'a str),
}

/// The caller owns the request handle until this synchronous read finishes.
pub unsafe fn read_body<E>(
    request: *mut c_void,
    stream: bool,
    check: fn(i32) -> Result<(), E>,
    overflow: impl Fn() -> E,
    invalid: impl Fn() -> E,
    mut emit: impl FnMut(Frame<'_>) -> Result<(), E>,
) -> Result<Option<Vec<u8>>, E> {
    let mut mime = [0u16; 256];
    let mut size = std::mem::size_of_val(&mime) as u32;
    let sse = stream
        && unsafe {
            WinHttpQueryHeaders(
                request,
                WINHTTP_QUERY_CONTENT_TYPE,
                null(),
                mime.as_mut_ptr().cast(),
                &mut size,
                null_mut(),
            )
        } != 0
        && String::from_utf16_lossy(&mime[..size as usize / 2])
            .split(';')
            .next()
            .is_some_and(|s| s.trim().eq_ignore_ascii_case("text/event-stream"));
    if sse {
        emit(Frame::Start)?;
    }
    let mut buf = [0u8; 16384];
    let mut pending = Vec::new();
    let mut total = 0;
    loop {
        let mut n = 0;
        // A synchronous read can wait for the requested length on keep-open SSE.
        // Limit it to bytes WinHTTP already has, so small deltas arrive before EOF.
        let mut available = buf.len() as u32;
        if sse {
            check(unsafe { WinHttpQueryDataAvailable(request, &mut available) })?;
        }
        if available > 0 {
            check(unsafe {
                WinHttpReadData(
                    request,
                    buf.as_mut_ptr().cast(),
                    available.min(buf.len() as u32),
                    &mut n,
                )
            })?;
        }
        total += n;
        if total > 4 * 1024 * 1024 {
            return Err(overflow());
        }
        let chunk = &buf[..n as usize];
        if !sse {
            if n == 0 {
                return Ok(Some(pending));
            }
            pending.extend_from_slice(chunk);
            continue;
        }
        // Buffer bytes, not lossy strings. UTF-8 and CRLF can span reads.
        for part in chunk.split_inclusive(|b| *b == b'\n') {
            pending.extend_from_slice(part);
            if pending.last() == Some(&b'\n') {
                let line = std::str::from_utf8(&pending).map_err(|_| invalid())?;
                emit(Frame::Line(line.trim_end_matches(['\r', '\n'])))?;
                pending.clear();
            }
        }
        if n == 0 {
            if !pending.is_empty() {
                emit(Frame::Line(
                    std::str::from_utf8(&pending).map_err(|_| invalid())?,
                ))?;
            }
            return Ok(None);
        }
    }
}
