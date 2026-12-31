// SPDX-License-Identifier: Apache-2.0
//! One library per WebAssembly instance. The host allocates input buffers,
//! writes their bytes, then frees them after the call. A pointer and length
//! must name a live allocation of that size. No call retains an input pointer.
//!
//! `add` and `finish` return zero on success. On failure `answer` returns
//! the refusal. Its input is UTF-8 JSON with the five string arguments of
//! `Library::answer`. Its result packs a pointer in the low 32 bits and the
//! length in the high 32 bits. The host frees that UTF-8 JSON with `free`.

use std::cell::RefCell;

use serde::Deserialize;
use serde_json::json;

use crate::{Library, State, BAD_ARGUMENTS, INCOMPLETE};

thread_local! {
    static LIBRARY: RefCell<Library> = RefCell::new(Library::new());
}

#[no_mangle]
pub extern "C" fn alloc(len: usize) -> *mut u8 {
    Box::into_raw(vec![0u8; len].into_boxed_slice()).cast()
}

#[no_mangle]
pub unsafe extern "C" fn free(ptr: *mut u8, len: usize) {
    if !ptr.is_null() {
        // The host returns the original pointer and exact byte length once.
        drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(ptr, len)) });
    }
}

unsafe fn bytes<'a>(ptr: *const u8, len: usize) -> &'a [u8] {
    if len == 0 {
        return &[];
    }
    unsafe { std::slice::from_raw_parts(ptr, len) }
}

#[no_mangle]
pub unsafe extern "C" fn add(
    path: *const u8,
    path_len: usize,
    data: *const u8,
    data_len: usize,
) -> i32 {
    LIBRARY.with_borrow_mut(|library| {
        let Ok(path) = std::str::from_utf8(unsafe { bytes(path, path_len) }) else {
            if !matches!(library.state, State::Refused(_)) {
                library.state = State::Refused(INCOMPLETE);
            }
            return 1;
        };
        i32::from(library.add(path, unsafe { bytes(data, data_len) }).is_err())
    })
}

#[no_mangle]
pub extern "C" fn finish() -> i32 {
    LIBRARY.with_borrow_mut(|library| i32::from(library.finish().is_err()))
}

#[derive(Deserialize)]
struct Question {
    link: String,
    connection: String,
    tool: String,
    arguments_json: String,
    sent_at_text: String,
}

#[no_mangle]
pub unsafe extern "C" fn answer(ptr: *const u8, len: usize) -> u64 {
    let reply = match serde_json::from_slice::<Question>(unsafe { bytes(ptr, len) }) {
        Ok(q) => LIBRARY.with_borrow(|library| {
            library.answer(
                &q.link,
                &q.connection,
                &q.tool,
                &q.arguments_json,
                &q.sent_at_text,
            )
        }),
        Err(_) => json!({"error": BAD_ARGUMENTS}),
    };
    let data = reply.to_string().into_bytes().into_boxed_slice();
    let len = data.len() as u64;
    let ptr = Box::into_raw(data).cast::<u8>() as usize;
    (len << 32) | ptr as u64
}
