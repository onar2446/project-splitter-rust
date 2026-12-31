use std::mem::{size_of, zeroed};
use winapi::shared::windef::*;
use winapi::um::wingdi::*;
use winapi::um::winuser::*;

const PACK: &[u8] = include_bytes!("../assets/pack.bmp");
const RESTORE: &[u8] = include_bytes!("../assets/restore.bmp");

pub struct Gallery {
    buffers: [crate::appearance::ButtonBuffer; 2],
    sizes: [(i32, i32, bool); 2],
}

impl Gallery {
    pub fn new() -> Self {
        Self {
            buffers: [
                crate::appearance::ButtonBuffer::new(),
                crate::appearance::ButtonBuffer::new(),
            ],
            sizes: [(0, 0, false); 2],
        }
    }

    pub unsafe fn paint(&mut self, item: &DRAWITEMSTRUCT, restore: bool) {
        unsafe {
            let index = restore as usize;
            let size = (
                item.rcItem.right,
                item.rcItem.bottom,
                crate::appearance::dark_mode(),
            );
            if size.0 <= 0 || size.1 <= 0 {
                return;
            }
            let dc = self.buffers[index].resize(item.hDC, size.0, size.1);
            if dc == item.hDC {
                render(item, restore);
                return;
            }
            if self.sizes[index] != size {
                let mut cached = std::ptr::read(item);
                cached.hDC = dc;
                render(&cached, restore);
                self.sizes[index] = size;
            }
            BitBlt(item.hDC, 0, 0, size.0, size.1, dc, 0, 0, SRCCOPY);
        }
    }
}

/// The two built-in 720×320, 24-bit BMPs are generated original artwork.
/// No image decoders, filesystem paths or network requests are needed at runtime.
unsafe fn render(item: &DRAWITEMSTRUCT, restore: bool) {
    unsafe {
        let bytes = if restore { RESTORE } else { PACK };
        let mut info: BITMAPINFO = zeroed();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = 720;
        info.bmiHeader.biHeight = 320;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 24;
        info.bmiHeader.biCompression = BI_RGB;
        crate::appearance::fill(item.hDC, &item.rcItem, crate::appearance::page());
        let width = item.rcItem.right;
        let height = item.rcItem.bottom;
        let w = width.min(height * 720 / 320);
        let h = w * 320 / 720;
        let old_mode = SetStretchBltMode(item.hDC, HALFTONE as i32);
        let mut origin: POINT = zeroed();
        SetBrushOrgEx(item.hDC, 0, 0, &mut origin);
        StretchDIBits(
            item.hDC,
            (width - w) / 2,
            (height - h) / 2,
            w,
            h,
            0,
            0,
            720,
            320,
            bytes[54..].as_ptr() as _,
            &info,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
        SetBrushOrgEx(item.hDC, origin.x, origin.y, std::ptr::null_mut());
        SetStretchBltMode(item.hDC, old_mode);
    }
}
