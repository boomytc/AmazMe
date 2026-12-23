use gpui::{App, NativeView, Window};
use std::{ffi::c_void, ptr::NonNull};
#[link(name = "AmazMeHost")]
unsafe extern "C" {
    fn am_create(report: extern "C" fn(i32)) -> *mut c_void;
    fn am_release(ptr: *mut c_void);
    fn am_read(
        ptr: *mut c_void,
        folder: bool,
        context: *mut c_void,
        receive: extern "C" fn(*mut c_void, *const u8, usize, usize, usize),
    );
    fn am_edit(
        ptr: *mut c_void,
        action: i32,
        bytes: *const u8,
        length: usize,
        start: usize,
        selected: usize,
    ) -> bool;
}
pub struct Editor {
    pub view: NativeView,
    pub(crate) ptr: NonNull<c_void>,
}
#[derive(Default, Debug, PartialEq)]
pub struct Draft {
    pub text: String,
    pub selection: (usize, usize),
}
impl Editor {
    pub fn new(report: extern "C" fn(i32), window: &mut Window, cx: &mut App) -> Self {
        // SAFETY: both toolkits run on the main thread. GPUI retains the NSScrollView
        // while attached, so we balance the initial retain immediately.
        unsafe {
            let ptr = NonNull::new(am_create(report)).unwrap();
            let view = NativeView::new(ptr, window, cx).expect("macOS input surface");
            am_release(ptr.as_ptr());
            Self { ptr, view }
        }
    }
    pub fn read(&self) -> Draft {
        self.snapshot(false)
    }
    pub fn folder(&self) -> String {
        self.snapshot(true).text
    }
    pub fn pick_project(&self) {
        self.edit(10, "", (0, 0));
    }
    fn snapshot(&self, folder: bool) -> Draft {
        extern "C" fn copy(
            data: *mut c_void,
            bytes: *const u8,
            n: usize,
            start: usize,
            len: usize,
        ) {
            // SAFETY: am_read calls us synchronously, once, with the live Draft and
            // n bytes of UTF-8. No reference survives the call.
            unsafe {
                let d = &mut *data.cast::<Draft>();
                d.text = String::from_utf8_lossy(std::slice::from_raw_parts(bytes, n)).into_owned();
                d.selection = (start, len);
            }
        }
        let mut draft = Draft::default();
        unsafe { am_read(self.ptr.as_ptr(), folder, (&raw mut draft).cast(), copy) }
        draft
    }
    fn edit(&self, action: i32, text: &str, selection: (usize, usize)) -> bool {
        // SAFETY: the view owns the pointer and the host copies text synchronously.
        unsafe {
            am_edit(
                self.ptr.as_ptr(),
                action,
                text.as_ptr(),
                text.len(),
                selection.0,
                selection.1,
            )
        }
    }
    pub fn replace(&self, text: &str, selection: (usize, usize)) {
        self.edit(0, text, selection);
    }
    pub fn panel(&self, color: usize, visible: bool) {
        self.edit(14, "", (color, visible as usize));
    }
    pub fn appearance(&self, theme: usize, size: usize) {
        self.edit(12, "", (theme, size));
    }
    pub fn marked(&self) -> bool {
        self.edit(1, "", (0, 0))
    }
    pub fn insert(&self, text: &str) {
        self.edit(13, text, (0, 0));
    }
    pub fn choose_files(&self) {
        self.edit(15, "", (0, 0));
    }
    pub fn attach(&self) {
        self.edit(2, "", (0, 0));
    }
    pub fn save(&self, text: &str) {
        self.edit(3, text, (0, 0));
    }
    pub fn undo(&self, redo: bool) {
        self.edit(if redo { 5 } else { 4 }, "", (0, 0));
    }
    pub fn reduced(&self) -> bool {
        self.edit(6, "", (0, 0))
    }
    pub fn accessible(&self) -> bool {
        self.edit(11, "", (0, 0))
    }
    pub fn focused(&self) -> bool {
        self.edit(7, "", (0, 0))
    }
    pub fn test_ime(&self, commit: bool) {
        self.edit(if commit { 9 } else { 8 }, "", (0, 0));
    }
}
