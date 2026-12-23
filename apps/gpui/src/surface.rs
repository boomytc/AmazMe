//! GPUI retains this native text surface. AppKit callbacks queue owned UTF-8 on the UI channel.
use crate::{SIGNALS, Signal};
use gpui::{App, NativeView, Window};
use std::{ffi::c_void, ptr::NonNull};
type Reporter = extern "C" fn(i32, *const u8, usize);
unsafe extern "C" {
    fn am_surface(report: Reporter) -> *mut c_void;
    fn am_surface_edit(
        raw: *mut c_void,
        action: i32,
        bytes: *const u8,
        len: usize,
        row: isize,
        column: usize,
    ) -> bool;
    fn am_operation(raw: *mut c_void, bytes: *const u8, len: usize, report: Reporter);
}
extern "C" fn report(kind: i32, bytes: *const u8, len: usize) {
    // SAFETY: the Swift callback borrows a UTF-8 buffer for the duration of this call.
    let text =
        unsafe { String::from_utf8_lossy(std::slice::from_raw_parts(bytes, len)).into_owned() };
    if let Some(tx) = SIGNALS.get() {
        let _ = tx.try_send(Signal::Input(kind, text));
    }
}
pub struct Surface {
    pub view: NativeView,
    ptr: NonNull<c_void>,
}
impl Surface {
    pub fn new(w: &mut Window, cx: &mut App) -> Self {
        // SAFETY: NativeView retains the NSScrollView on the main thread. Release the constructor's retain.
        unsafe {
            let ptr = NonNull::new(am_surface(report)).unwrap();
            let view = NativeView::new(ptr, w, cx).expect("macOS auxiliary text surface");
            let s = Self { view, ptr };
            s.edit(0, "", 0, 0);
            s
        }
    }
    fn edit(&self, kind: i32, text: &str, row: isize, column: usize) -> bool {
        // SAFETY: the retained view outlives this synchronous call; Swift copies the string.
        unsafe {
            am_surface_edit(
                self.ptr.as_ptr(),
                kind,
                text.as_ptr(),
                text.len(),
                row,
                column,
            )
        }
    }
    pub fn expose(&self, visible: bool, color: usize) {
        self.edit(10, "", visible as isize, color);
    }
    pub fn search(&self, label: &str, query: &str) {
        self.edit(1, label, 0, 0);
        self.edit(7, query, 0, 0);
    }
    pub fn terminal(&self, key: u32, label: &str, size: usize) {
        self.edit(2, label, key as isize, size);
    }
    pub fn display(&self, text: &str, row: isize, column: usize, style: &str) {
        self.edit(11, style, 0, 0);
        self.edit(3, text, row, column);
    }
    pub fn marked(&self) -> bool {
        self.edit(4, "", 0, 0)
    }
    pub fn submit(&self) {
        self.edit(5, "", 0, 0);
    }
    pub fn zoom(&self, size: usize) {
        self.edit(6, "", 0, size);
    }
    pub fn focused(&self) -> bool {
        self.edit(8, "", 0, 0)
    }
    pub fn insert(&self, text: &str) {
        self.edit(9, text, 0, 0);
    }
}
impl crate::Editor {
    pub fn operation(&self, kind: &str, path: &str, title: &str) {
        let json = serde_json::to_vec(&[kind, path, title]).unwrap();
        // SAFETY: Swift copies each argument; it never stores the buffer or calls GPUI directly.
        unsafe { am_operation(self.ptr.as_ptr(), json.as_ptr(), json.len(), report) }
    }
}
