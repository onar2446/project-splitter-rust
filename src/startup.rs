use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use winapi::shared::minwindef::*;
use winapi::shared::windef::*;
use winapi::um::libloaderapi::GetModuleHandleW;
use winapi::um::wingdi::*;
use winapi::um::winuser::*;

use crate::appearance::{self, ACCENT, ink, muted, page};

const TIMER: usize = 1;
const BRANDING_MS: UINT = 650;
const CLASS_NAME: &[u16] = &[
    80, 114, 111, 106, 101, 99, 116, 83, 112, 108, 105, 116, 116, 101, 114, 83, 116, 97, 114, 116,
    117, 112, 0,
];
const TITLE: &[u16] = &[
    80, 114, 111, 106, 101, 99, 116, 32, 83, 112, 108, 105, 116, 116, 101, 114, 0,
];
const DESCRIPTION: &[u16] = &[
    80, 97, 99, 107, 32, 112, 114, 111, 106, 101, 99, 116, 115, 46, 32, 82, 101, 115, 116, 111,
    114, 101, 32, 102, 105, 108, 101, 115, 46, 0,
];

struct Splash {
    main: HWND,
    font: HFONT,
    title_font: HFONT,
    scale: f32,
    // CreateWindowEx can destroy the window before returning. The caller owns
    // this allocation until creation has completed successfully.
    window_owned: bool,
    destroyed: bool,
    closing: bool,
    completing: bool,
}

impl Splash {
    fn px(&self, value: f32) -> i32 {
        (value * self.scale).round() as i32
    }

    fn close_rect(&self, client: &RECT) -> RECT {
        RECT {
            left: client.right - self.px(42.0),
            top: self.px(8.0),
            right: client.right - self.px(8.0),
            bottom: self.px(42.0),
        }
    }
}

unsafe fn show_main(main: HWND) {
    unsafe {
        if IsWindow(main) != 0 {
            ShowWindow(main, SW_SHOW);
            UpdateWindow(main);
        }
    }
}

/// Show brief branding while the already-initialized main window is hidden.
/// Uses the application's existing message loop and borrows both fonts until
/// the splash is destroyed. Reduced motion skips directly to the main window.
pub unsafe fn show(main: HWND, font: HFONT, title_font: HFONT, scale: f32) {
    unsafe {
        if !appearance::motion_enabled() {
            show_main(main);
            return;
        }

        let instance = GetModuleHandleW(null());
        let mut class: WNDCLASSW = zeroed();
        class.lpfnWndProc = Some(window_proc);
        class.hInstance = instance;
        class.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
        class.lpszClassName = CLASS_NAME.as_ptr();
        // Re-registration is harmless; CreateWindowEx is the authoritative
        // success check, including when the class was registered previously.
        RegisterClassW(&class);

        let mut state = Box::new(Splash {
            main,
            font,
            title_font,
            scale,
            window_owned: false,
            destroyed: false,
            closing: false,
            completing: false,
        });
        let mut work: RECT = zeroed();
        let mut monitor: MONITORINFO = zeroed();
        monitor.cbSize = size_of::<MONITORINFO>() as DWORD;
        if GetMonitorInfoW(
            MonitorFromWindow(main, MONITOR_DEFAULTTONEAREST),
            &mut monitor,
        ) != 0
        {
            work = monitor.rcWork;
        } else if SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut work as *mut RECT as *mut _, 0)
            == 0
        {
            show_main(main);
            return;
        }
        let width = state.px(460.0);
        let height = state.px(306.0);
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            CLASS_NAME.as_ptr(),
            TITLE.as_ptr(),
            WS_POPUP | WS_SYSMENU,
            work.left + (work.right - work.left - width) / 2,
            work.top + (work.bottom - work.top - height) / 2,
            width,
            height,
            main,
            null_mut(),
            instance,
            &mut *state as *mut Splash as *mut _,
        );
        if hwnd.is_null() || state.destroyed {
            if !state.closing {
                show_main(main);
            }
            return;
        }
        state.window_owned = true;
        let _ = Box::into_raw(state);
        if SetTimer(hwnd, TIMER, BRANDING_MS, None) == 0 {
            complete(hwnd);
            return;
        }
        ShowWindow(hwnd, SW_SHOW);
        UpdateWindow(hwnd);
    }
}

unsafe fn complete(hwnd: HWND) {
    unsafe {
        let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Splash;
        if state.is_null() || (*state).completing || (*state).closing {
            return;
        }
        (*state).completing = true;
        let main = (*state).main;
        KillTimer(hwnd, TIMER);
        show_main(main);
        // Showing the owner can dispatch messages and destroy owned windows.
        // Do not access state again after handing control back to the owner.
        if IsWindow(hwnd) != 0 {
            DestroyWindow(hwnd);
        }
    }
}

