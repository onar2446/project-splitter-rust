use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;
use winapi::shared::minwindef::*;
use winapi::shared::windef::*;
use winapi::um::commctrl::*;
use winapi::um::wingdi::*;
use winapi::um::winuser::*;

pub fn ink() -> COLORREF {
    if dark_mode() { 0x00eeeae6 } else { 0x00201c1c }
}
pub const ACCENT: COLORREF = 0x00207bf4;
pub fn page() -> COLORREF {
    if dark_mode() { 0x001b1816 } else { 0x00eef2f4 }
}
pub fn header() -> COLORREF {
    if dark_mode() { 0x00231f1c } else { 0x00f9fbfc }
}
pub fn muted() -> COLORREF {
    if dark_mode() { 0x00b7afa9 } else { 0x0062686d }
}
pub const WHITE: COLORREF = 0x00ffffff;
pub fn track() -> COLORREF {
    if dark_mode() { 0x003c3530 } else { 0x00e2e6e9 }
}
pub fn edge() -> COLORREF {
    if dark_mode() { 0x00635a52 } else { 0x00ced4d8 }
}
const ANIMATION_TIMER: usize = 0x5350;
const ART_SCALE: i32 = 4;
static DARK_MODE: AtomicBool = AtomicBool::new(false);

pub fn dark_mode() -> bool {
    DARK_MODE.load(Ordering::Relaxed)
}
pub fn set_dark_mode(dark: bool) {
    DARK_MODE.store(dark, Ordering::Relaxed);
}
pub fn surface() -> COLORREF {
    if dark_mode() { 0x002b2622 } else { WHITE }
}

static REDUCED_MOTION: AtomicBool = AtomicBool::new(false);
const MOTION_PROPERTY: &[u16] = &[
    83, 112, 108, 105, 116, 116, 101, 114, 77, 111, 116, 105, 111, 110, 0,
];

pub unsafe fn window_material(hwnd: HWND) {
    unsafe {
        use winapi::um::libloaderapi::{FreeLibrary, GetProcAddress, LoadLibraryExW};
        let name: Vec<u16> = "dwmapi.dll\0".encode_utf16().collect();
        let module = LoadLibraryExW(name.as_ptr(), null_mut(), 0x00000800);
        if module.is_null() {
            return;
        }
        let address = GetProcAddress(module, c"DwmSetWindowAttribute".as_ptr());
        if !address.is_null() {
            let set: unsafe extern "system" fn(HWND, DWORD, *const i32, DWORD) -> i32 =
                std::mem::transmute(address);
            set(hwnd, 33, &2, 4);
            set(hwnd, 20, &(dark_mode() as i32), 4);
            set(hwnd, 35, &(header() as i32), 4);
            set(hwnd, 36, &(ink() as i32), 4);
        }
        FreeLibrary(module);
    }
}

/// Creates an owned 32-logical-pixel application icon. DestroyIcon releases it.
/// Use half the DPI scale for the small title-bar icon.
pub unsafe fn app_icon(scale: f32) -> HICON {
    unsafe {
        let size = (32.0 * scale).round().clamp(16.0, 256.0) as i32;
        let mut artwork = ButtonArtwork::new();
        if !artwork.resize(null_mut(), size, size) {
            return null_mut();
        }
        let full = RECT {
            left: 0,
            top: 0,
            right: size * ART_SCALE,
            bottom: size * ART_SCALE,
        };
        let unit = |value: i32| (value * size * ART_SCALE + 16) / 32;
        let bounds = |left, top, right, bottom| RECT {
            left: unit(left),
            top: unit(top),
            right: unit(right),
            bottom: unit(bottom),
        };
        let draw_folder = |dc, color| {
            rounded_stroke(dc, bounds(2, 5, 15, 13), color, color, unit(4), ART_SCALE);
            rounded_stroke(dc, bounds(2, 9, 30, 28), color, color, unit(4), ART_SCALE);
        };
        // Average coverage separately from color: the color bitmap must contain
        // premultiplied RGB, including genuinely transparent antialiased edges.
        fill(artwork.large.dc, &full, 0);
        draw_folder(artwork.large.dc, WHITE);
        artwork.downsample();
        let alpha: Vec<u8> = artwork
            .native
            .pixels()
            .iter()
            .map(|pixel| (pixel & 255) as u8)
            .collect();
        fill(artwork.large.dc, &full, 0);
        draw_folder(artwork.large.dc, ACCENT);
        rounded_stroke(
            artwork.large.dc,
            bounds(6, 13, 12, 24),
            WHITE,
            WHITE,
            unit(2),
            ART_SCALE,
        );
        rounded_stroke(
            artwork.large.dc,
            bounds(14, 13, 20, 24),
            WHITE,
            WHITE,
            unit(2),
            ART_SCALE,
        );
        rounded_stroke(
            artwork.large.dc,
            bounds(22, 13, 26, 24),
            WHITE,
            WHITE,
            unit(2),
            ART_SCALE,
        );
        artwork.downsample();
        let stride = ((size + 15) / 16 * 2) as usize;
        let mut mask_bits = vec![0u8; stride * size as usize];
        for (index, (pixel, coverage)) in artwork
            .native
            .pixels_mut()
            .iter_mut()
            .zip(alpha)
            .enumerate()
        {
            *pixel |= (coverage as u32) << 24;
            if coverage == 0 {
                let x = index % size as usize;
                let y = index / size as usize;
                mask_bits[y * stride + x / 8] |= 0x80 >> (x % 8);
            }
        }
        let mask = CreateBitmap(size, size, 1, 1, mask_bits.as_ptr() as _);
        if mask.is_null() {
            return null_mut();
        }
        let mut icon_info = ICONINFO {
            fIcon: 1,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: artwork.native.bitmap,
        };
        // CreateIconIndirect copies both bitmaps; neither may be selected in a DC.
        SelectObject(artwork.native.dc, artwork.native.original);
        let icon = CreateIconIndirect(&mut icon_info);
        SelectObject(artwork.native.dc, artwork.native.bitmap as _);
        DeleteObject(mask as _);
        icon
    }
}

pub fn set_reduced_motion(reduced: bool) {
    REDUCED_MOTION.store(reduced, Ordering::Relaxed);
}

pub fn motion_enabled() -> bool {
    if REDUCED_MOTION.load(Ordering::Relaxed) {
        return false;
    }
    unsafe {
        let mut enabled: BOOL = 1;
        SystemParametersInfoW(0x1042, 0, &mut enabled as *mut BOOL as *mut _, 0);
        enabled != 0
    }
}

pub struct Fullscreen {
    placement: WINDOWPLACEMENT,
    style: isize,
    pub active: bool,
}

impl Fullscreen {
    pub fn new() -> Self {
        Self {
            placement: unsafe { zeroed() },
            style: 0,
            active: false,
        }
    }

    pub unsafe fn toggle(&mut self, hwnd: HWND) {
        unsafe {
            if self.active {
                self.active = false;
                SetWindowLongPtrW(hwnd, GWL_STYLE, self.style);
                SetWindowPlacement(hwnd, &self.placement);
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
            } else {
                let mut monitor: MONITORINFO = zeroed();
                monitor.cbSize = size_of::<MONITORINFO>() as DWORD;
                if GetMonitorInfoW(
                    MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST),
                    &mut monitor,
                ) == 0
                {
                    return;
                }
                self.placement.length = size_of::<WINDOWPLACEMENT>() as UINT;
                if GetWindowPlacement(hwnd, &mut self.placement) == 0 {
                    return;
                }
                self.style = GetWindowLongPtrW(hwnd, GWL_STYLE);
                self.active = true;
                SetWindowLongPtrW(
                    hwnd,
                    GWL_STYLE,
                    self.style & !(WS_OVERLAPPEDWINDOW as isize),
                );
                let r = monitor.rcMonitor;
                SetWindowPos(
                    hwnd,
                    HWND_TOP,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_FRAMECHANGED | SWP_SHOWWINDOW,
                );
            }
        }
    }
}

pub unsafe fn fill(dc: HDC, rect: &RECT, color: COLORREF) {
    unsafe {
        let brush = CreateSolidBrush(color);
        FillRect(dc, rect, brush);
        DeleteObject(brush as _);
    }
}

pub unsafe fn rounded(dc: HDC, rect: RECT, color: COLORREF, border: COLORREF, radius: i32) {
    unsafe { rounded_stroke(dc, rect, color, border, radius, 1) }
}

unsafe fn rounded_stroke(
    dc: HDC,
    rect: RECT,
    color: COLORREF,
    border: COLORREF,
    radius: i32,
    stroke: i32,
) {
    unsafe {
        let brush = CreateSolidBrush(color);
        let pen = CreatePen(PS_SOLID as i32, stroke, border);
        let old_brush = SelectObject(dc, brush as _);
        let old_pen = SelectObject(dc, pen as _);
        RoundRect(
            dc,
            rect.left,
            rect.top,
            rect.right,
            rect.bottom,
            radius,
            radius,
        );
        SelectObject(dc, old_brush);
        SelectObject(dc, old_pen);
        DeleteObject(brush as _);
        DeleteObject(pen as _);
    }
}

fn blend(a: COLORREF, b: COLORREF, amount: f32) -> COLORREF {
    let channel = |shift: u32| {
        let x = ((a >> shift) & 255u32) as f32;
        let y = ((b >> shift) & 255u32) as f32;
        (x + (y - x) * amount).round() as u32
    };
    channel(0) | (channel(8) << 8) | (channel(16) << 16)
}

pub(crate) struct ButtonBuffer {
    dc: HDC,
    bitmap: HBITMAP,
    original: HGDIOBJ,
    bits: *mut u32,
    width: i32,
    height: i32,
}

impl ButtonBuffer {
    pub(crate) fn new() -> Self {
        Self {
            dc: null_mut(),
            bitmap: null_mut(),
            original: null_mut(),
            bits: null_mut(),
            width: 0,
            height: 0,
        }
    }