unsafe fn paint(hwnd: HWND, state: &Splash) {
    unsafe {
        let mut ps: PAINTSTRUCT = zeroed();
        let dc = BeginPaint(hwnd, &mut ps);
        let saved = SaveDC(dc);
        let mut client: RECT = zeroed();
        GetClientRect(hwnd, &mut client);
        appearance::fill(dc, &client, page());
        let edge = RECT {
            left: client.left,
            top: client.top,
            right: client.right,
            bottom: client.top + state.px(3.0).max(1),
        };
        appearance::fill(dc, &edge, ACCENT);

        // An original folder mark: a lifted tab and two separated file leaves.
        let cx = client.right / 2;
        let cy = state.px(102.0);
        let folder = [
            POINT {
                x: cx - state.px(43.0),
                y: cy - state.px(29.0),
            },
            POINT {
                x: cx - state.px(12.0),
                y: cy - state.px(29.0),
            },
            POINT {
                x: cx - state.px(2.0),
                y: cy - state.px(19.0),
            },
            POINT {
                x: cx + state.px(43.0),
                y: cy - state.px(19.0),
            },
            POINT {
                x: cx + state.px(43.0),
                y: cy + state.px(31.0),
            },
            POINT {
                x: cx - state.px(43.0),
                y: cy + state.px(31.0),
            },
        ];
        let brush = CreateSolidBrush(ACCENT);
        let old_brush = SelectObject(dc, brush as _);
        let old_pen = SelectObject(dc, GetStockObject(NULL_PEN as i32));
        Polygon(dc, folder.as_ptr(), folder.len() as i32);
        SelectObject(dc, old_brush);
        SelectObject(dc, old_pen);
        DeleteObject(brush as _);
        for (left, top, right, bottom) in [(-24.0, -6.0, -3.0, 18.0), (4.0, -2.0, 25.0, 22.0)] {
            appearance::fill(
                dc,
                &RECT {
                    left: cx + state.px(left),
                    top: cy + state.px(top),
                    right: cx + state.px(right),
                    bottom: cy + state.px(bottom),
                },
                page(),
            );
        }

        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, ink());
        SelectObject(dc, state.title_font as _);
        let mut title = RECT {
            left: state.px(24.0),
            top: state.px(164.0),
            right: client.right - state.px(24.0),
            bottom: state.px(207.0),
        };
        DrawTextW(
            dc,
            TITLE.as_ptr(),
            (TITLE.len() - 1) as i32,
            &mut title,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        SetTextColor(dc, muted());
        SelectObject(dc, state.font as _);
        let mut subtitle = RECT {
            left: state.px(24.0),
            top: state.px(213.0),
            right: client.right - state.px(24.0),
            bottom: state.px(242.0),
        };
        DrawTextW(
            dc,
            DESCRIPTION.as_ptr(),
            (DESCRIPTION.len() - 1) as i32,
            &mut subtitle,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );

        let close = state.close_rect(&client);
        let x = (close.left + close.right) / 2;
        let y = (close.top + close.bottom) / 2;
        let r = state.px(4.0);
        let pen = CreatePen(PS_SOLID as i32, state.px(1.0).max(1), muted());
        let previous_pen = SelectObject(dc, pen as _);
        MoveToEx(dc, x - r, y - r, null_mut());
        LineTo(dc, x + r + 1, y + r + 1);
        MoveToEx(dc, x + r, y - r, null_mut());
        LineTo(dc, x - r - 1, y + r + 1);
        SelectObject(dc, previous_pen);
        DeleteObject(pen as _);
        RestoreDC(dc, saved);
        EndPaint(hwnd, &ps);
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: UINT, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_NCCREATE {
            let create = &*(lp as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
            return 1;
        }
        let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Splash;
        if state.is_null() {
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        match msg {
            WM_ERASEBKGND => 1,
            WM_PAINT => {
                paint(hwnd, &*state);
                0
            }
            WM_TIMER if wp == TIMER => {
                complete(hwnd);
                0
            }
            WM_LBUTTONUP => {
                let mut client: RECT = zeroed();
                GetClientRect(hwnd, &mut client);
                let point = POINT {
                    x: lp as u16 as i16 as i32,
                    y: (lp >> 16) as u16 as i16 as i32,
                };
                if PtInRect(&(*state).close_rect(&client), point) != 0 {
                    SendMessageW(hwnd, WM_CLOSE, 0, 0);
                }
                0
            }
            WM_KEYDOWN if wp == VK_ESCAPE as usize => {
                SendMessageW(hwnd, WM_CLOSE, 0, 0);
                0
            }
            WM_CLOSE => {
                (*state).closing = true;
                let main = (*state).main;
                DestroyWindow(hwnd);
                if IsWindow(main) != 0 {
                    SendMessageW(main, WM_CLOSE, 0, 0);
                }
                0
            }
            WM_NCDESTROY => {
                KillTimer(hwnd, TIMER);
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                (*state).destroyed = true;
                if (*state).window_owned {
                    drop(Box::from_raw(state));
                }
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}