    pub(crate) unsafe fn resize(&mut self, source: HDC, width: i32, height: i32) -> HDC {
        unsafe {
            if self.dc.is_null() {
                self.dc = CreateCompatibleDC(source);
                if self.dc.is_null() {
                    return source;
                }
            }
            if self.width != width || self.height != height {
                let mut info: BITMAPINFO = zeroed();
                info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as DWORD;
                info.bmiHeader.biWidth = width;
                info.bmiHeader.biHeight = -height;
                info.bmiHeader.biPlanes = 1;
                info.bmiHeader.biBitCount = 32;
                info.bmiHeader.biCompression = BI_RGB;
                let mut bits = null_mut();
                let bitmap =
                    CreateDIBSection(self.dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
                if bitmap.is_null() {
                    return source;
                }
                let previous = SelectObject(self.dc, bitmap as _);
                if previous.is_null() || previous == HGDI_ERROR {
                    DeleteObject(bitmap as _);
                    return source;
                }
                if self.bitmap.is_null() {
                    self.original = previous;
                } else {
                    DeleteObject(self.bitmap as _);
                }
                self.bitmap = bitmap;
                self.bits = bits as *mut u32;
                self.width = width;
                self.height = height;
            }
            self.dc
        }
    }

    unsafe fn pixels(&self) -> &[u32] {
        unsafe { std::slice::from_raw_parts(self.bits, (self.width * self.height) as usize) }
    }

    unsafe fn pixels_mut(&mut self) -> &mut [u32] {
        unsafe { std::slice::from_raw_parts_mut(self.bits, (self.width * self.height) as usize) }
    }
}

impl Drop for ButtonBuffer {
    fn drop(&mut self) {
        unsafe {
            if !self.bitmap.is_null() {
                SelectObject(self.dc, self.original);
                DeleteObject(self.bitmap as _);
            }
            if !self.dc.is_null() {
                DeleteDC(self.dc);
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum ButtonIcon {
    Folder,
    Search,
    Archive,
    Verify,
    Close,
    Gear,
    Home,
    Guide,
}

fn button_icon(id: UINT) -> Option<ButtonIcon> {
    Some(match id {
        103 | 104 | 106 | 115 | 414 => ButtonIcon::Folder,
        110 => ButtonIcon::Search,
        111 | 113 | 121 | 148 | 162 | 417 => ButtonIcon::Archive,
        112 | 122 | 149 | 163 => ButtonIcon::Verify,
        114 => ButtonIcon::Close,
        170 => ButtonIcon::Gear,
        134 => ButtonIcon::Home,
        135 => ButtonIcon::Guide,
        _ => return None,
    })
}

unsafe fn paint_icon(dc: HDC, icon: ButtonIcon, x: i32, y: i32, size: i32, color: COLORREF) {
    unsafe {
        // Original paths share a 24-unit grid, with rounded, DPI-scaled strokes.
        let brush = LOGBRUSH {
            lbStyle: BS_SOLID,
            lbColor: color,
            lbHatch: 0,
        };
        let pen = ExtCreatePen(
            PS_GEOMETRIC | PS_SOLID | PS_ENDCAP_ROUND | PS_JOIN_ROUND,
            ((size as f32 / 12.0).round() as DWORD).max(1),
            &brush,
            0,
            null(),
        );
        let old_pen = SelectObject(dc, pen as _);
        let old_brush = SelectObject(dc, GetStockObject(NULL_BRUSH as i32));
        let coord = |value: i32| (value * size + 12) / 24;
        let line = |vertices: &[(i32, i32)]| {
            let mut points = [POINT { x: 0, y: 0 }; 10];
            for (point, &(px, py)) in points.iter_mut().zip(vertices) {
                point.x = x + coord(px);
                point.y = y + coord(py);
            }
            Polyline(dc, points.as_ptr(), vertices.len() as i32);
        };
        match icon {
            ButtonIcon::Folder => {
                line(&[(3, 19), (3, 5), (9, 5), (12, 8), (21, 8), (21, 19), (3, 19)]);
                line(&[(3, 10), (21, 10)]);
            }
            ButtonIcon::Search => {
                Ellipse(dc, x + coord(3), y + coord(3), x + coord(17), y + coord(17));
                line(&[(16, 16), (21, 21)]);
            }
            ButtonIcon::Archive => {
                line(&[(4, 9), (4, 20), (20, 20), (20, 9)]);
                line(&[(3, 4), (21, 4), (21, 9), (3, 9), (3, 4)]);
                line(&[(10, 13), (14, 13)]);
            }
            ButtonIcon::Verify => {
                line(&[
                    (12, 3),
                    (20, 6),
                    (19, 14),
                    (16, 18),
                    (12, 21),
                    (8, 18),
                    (5, 14),
                    (4, 6),
                    (12, 3),
                ]);
                line(&[(8, 12), (11, 15), (16, 9)]);
            }
            ButtonIcon::Close => {
                line(&[(6, 6), (18, 18)]);
                line(&[(18, 6), (6, 18)]);
            }
            ButtonIcon::Gear => {
                let vertices = [
                    (10, 2),
                    (14, 2),
                    (14, 5),
                    (16, 6),
                    (18, 4),
                    (21, 7),
                    (19, 9),
                    (20, 10),
                    (23, 10),
                    (23, 14),
                    (20, 14),
                    (19, 16),
                    (21, 18),
                    (18, 21),
                    (16, 19),
                    (14, 20),
                    (14, 23),
                    (10, 23),
                    (10, 20),
                    (8, 19),
                    (6, 21),
                    (3, 18),
                    (5, 16),
                    (4, 14),
                    (1, 14),
                    (1, 10),
                    (4, 10),
                    (5, 8),
                    (3, 6),
                    (6, 3),
                    (8, 5),
                    (10, 4),
                    (10, 2),
                ];
                let points = vertices.map(|(px, py)| POINT {
                    x: x + coord(px),
                    y: y + coord(py),
                });
                Polyline(dc, points.as_ptr(), points.len() as i32);
                Ellipse(dc, x + coord(8), y + coord(8), x + coord(16), y + coord(16));
            }
            ButtonIcon::Home => {
                line(&[(3, 11), (12, 3), (21, 11)]);
                line(&[
                    (5, 10),
                    (5, 21),
                    (10, 21),
                    (10, 14),
                    (14, 14),
                    (14, 21),
                    (19, 21),
                    (19, 10),
                ]);
            }
            ButtonIcon::Guide => {
                line(&[
                    (12, 6),
                    (8, 4),
                    (3, 4),
                    (3, 19),
                    (8, 19),
                    (12, 21),
                    (16, 19),
                    (21, 19),
                    (21, 4),
                ]);
                line(&[(21, 4), (16, 4), (12, 6), (12, 21)]);
                line(&[(6, 9), (9, 10)]);
                line(&[(15, 10), (18, 9)]);
            }
        }
        SelectObject(dc, old_brush);
        SelectObject(dc, old_pen);
        DeleteObject(pen as _);
    }
}

// Only artwork is supersampled. Text is always drawn into the native-size DIB
// with the caller's original font, so ClearType is never resized or blurred.
struct ButtonArtwork {
    native: ButtonBuffer,
    large: ButtonBuffer,
    icon: Option<ButtonIcon>,
    icon_size: i32,
    coverage: Vec<u8>,
}

impl ButtonArtwork {
    fn new() -> Self {
        Self {
            native: ButtonBuffer::new(),
            large: ButtonBuffer::new(),
            icon: None,
            icon_size: 0,
            coverage: Vec::new(),
        }
    }

    unsafe fn resize(&mut self, source: HDC, width: i32, height: i32) -> bool {
        unsafe {
            let native = self.native.resize(source, width, height);
            if native == source {
                return false;
            }
            self.large
                .resize(source, width * ART_SCALE, height * ART_SCALE)
                != source
        }
    }

    unsafe fn downsample(&mut self) {
        unsafe {
            // Synchronize batched GDI writes before reading DIB memory directly.
            GdiFlush();
            let width = self.native.width as usize;
            let stride = self.large.width as usize;
            let source = self.large.pixels();
            for (index, pixel) in self.native.pixels_mut().iter_mut().enumerate() {
                let offset = (index / width * ART_SCALE as usize) * stride
                    + index % width * ART_SCALE as usize;
                let mut channels = [0u32; 3];
                for y in 0..ART_SCALE as usize {
                    for x in 0..ART_SCALE as usize {
                        let sample = source[offset + y * stride + x];
                        channels[0] += sample & 255;
                        channels[1] += (sample >> 8) & 255;
                        channels[2] += (sample >> 16) & 255;
                    }
                }
                *pixel = ((channels[0] + 8) / 16)
                    | (((channels[1] + 8) / 16) << 8)
                    | (((channels[2] + 8) / 16) << 16);
            }
        }
    }

    unsafe fn paint_icon(&mut self, icon: ButtonIcon, x: i32, y: i32, size: i32, color: COLORREF) {
        unsafe {
            if self.icon != Some(icon) || self.icon_size != size {
                let high = size * ART_SCALE;
                fill(
                    self.large.dc,
                    &RECT {
                        left: 0,
                        top: 0,
                        right: high,
                        bottom: high,
                    },
                    0,
                );
                paint_icon(self.large.dc, icon, 0, 0, high, WHITE);
                GdiFlush();
                self.coverage.resize((size * size) as usize, 0);
                let stride = self.large.width as usize;
                let source = self.large.pixels();
                for (index, coverage) in self.coverage.iter_mut().enumerate() {
                    let offset = index / size as usize * ART_SCALE as usize * stride
                        + index % size as usize * ART_SCALE as usize;
                    let mut total = 0;
                    for row in 0..ART_SCALE as usize {
                        for column in 0..ART_SCALE as usize {
                            total += source[offset + row * stride + column] & 255;
                        }
                    }
                    *coverage = ((total + 8) / 16) as u8;
                }
                self.icon = Some(icon);
                self.icon_size = size;
            }
            // Recolor the cached coverage over the current animated background.
            // No mask allocation or high-resolution icon drawing per frame.
            let foreground = ((color & 255) << 16) | (color & 0x00ff00) | ((color >> 16) & 255);
            let width = self.native.width as usize;
            let pixels = self.native.pixels_mut();
            for (index, &coverage) in self.coverage.iter().enumerate() {
                if coverage == 0 {
                    continue;
                }
                let destination = (y as usize + index / size as usize) * width
                    + x as usize
                    + index % size as usize;
                let background = pixels[destination];
                let alpha = coverage as u32;
                let channel = |shift| {
                    ((((foreground >> shift) & 255u32) * alpha
                        + ((background >> shift) & 255u32) * (255 - alpha)
                        + 127u32)
                        / 255u32)
                        << shift
                };
                pixels[destination] = channel(0) | channel(8) | channel(16);
            }
        }
    }
}

#[derive(PartialEq)]
struct ButtonFrame {
    dark: bool,
    size: (i32, i32),
    state: UINT,
    selected: bool,
    primary: bool,
    motion: [u32; 2],
    font: HFONT,
    dpi: UINT,
    text: [u16; 128],
}

struct ButtonMotion {
    from: [f32; 2],
    target: [f32; 2],
    started: Instant,
    motion: bool,
    artwork: ButtonArtwork,
    frame: Option<ButtonFrame>,
}

impl ButtonMotion {
    fn value(&self) -> [f32; 2] {
        let t = (self.started.elapsed().as_secs_f32() / 0.16).min(1.0);
        let eased = 1.0 - (1.0 - t).powi(3);
        [
            self.from[0] + (self.target[0] - self.from[0]) * eased,
            self.from[1] + (self.target[1] - self.from[1]) * eased,
        ]
    }

    unsafe fn target(&mut self, hwnd: HWND, hover: f32, press: f32) {
        unsafe {
            if self.target == [hover, press] {
                return;
            }
            self.from = self.value();
            self.target = [hover, press];
            self.started = Instant::now();
            if self.motion {
                SetTimer(hwnd, ANIMATION_TIMER, 16, None);
            } else {
                self.from = self.target;
                KillTimer(hwnd, ANIMATION_TIMER);
            }
            InvalidateRect(hwnd, null(), 0);
        }
    }
}

const FIELD_SUBCLASS: usize = 0x5346;
const FIELD_PROPERTY: [u16; 14] = [
    83, 112, 108, 105, 116, 116, 101, 114, 70, 105, 101, 108, 100, 0,
];

struct FieldAppearance {
    combo: bool,
    hover: bool,
    surfaces: [ButtonBuffer; 4],
    frame: Option<(i32, i32, UINT, bool, bool, bool, bool)>,
    text: Vec<u16>,
}

fn field_inset(dpi: UINT) -> i32 {
    ((6 * dpi as i64 + 48) / 96) as i32
}

// A small native-resolution strip atlas keeps large, scrolling text fields cheap.
// Only the rounded frame is rasterized; native edit/list content is never copied.
unsafe fn paint_field(hwnd: HWND, dc: HDC, state: &mut FieldAppearance) {
    unsafe {
        let mut rect: RECT = zeroed();
        if state.combo {
            GetClientRect(hwnd, &mut rect);
        } else {
            GetWindowRect(hwnd, &mut rect);
            rect.right -= rect.left;
            rect.bottom -= rect.top;
            rect.left = 0;
            rect.top = 0;
        }
        let width = rect.right;
        let height = rect.bottom;
        if width <= 0 || height <= 0 {
            return;
        }
        let dpi = GetDpiForWindow(hwnd).max(96);
        let pad = field_inset(dpi).min(width / 2).min(height / 2);
        if pad <= 0 {
            return;
        }
        let enabled = IsWindowEnabled(hwnd) != 0;
        let focused = enabled
            && (GetFocus() == hwnd
                || (state.combo && SendMessageW(hwnd, CB_GETDROPPEDSTATE, 0, 0) != 0));
        let key = (
            width,
            height,
            dpi,
            focused,
            enabled,
            state.hover,
            dark_mode(),
        );
        let regions = if state.combo {
            let empty = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            [rect, empty, empty, empty]
        } else {
            [
                RECT {
                    left: 0,
                    top: 0,
                    right: width,
                    bottom: pad,
                },
                RECT {
                    left: 0,
                    top: height - pad,
                    right: width,
                    bottom: height,
                },
                RECT {
                    left: 0,
                    top: pad,
                    right: pad,
                    bottom: height - pad,
                },
                RECT {
                    left: width - pad,
                    top: pad,
                    right: width,
                    bottom: height - pad,
                },
            ]
        };
        if state.frame != Some(key) {
            let background = if enabled {
                surface()
            } else {
                blend(surface(), page(), 0.5)
            };
            let border = if focused {
                ACCENT
            } else if state.hover && enabled {
                blend(edge(), muted(), 0.35)
            } else {
                edge()
            };
            let stroke = (if focused { 2.0 } else { 1.0 }) * dpi as f32 / 96.0;
            let radius = (6.0 * dpi as f32 / 96.0)
                .min(width as f32 / 2.0)
                .min(height as f32 / 2.0);
            GdiFlush();
            for (surface, area) in state.surfaces.iter_mut().zip(&regions) {
                let w = area.right - area.left;
                let h = area.bottom - area.top;
                if w <= 0 || h <= 0 {
                    continue;
                }
                if surface.resize(dc, w, h) == dc {
                    return;
                }
                for (index, pixel) in surface.pixels_mut().iter_mut().enumerate() {
                    let x = area.left as f32 + (index % w as usize) as f32 + 0.5;
                    let y = area.top as f32 + (index / w as usize) as f32 + 0.5;
                    let qx = (x - width as f32 / 2.0).abs() - width as f32 / 2.0 + radius;
                    let qy = (y - height as f32 / 2.0).abs() - height as f32 / 2.0 + radius;
                    let distance = if qx > 0.0 && qy > 0.0 {
                        qx.hypot(qy) - radius
                    } else {
                        qx.max(qy) - radius
                    };
                    let outer = (0.5 - distance).clamp(0.0, 1.0);
                    let inner = (0.5 - distance - stroke).clamp(0.0, 1.0);
                    let color = blend(page(), blend(border, background, inner), outer);
                    *pixel = ((color & 255) << 16) | (color & 0x00ff00) | ((color >> 16) & 255);
                }
            }
            state.frame = Some(key);
        }
        for (surface, area) in state.surfaces.iter().zip(&regions) {
            let w = area.right - area.left;
            let h = area.bottom - area.top;
            if w > 0 && h > 0 {
                BitBlt(dc, area.left, area.top, w, h, surface.dc, 0, 0, SRCCOPY);
            }
        }
        if state.combo {
            // The native dropdown-list owns hit testing, selection, type-ahead and
            // accessibility. Only its closed face is replaced, at native text DPI.
            let mut info: COMBOBOXINFO = zeroed();
            info.cbSize = size_of::<COMBOBOXINFO>() as DWORD;
            if GetComboBoxInfo(hwnd, &mut info) == 0 {
                return;
            }
            let length = GetWindowTextLengthW(hwnd).max(0) as usize;
            state.text.resize(length + 1, 0);
            let length = GetWindowTextW(hwnd, state.text.as_mut_ptr(), state.text.len() as i32);
            let saved = SaveDC(dc);
            let font = SendMessageW(hwnd, WM_GETFONT, 0, 0) as HFONT;
            if !font.is_null() {
                SelectObject(dc, font as _);
            }
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, if enabled { ink() } else { muted() });
            let mut text_rect = info.rcItem;
            text_rect.left = text_rect.left.max(pad + 2);
            text_rect.right = text_rect.right.min(info.rcButton.left - pad);
            let rtl = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & WS_EX_RTLREADING as isize != 0;
            DrawTextW(
                dc,
                state.text.as_ptr(),
                length,
                &mut text_rect,
                DT_SINGLELINE
                    | DT_VCENTER
                    | DT_END_ELLIPSIS
                    | DT_NOPREFIX
                    | if rtl {
                        DT_RTLREADING | DT_RIGHT
                    } else {
                        DT_LEFT
                    },
            );
            RestoreDC(dc, saved);
            // Antialiased chevron, composited only inside the native button area.
            let cx = (info.rcButton.left + info.rcButton.right) as f32 / 2.0;
            let cy = (info.rcButton.top + info.rcButton.bottom) as f32 / 2.0;
            let unit = dpi as f32 / 96.0;
            let half = 3.5 * unit;
            let color = if enabled { muted() } else { edge() };
            let background = if enabled {
                surface()
            } else {
                blend(surface(), page(), 0.5)
            };
            for y in (cy - 3.0 * unit).floor() as i32..=(cy + 3.0 * unit).ceil() as i32 {
                for x in (cx - 5.0 * unit).floor() as i32..=(cx + 5.0 * unit).ceil() as i32 {
                    let px = x as f32 + 0.5;
                    let py = y as f32 + 0.5;
                    let mut distance = f32::MAX;
                    for direction in [-1.0f32, 1.0] {
                        let ax = cx + direction * half;
                        let ay = cy - 1.5 * unit;
                        let bx = cx;
                        let by = cy + 2.0 * unit;
                        let dx = bx - ax;
                        let dy = by - ay;
                        let t = (((px - ax) * dx + (py - ay) * dy) / (dx * dx + dy * dy))
                            .clamp(0.0, 1.0);
                        distance = distance.min((px - ax - t * dx).hypot(py - ay - t * dy));
                    }
                    let coverage = (0.5 + 0.75 * unit - distance).clamp(0.0, 1.0);
                    if coverage > 0.0 {
                        SetPixelV(dc, x, y, blend(background, color, coverage));
                    }
                }
            }
        }
    }
}

unsafe fn paint_field_frame(hwnd: HWND, state: &mut FieldAppearance) {
    unsafe {
        let dc = if state.combo {
            GetDC(hwnd)
        } else {
            GetWindowDC(hwnd)
        };
        if dc.is_null() {
            return;
        }
        let saved = SaveDC(dc);
        if !state.combo {
            let mut window: RECT = zeroed();
            let mut client: RECT = zeroed();
            GetWindowRect(hwnd, &mut window);
            GetClientRect(hwnd, &mut client);
            MapWindowPoints(hwnd, null_mut(), &mut client as *mut RECT as *mut POINT, 2);
            OffsetRect(&mut client, -window.left, -window.top);
            ExcludeClipRect(dc, client.left, client.top, client.right, client.bottom);
            // Scrollbars remain entirely native, including thumb drag and arrows.
            for object in [OBJID_VSCROLL, OBJID_HSCROLL] {
                let mut bar: SCROLLBARINFO = zeroed();
                bar.cbSize = size_of::<SCROLLBARINFO>() as DWORD;
                if GetScrollBarInfo(hwnd, object, &mut bar) != 0 {
                    OffsetRect(&mut bar.rcScrollBar, -window.left, -window.top);
                    let r = bar.rcScrollBar;
                    ExcludeClipRect(dc, r.left, r.top, r.right, r.bottom);
                }
            }
        }
        paint_field(hwnd, dc, state);
        RestoreDC(dc, saved);
        ReleaseDC(hwnd, dc);
    }
}

/// Keeps the native EDIT/LISTBOX, or CBS_DROPDOWNLIST COMBOBOX, intact.
/// Call after WM_SETFONT; EDIT/LISTBOX must not have WS_BORDER/WS_EX_CLIENTEDGE.
/// The parent retains its usual white WM_CTLCOLOREDIT/WM_CTLCOLORLISTBOX brush.
pub unsafe fn install_field(hwnd: HWND, combo: bool) {
    unsafe {
        if hwnd.is_null() {
            return;
        }
        if !GetPropW(hwnd, FIELD_PROPERTY.as_ptr()).is_null() {
            return;
        }
        let raw = Box::into_raw(Box::new(FieldAppearance {
            combo,
            hover: false,
            surfaces: std::array::from_fn(|_| ButtonBuffer::new()),
            frame: None,
            text: Vec::new(),
        }));
        if SetWindowSubclass(hwnd, Some(field_proc), FIELD_SUBCLASS, raw as usize) == 0 {
            drop(Box::from_raw(raw));
            return;
        }
        SetPropW(hwnd, FIELD_PROPERTY.as_ptr(), raw as _);
        // Resolve from System32 only: no static uxtheme dependency or DLL search
        // through the current directory. Explorer also themes the popup scrollbar.
        use winapi::um::libloaderapi::{FreeLibrary, GetProcAddress, LoadLibraryExW};
        let module = LoadLibraryExW(
            [117u16, 120, 116, 104, 101, 109, 101, 46, 100, 108, 108, 0].as_ptr(),
            null_mut(),
            0x00000800,
        );
        if !module.is_null() {
            let address = GetProcAddress(module, c"SetWindowTheme".as_ptr());
            if !address.is_null() {
                let set: unsafe extern "system" fn(HWND, *const u16, *const u16) -> i32 =
                    std::mem::transmute(address);
                set(
                    hwnd,
                    [69u16, 120, 112, 108, 111, 114, 101, 114, 0].as_ptr(),
                    null(),
                );
            }
            FreeLibrary(module);
        }
        if !combo {
            SetWindowPos(
                hwnd,
                null_mut(),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
        RedrawWindow(
            hwnd,
            null(),
            null_mut(),
            RDW_INVALIDATE | RDW_FRAME | RDW_NOERASE,
        );
    }
}

unsafe extern "system" fn field_proc(
    hwnd: HWND,
    msg: UINT,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    data: usize,
) -> LRESULT {
    unsafe {
        if msg == WM_NCDESTROY {
            RemoveWindowSubclass(hwnd, Some(field_proc), FIELD_SUBCLASS);
            RemovePropW(hwnd, FIELD_PROPERTY.as_ptr());
            drop(Box::from_raw(data as *mut FieldAppearance));
            return DefSubclassProc(hwnd, msg, wp, lp);
        }
        let combo = (*(data as *const FieldAppearance)).combo;
        let result = DefSubclassProc(hwnd, msg, wp, lp);
        // Native notifications can destroy the control synchronously. Reacquire
        // subclass data rather than holding a Rust reference across native calls.
        let current = GetPropW(hwnd, FIELD_PROPERTY.as_ptr()) as *mut FieldAppearance;
        if current.is_null() {
            return result;
        }
        if msg == WM_DPICHANGED_AFTERPARENT && !combo {
            SetWindowPos(
                hwnd,
                null_mut(),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
            return result;
        }
        if msg == WM_NCHITTEST
            && !combo
            && (result == HTBORDER as LRESULT || result == HTNOWHERE as LRESULT)
        {
            // Padding belongs to the field, not a dead strip around its text.
            return HTCLIENT as LRESULT;
        }
        if msg == WM_NCCALCSIZE && !combo {
            let client = if wp != 0 {
                &mut (*(lp as *mut NCCALCSIZE_PARAMS)).rgrc[0]
            } else {
                &mut *(lp as *mut RECT)
            };
            let pad = field_inset(GetDpiForWindow(hwnd).max(96));
            let x = pad.min((client.right - client.left).max(0) / 2);
            let y = pad.min((client.bottom - client.top).max(0) / 2);
            InflateRect(client, -x, -y);
            // Client contents must be repainted at their new native origin.
            return 0;
        }
        // Queries issued while painting (WM_GETFONT/WM_GETTEXT, for example)
        // must not create another mutable reference to the live paint state.
        if !matches!(
            msg,
            WM_MOUSEMOVE
                | WM_MOUSELEAVE
                | WM_PAINT
                | WM_NCPAINT
                | WM_NCACTIVATE
                | WM_SETFOCUS
                | WM_KILLFOCUS
                | WM_ENABLE
                | WM_THEMECHANGED
                | WM_SYSCOLORCHANGE
                | WM_DPICHANGED_AFTERPARENT
                | WM_PRINTCLIENT
                | WM_SETFONT
                | WM_SETTEXT
                | WM_SIZE
                | WM_UPDATEUISTATE
                | CB_SETCURSEL
                | CB_SHOWDROPDOWN
                | WM_KEYDOWN
                | WM_KEYUP
                | WM_CHAR
                | WM_LBUTTONDOWN
                | WM_LBUTTONUP
                | WM_MOUSEWHEEL
                | WM_COMMAND
                | WM_CAPTURECHANGED
                | WM_CANCELMODE
        ) {
            return result;
        }
        let state = &mut *(current as *mut FieldAppearance);
        match msg {
            WM_MOUSEMOVE if combo => {
                if !state.hover {
                    state.hover = true;
                    let mut track: TRACKMOUSEEVENT = zeroed();
                    track.cbSize = size_of::<TRACKMOUSEEVENT>() as DWORD;
                    track.dwFlags = TME_LEAVE;
                    track.hwndTrack = hwnd;
                    TrackMouseEvent(&mut track);
                    paint_field_frame(hwnd, state);
                }
            }
            WM_MOUSELEAVE if combo => {
                state.hover = false;
                paint_field_frame(hwnd, state);
            }
            WM_PAINT
            | WM_NCPAINT
            | WM_NCACTIVATE
            | WM_SETFOCUS
            | WM_KILLFOCUS
            | WM_ENABLE
            | WM_THEMECHANGED
            | WM_SYSCOLORCHANGE
            | WM_DPICHANGED_AFTERPARENT => {
                paint_field_frame(hwnd, state);
            }
            WM_PRINTCLIENT if combo && wp != 0 => paint_field(hwnd, wp as HDC, state),
            WM_SETFONT | WM_SETTEXT | WM_SIZE | WM_UPDATEUISTATE | CB_SETCURSEL
            | CB_SHOWDROPDOWN | WM_KEYDOWN | WM_KEYUP | WM_CHAR | WM_LBUTTONDOWN | WM_LBUTTONUP
            | WM_MOUSEWHEEL | WM_COMMAND | WM_CAPTURECHANGED | WM_CANCELMODE
                if combo =>
            {
                paint_field_frame(hwnd, state)
            }
            _ => {}
        }
        result
    }
}

pub unsafe fn install_button(hwnd: HWND) {
    unsafe {
        let state = Box::new(ButtonMotion {
            from: [0.0; 2],
            target: [0.0; 2],
            started: Instant::now(),
            motion: motion_enabled(),
            artwork: ButtonArtwork::new(),
            frame: None,
        });
        let raw = Box::into_raw(state);
        if SetWindowSubclass(hwnd, Some(button_proc), 1, raw as usize) == 0 {
            drop(Box::from_raw(raw));
        } else {
            SetPropW(hwnd, MOTION_PROPERTY.as_ptr(), raw as _);
        }
    }
}

pub unsafe fn paint_button(item: &DRAWITEMSTRUCT, font: HFONT, selected: bool, primary: bool) {
    unsafe {
        // Render off-screen so hover and press frames never expose erased backgrounds.
        let width = item.rcItem.right;
        let height = item.rcItem.bottom;
        if width <= 0 || height <= 0 {
            return;
        }
        let reference = GetPropW(item.hwndItem, MOTION_PROPERTY.as_ptr()) as *mut ButtonMotion;
        let mut text = [0u16; 128];
        let length = GetWindowTextW(item.hwndItem, text.as_mut_ptr(), text.len() as i32);
        let dpi = GetDpiForWindow(item.hwndItem).max(96);
        let motion = if reference.is_null() {
            [0.0; 2]
        } else {
            (*reference).value()
        };
        let frame = ButtonFrame {
            dark: dark_mode(),
            size: (width, height),
            state: item.itemState,
            selected,
            primary,
            motion: motion.map(f32::to_bits),
            font,
            dpi,
            text,
        };
        if !reference.is_null() && (*reference).frame.as_ref() == Some(&frame) {
            BitBlt(
                item.hDC,
                0,
                0,
                width,
                height,
                (*reference).artwork.native.dc,
                0,
                0,
                SRCCOPY,
            );
            return;
        }
        let mut fallback = ButtonArtwork::new();
        let (artwork, motion) = if reference.is_null() {
            (&mut fallback, [0.0; 2])
        } else {
            let state = &mut *reference;
            let motion = state.value();
            (&mut state.artwork, motion)
        };
        if !artwork.resize(item.hDC, width, height) {
            return;
        }
        let dc = artwork.native.dc;
        let high_dc = artwork.large.dc;
        let high_rect = |rect: RECT| RECT {
            left: rect.left * ART_SCALE,
            top: rect.top * ART_SCALE,
            right: rect.right * ART_SCALE,
            bottom: rect.bottom * ART_SCALE,
        };
        let round = |rect, color, border, radius| {
            rounded_stroke(
                high_dc,
                high_rect(rect),
                color,
                border,
                radius * ART_SCALE,
                ART_SCALE,
            );
        };
        let scale = |value: i32| ((value as i64 * dpi as i64 + 48) / 96) as i32;
        let disabled = item.itemState & ODS_DISABLED != 0;
        let segment = matches!(item.CtlID, 121 | 122 | 134 | 135 | 170);
        fill(
            high_dc,
            &high_rect(item.rcItem),
            if segment { track() } else { page() },
        );
        let [hover, press] = if disabled { [0.0; 2] } else { motion };
        let base = if disabled {
            track()
        } else if primary {
            ACCENT
        } else if segment && !selected {
            track()
        } else {
            surface()
        };
        let background = blend(
            blend(
                base,
                if primary { 0x001b6de2 } else { track() },
                hover * 0.7,
            ),
            if primary { 0x00145ac7 } else { edge() },
            press * 0.6,
        );
        let mut rect = item.rcItem;
        InflateRect(&mut rect, -scale(2), -scale(2));
        let inset = (press * scale(2) as f32).round() as i32;
        InflateRect(&mut rect, -inset, -inset);
        let mut shadow = rect;
        OffsetRect(&mut shadow, 0, 1);
        if !disabled && (!segment || selected) {
            round(shadow, track(), track(), scale(14));
        }
        round(
            rect,
            background,
            if primary || segment && !selected {
                background
            } else {
                edge()
            },
            scale(14),
        );
        if item.itemState & ODS_FOCUS != 0 {
            let pen = CreatePen(PS_SOLID as i32, scale(2) * ART_SCALE, ACCENT);
            let old_pen = SelectObject(high_dc, pen as _);
            let old_brush = SelectObject(high_dc, GetStockObject(NULL_BRUSH as i32));
            RoundRect(
                high_dc,
                scale(1) * ART_SCALE,
                scale(1) * ART_SCALE,
                (width - scale(1)) * ART_SCALE,
                (height - scale(1)) * ART_SCALE,
                scale(16) * ART_SCALE,
                scale(16) * ART_SCALE,
            );
            SelectObject(high_dc, old_pen);
            SelectObject(high_dc, old_brush);
            DeleteObject(pen as _);
        }
        artwork.downsample();
        SetBkMode(dc, TRANSPARENT as i32);
        let foreground = if disabled {
            muted()
        } else if primary {
            WHITE
        } else {
            ink()
        };
        SetTextColor(dc, foreground);
        let old_font = SelectObject(dc, font as _);
        let flags = DT_VCENTER
            | DT_SINGLELINE
            | if item.itemState & ODS_NOACCEL != 0 {
                DT_HIDEPREFIX
            } else {
                0
            };
        // Center the complete icon/label group, retaining a separate text lane.
        // Long localized labels ellipsize rather than painting over the icon.
        rect.left += scale(8);
        rect.right -= scale(8);
        let mut alignment = DT_CENTER;
        if let Some(icon) = button_icon(item.CtlID) {
            let size = scale(18).min((rect.bottom - rect.top - scale(6)).max(0));
            let gap = scale(7);
            let available = (rect.right - rect.left).max(0);
            if size > 0 && available >= size {
                let mut measured: RECT = zeroed();
                DrawTextW(
                    dc,
                    text.as_ptr(),
                    length,
                    &mut measured,
                    flags | DT_CALCRECT,
                );
                let group = (size + gap + measured.right - measured.left).min(available);
                let left = rect.left + (available - group) / 2;
                artwork.paint_icon(
                    icon,
                    left,
                    rect.top + (rect.bottom - rect.top - size) / 2,
                    size,
                    foreground,
                );
                rect.left = (left + size + gap).min(rect.right);
                rect.right = left + group;
                alignment = DT_LEFT;
            }
        }
        if rect.right > rect.left {
            DrawTextW(
                dc,
                text.as_ptr(),
                length,
                &mut rect,
                flags | alignment | DT_END_ELLIPSIS,
            );
        }
        SelectObject(dc, old_font);
        if dc != item.hDC {
            BitBlt(item.hDC, 0, 0, width, height, dc, 0, 0, SRCCOPY);
        }
        if !reference.is_null() {
            (*reference).frame = Some(frame);
        }
    }
}

unsafe extern "system" fn button_proc(
    hwnd: HWND,
    msg: UINT,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    data: usize,
) -> LRESULT {
    unsafe {
        let state = &mut *(data as *mut ButtonMotion);
        match msg {
            WM_MOUSEMOVE => {
                let mut track = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as DWORD,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                TrackMouseEvent(&mut track);
                state.target(hwnd, 1.0, state.target[1]);
            }
            WM_MOUSELEAVE => state.target(hwnd, 0.0, state.target[1]),
            WM_LBUTTONDOWN => state.target(hwnd, state.target[0], 1.0),
            WM_LBUTTONUP | WM_CAPTURECHANGED | WM_CANCELMODE => {
                state.target(hwnd, state.target[0], 0.0)
            }
            WM_KEYDOWN if wp == VK_SPACE as usize => state.target(hwnd, 0.0, 1.0),
            WM_KEYUP if wp == VK_SPACE as usize => state.target(hwnd, 0.0, 0.0),
            WM_SETTINGCHANGE => {
                state.motion = motion_enabled();
                if !state.motion {
                    state.from = state.target;
                    KillTimer(hwnd, ANIMATION_TIMER);
                }
                InvalidateRect(hwnd, null(), 0);
            }
            WM_TIMER if wp == ANIMATION_TIMER => {
                if !state.motion || state.started.elapsed().as_millis() >= 160 {
                    state.from = state.target;
                    KillTimer(hwnd, ANIMATION_TIMER);
                }
                InvalidateRect(hwnd, null(), 0);
                return 0;
            }
            WM_ERASEBKGND => return 1,
            WM_SETFOCUS | WM_KILLFOCUS | WM_ENABLE => {
                InvalidateRect(hwnd, null(), 0);
            }
            WM_NCDESTROY => {
                KillTimer(hwnd, ANIMATION_TIMER);
                RemoveWindowSubclass(hwnd, Some(button_proc), 1);
                RemovePropW(hwnd, MOTION_PROPERTY.as_ptr());
                drop(Box::from_raw(data as *mut ButtonMotion));
                return DefSubclassProc(hwnd, msg, wp, lp);
            }
            _ => {}
        }
        DefSubclassProc(hwnd, msg, wp, lp)
    }
}

pub struct Activity {
    pub started: Instant,
    pub running: bool,
    pub motion: bool,
    pub settling: Option<Instant>,
}

impl Activity {
    pub fn new() -> Self {
        Self {
            started: Instant::now(),
            running: false,
            motion: motion_enabled(),
            settling: None,
        }
    }

    pub unsafe fn paint(&self, item: &DRAWITEMSTRUCT) {
        unsafe {
            let width = item.rcItem.right;
            fill(item.hDC, &item.rcItem, page());
            rounded(item.hDC, item.rcItem, track(), track(), 8);
            if self.running {
                let segment = (width / 3).max(12);
                let x = if self.motion {
                    ((self.started.elapsed().as_secs_f32() * 160.0) as i32 % (width + segment))
                        - segment
                } else {
                    0
                };
                let rect = RECT {
                    left: x.max(0),
                    top: 0,
                    right: (x + segment).min(width),
                    bottom: item.rcItem.bottom,
                };
                rounded(item.hDC, rect, ACCENT, ACCENT, 8);
            } else if let Some(started) = self.settling {
                let fraction = if self.motion {
                    let t = (started.elapsed().as_secs_f32() / 0.32).min(1.0);
                    1.0 - (1.0 - t).powi(3)
                } else {
                    1.0
                };
                rounded(
                    item.hDC,
                    RECT {
                        right: (width as f32 * fraction) as i32,
                        ..item.rcItem
                    },
                    ACCENT,
                    ACCENT,
                    8,
                );
            }
        }
    }
}
