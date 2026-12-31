"""Windows GUI smoke test. Run with PROJECT_SPLITTER_GUI set to a built executable."""
import ctypes as c
from ctypes import wintypes as w
import json
import os
from pathlib import Path
from statistics import median
import subprocess
import tempfile
import time
import unittest
import zipfile

EXE = Path(os.environ.get('PROJECT_SPLITTER_GUI', Path(__file__).resolve().parents[1] / 'target/release/project-splitter-gui.exe'))
u = c.WinDLL('user32', use_last_error=True) if os.name == 'nt' else None
dwm = c.WinDLL('dwmapi') if os.name == 'nt' else None
if u:
    u.FindWindowW.argtypes = [w.LPCWSTR, w.LPCWSTR]
    u.FindWindowW.restype = w.HWND
    u.GetWindowThreadProcessId.argtypes = [w.HWND, c.POINTER(w.DWORD)]
    u.GetWindowThreadProcessId.restype = w.DWORD
    u.EnumWindows.argtypes = [c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM), w.LPARAM]
    u.GetLastActivePopup.argtypes = [w.HWND]
    u.GetLastActivePopup.restype = w.HWND
    u.IsWindow.argtypes = [w.HWND]
    u.GetDlgItem.argtypes = [w.HWND, c.c_int]
    u.GetDlgItem.restype = w.HWND
    u.GetParent.argtypes = [w.HWND]
    u.GetParent.restype = w.HWND
    u.SystemParametersInfoW.argtypes = [w.UINT, w.UINT, c.c_void_p, w.UINT]
    dwm.DwmGetWindowAttribute.argtypes = [w.HWND, w.DWORD, c.c_void_p, w.DWORD]
    dwm.DwmGetWindowAttribute.restype = c.c_long
    u.SendMessageW.argtypes = [w.HWND, w.UINT, w.WPARAM, w.LPARAM]
    u.SendMessageW.restype = c.c_ssize_t
    u.SetWindowTextW.argtypes = [w.HWND, w.LPCWSTR]
    u.GetWindowTextW.argtypes = [w.HWND, w.LPWSTR, c.c_int]
    u.PostMessageW.argtypes = [w.HWND, w.UINT, w.WPARAM, w.LPARAM]
    u.IsWindowEnabled.argtypes = [w.HWND]
    u.IsWindowVisible.argtypes = [w.HWND]
    u.MoveWindow.argtypes = [w.HWND, c.c_int, c.c_int, c.c_int, c.c_int, w.BOOL]
    u.GetWindowRect.argtypes = [w.HWND, c.POINTER(w.RECT)]
    u.GetClientRect.argtypes = [w.HWND, c.POINTER(w.RECT)]
    u.ClientToScreen.argtypes = [w.HWND, c.POINTER(w.POINT)]
    u.GetDpiForWindow.argtypes = [w.HWND]
    u.GetDpiForWindow.restype = w.UINT
    u.GetScrollPos.argtypes = [w.HWND, c.c_int]
    u.GetScrollPos.restype = c.c_int
    u.GetWindowLongPtrW.argtypes = [w.HWND, c.c_int]
    u.GetWindowLongPtrW.restype = c.c_ssize_t
    u.MonitorFromWindow.argtypes = [w.HWND, w.DWORD]
    u.MonitorFromWindow.restype = w.HANDLE
    u.GetMonitorInfoW.argtypes = [w.HANDLE, c.c_void_p]
    u.RedrawWindow.argtypes = [w.HWND, c.c_void_p, w.HANDLE, w.UINT]


def until(predicate, seconds=8):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        value = predicate()
        if value:
            return value
        time.sleep(.025)
    raise AssertionError('Timed out waiting for GUI state')



def find_process_window(process_id, class_name='ProjectSplitterDesktop'):
    found = []
    @c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)
    def visit(window, parameter):
        pid = w.DWORD()
        u.GetWindowThreadProcessId(window, c.byref(pid))
        if pid.value == process_id:
            name = c.create_unicode_buffer(128)
            u.GetClassNameW.argtypes = [w.HWND, w.LPWSTR, c.c_int]
            u.GetClassNameW(window, name, len(name))
            if name.value == class_name:
                found.append(window)
        return True
    u.EnumWindows(visit, 0)
    return found[0] if found else None


@unittest.skipUnless(os.name == 'nt', 'Native Windows UI')
class DesktopTest(unittest.TestCase):
    def test_dark_mode_save_reset_and_restart(self):
        from PIL import Image
        gdi = c.WinDLL('gdi32')
        gdi.CreateCompatibleDC.argtypes = [w.HDC]
        gdi.CreateCompatibleDC.restype = w.HDC
        gdi.CreateCompatibleBitmap.argtypes = [w.HDC, c.c_int, c.c_int]
        gdi.CreateCompatibleBitmap.restype = w.HBITMAP
        gdi.SelectObject.argtypes = [w.HDC, w.HANDLE]
        gdi.SelectObject.restype = w.HANDLE
        gdi.GetBitmapBits.argtypes = [w.HBITMAP, w.LONG, c.c_void_p]
        gdi.DeleteObject.argtypes = [w.HANDLE]
        gdi.DeleteDC.argtypes = [w.HDC]
        u.GetDC.argtypes = [w.HWND]
        u.GetDC.restype = w.HDC
        u.ReleaseDC.argtypes = [w.HWND, w.HDC]
        u.PrintWindow.argtypes = [w.HWND, w.HDC, w.UINT]
        with tempfile.TemporaryDirectory(prefix='splitter-theme-') as directory:
            root = Path(directory)
            settings = root / 'settings.json'
            # An existing pre-theme settings file must still open in light mode.
            settings.write_text(json.dumps({'reduce_motion': True, 'show_splash': False,
                                           'output_folder': str(root)}), encoding='utf-8')
            env = dict(os.environ, PROJECT_SPLITTER_SETTINGS_PATH=str(settings))
            process = None
            def launch():
                nonlocal process, hwnd
                process = subprocess.Popen([str(EXE)], env=env)
                hwnd = until(lambda: find_process_window(process.pid))
                until(lambda: u.IsWindowVisible(hwnd))
                u.SendMessageW(hwnd, 0x111, 170, 0)
            def control(id):
                return u.GetDlgItem(u.GetDlgItem(hwnd, 304), id)
            def choose(dark):
                u.SendMessageW(control(429), 0x14E, int(dark), 0)
                # CB_SETCURSEL is silent; native selection sends CBN_SELCHANGE.
                u.SendMessageW(hwnd, 0x111, 429 | (1 << 16), control(429))
            def click(id):
                u.SendMessageW(control(id), 0xF5, 0, 0)
            def image():
                rect = w.RECT()
                u.GetWindowRect(hwnd, c.byref(rect))
                width, height = rect.right - rect.left, rect.bottom - rect.top
                dc = u.GetDC(hwnd)
                memory = gdi.CreateCompatibleDC(dc)
                bitmap = gdi.CreateCompatibleBitmap(dc, width, height)
                previous = gdi.SelectObject(memory, bitmap)
                try:
                    self.assertTrue(u.PrintWindow(hwnd, memory, 2))
                    data = c.create_string_buffer(width * height * 4)
                    self.assertEqual(gdi.GetBitmapBits(bitmap, len(data), data), len(data))
                    return Image.frombytes('RGB', (width, height), data.raw, 'raw', 'BGRX')
                finally:
                    gdi.SelectObject(memory, previous)
                    gdi.DeleteObject(bitmap)
                    gdi.DeleteDC(memory)
                    u.ReleaseDC(hwnd, dc)
            def background():
                origin, rect = w.POINT(), w.RECT()
                u.ClientToScreen(hwnd, c.byref(origin))
                u.GetWindowRect(hwnd, c.byref(rect))
                scale = u.GetDpiForWindow(hwnd) / 96
                return image().getpixel((origin.x - rect.left + int(8 * scale),
                                         origin.y - rect.top + int(150 * scale)))
            def close():
                u.PostMessageW(hwnd, 0x10, 0, 0)
                process.wait(timeout=5)
            hwnd = None
            try:
                launch()
                self.assertEqual(u.SendMessageW(control(429), 0x147, 0, 0), 0)
                light = background()
                self.assertGreater(min(light), 200)
                choose(True)
                until(lambda: max(background()) < 60)
                dark = background()
                self.assertTrue(json.loads(settings.read_text())['dark_mode'])
                click(418)
                self.assertEqual(u.SendMessageW(control(429), 0x147, 0, 0), 0)
                self.assertEqual(background(), dark, 'Reset must not change the saved theme')
                self.assertTrue(json.loads(settings.read_text())['dark_mode'])
                close()
                launch()
                self.assertEqual(u.SendMessageW(control(429), 0x147, 0, 0), 1)
                self.assertEqual(background(), dark, 'Saved theme must survive restart')
                # Only a cropped application window is retained for visual review.
                image().save(Path(tempfile.gettempdir()) / 'splitter-dark-settings-review.png')
                choose(False)
                self.assertFalse(json.loads(settings.read_text())['dark_mode'])
                self.assertEqual(background(), light)
                close()
            finally:
                if process is not None and process.poll() is None:
                    process.terminate()
                    process.wait(timeout=5)

    def test_archive_workflows_and_safety(self):
        with tempfile.TemporaryDirectory(prefix='splitter-desktop-') as directory:
            root = Path(directory)
            project = root / 'مشروع بمسافة'
            project.mkdir()
            contents = {'main.rs': b'fn main() {}\n', 'ملف.txt': 'hello عربي'.encode(), 'data.bin': bytes(range(256)) * 5000}
            for name, data in contents.items():
                (project / name).write_bytes(data)
            (project / '.env').write_bytes(b'SECRET=private')
            (project / 'node_modules').mkdir()
            (project / 'node_modules/dependency.js').write_bytes(b'excluded')
            # Read the user's preference; never toggle a machine-wide setting for a test.
            motion = w.BOOL(1)
            u.SystemParametersInfoW(0x1042, 0, c.byref(motion), 0)  # SPI_GETCLIENTAREAANIMATION
            settings_path = root / 'preferences' / 'settings.json'
            process_env = dict(os.environ, PROJECT_SPLITTER_SETTINGS_PATH=str(settings_path))
            process = subprocess.Popen([str(EXE)], env=process_env)
            hwnd = None
            try:
                def own_window(class_name='ProjectSplitterDesktop'):
                    return find_process_window(process.pid, class_name)
                hwnd = until(own_window)
                splash = None
                if motion.value:
                    splash = until(lambda: own_window('ProjectSplitterStartup'))
                    self.assertTrue(u.IsWindowVisible(splash))
                    self.assertFalse(u.IsWindowVisible(hwnd))
                else:
                    until(lambda: u.IsWindowVisible(hwnd))
                    self.assertFalse(own_window('ProjectSplitterStartup'))
                pages = (301, 302, 303, 304)  # Home, workspace, Guide, Settings.
                def control(id):
                    child = u.GetDlgItem(hwnd, id)
                    if child:
                        return child
                    for page in pages:
                        parent = u.GetDlgItem(hwnd, page)
                        if parent:
                            child = u.GetDlgItem(parent, id)
                            if child:
                                return child
                    return None
                def dispatch(section):
                    self.assertTrue(u.IsWindowEnabled(control(section)), f'Section {section} disabled')
                    u.SendMessageW(hwnd, 0x111, section, control(section))  # WM_COMMAND / BN_CLICKED
                    self.assertFalse(own_window('ProjectSplitterTransition'), 'Navigation must not create a snapshot overlay')
                def uncloaked(window):
                    cloaked = w.DWORD()
                    self.assertEqual(dwm.DwmGetWindowAttribute(window, 14, c.byref(cloaked), c.sizeof(cloaked)), 0)
                    return not cloaked.value
                def assert_section(section):
                    selected = {134: 301, 121: 302, 122: 302, 135: 303, 170: 304}[section]
                    page = u.GetDlgItem(hwnd, selected)
                    # Retained compositor content may briefly cloak the selected native
                    # page. Wait for the one-shot settle before asserting interactivity.
                    until(lambda: u.IsWindowVisible(page) and uncloaked(page), seconds=1)
                    for id in pages:
                        self.assertEqual(bool(u.IsWindowVisible(u.GetDlgItem(hwnd, id))), id == selected, f'Page {id}, section {section}')
                    expected = {
                        134: (142, 143, 148, 149),
                        121: (101, 103, 110, 111),
                        122: (102, 104, 112, 113),
                        135: (161, 162, 163),
                        170: (409, 411, 413, 416, 417, 418, 428, 429, 430),
                    }
                    for owner, ids in expected.items():
                        for id in ids:
                            self.assertEqual(bool(u.IsWindowVisible(control(id))), owner == section, f'Control {id}, section {section}')
                    for id in (121, 122, 134, 135, 170):
                        self.assertTrue(u.IsWindowVisible(control(id)), f'Navigation control {id} hidden')
                    self.assertFalse(own_window('ProjectSplitterTransition'))
                def set_text(id, text):
                    value = c.create_unicode_buffer(str(text))
                    self.assertTrue(u.SendMessageW(control(id), 0xC, 0, c.addressof(value)))
                def text(id):
                    buffer = c.create_unicode_buffer(32768)
                    u.SendMessageW(control(id), 0xD, len(buffer), c.addressof(buffer))
                    return buffer.value
                def click(id):
                    self.assertTrue(u.IsWindowEnabled(control(id)), f'Control {id} disabled')
                    u.SendMessageW(control(id), 0xF5, 0, 0)  # BM_CLICK, normal native button activation
                def run(id, success=True):
                    click(id)
                    until(lambda: not u.IsWindowEnabled(control(114)))
                    until(lambda: text(118) in ('Complete', 'Operation failed', 'Check the input', 'Cancelled'))
                    self.assertEqual(text(118), 'Complete' if success else 'Operation failed', text(119))
                def workspace_state():
                    items = []
                    for index in range(u.SendMessageW(control(116), 0x18B, 0, 0)):  # LB_GETCOUNT
                        length = u.SendMessageW(control(116), 0x18A, index, 0)  # LB_GETTEXTLEN
                        self.assertGreaterEqual(length, 0)
                        buffer = c.create_unicode_buffer(length + 1)
                        self.assertGreaterEqual(u.SendMessageW(control(116), 0x189, index, c.addressof(buffer)), 0)
                        items.append(buffer.value)
                    return (
                        tuple(text(id) for id in (101, 102, 105, 107, 108, 117, 118, 119, 123, 124, 132)),
                        u.SendMessageW(control(109), 0x147, 0, 0),  # CB_GETCURSEL
                        tuple(items),
                    )
                def capture(name):
                    # PrintWindow is for settled static evidence, not compositor frames
                    # or navigation timing. The compositor's settle lasts at most 180ms.
                    time.sleep(.25)
                    self.assertFalse(own_window('ProjectSplitterTransition'))
                    try:
                        from PIL import Image
                    except ImportError:
                        return
                    # Capture this process, not whichever unrelated window covers it.
                    g = c.WinDLL('gdi32')
                    u.GetDC.argtypes = [w.HWND]
                    u.GetDC.restype = w.HDC
                    u.ReleaseDC.argtypes = [w.HWND, w.HDC]
                    u.PrintWindow.argtypes = [w.HWND, w.HDC, w.UINT]
                    g.CreateCompatibleDC.argtypes = [w.HDC]
                    g.CreateCompatibleDC.restype = w.HDC
                    g.CreateCompatibleBitmap.argtypes = [w.HDC, c.c_int, c.c_int]
                    g.CreateCompatibleBitmap.restype = w.HBITMAP
                    g.SelectObject.argtypes = [w.HDC, w.HANDLE]
                    g.SelectObject.restype = w.HANDLE
                    g.GetDIBits.argtypes = [w.HDC, w.HBITMAP, w.UINT, w.UINT, c.c_void_p, c.c_void_p, w.UINT]
                    g.DeleteObject.argtypes = [w.HANDLE]
                    g.DeleteDC.argtypes = [w.HDC]
                    rect = w.RECT()
                    u.GetWindowRect(hwnd, c.byref(rect))
                    width, height = rect.right - rect.left, rect.bottom - rect.top
                    source = u.GetDC(hwnd)
                    dc = g.CreateCompatibleDC(source)
                    bitmap = g.CreateCompatibleBitmap(source, width, height)
                    previous = g.SelectObject(dc, bitmap)
                    try:
                        self.assertTrue(u.PrintWindow(hwnd, dc, 0))
                        g.SelectObject(dc, previous)
                        header = c.create_string_buffer(40)
                        import struct
                        struct.pack_into('<IiiHHIIiiII', header, 0, 40, width, -height, 1, 32, 0, width * height * 4, 0, 0, 0, 0)
                        pixels = c.create_string_buffer(width * height * 4)
                        self.assertTrue(g.GetDIBits(dc, bitmap, 0, height, pixels, header, 0))
                        capture_path = Path(tempfile.gettempdir()) / name
                        Image.frombuffer('RGB', (width, height), pixels, 'raw', 'BGRX', 0, 1).save(str(capture_path.with_name(capture_path.stem + '-printwindow.png')))
                        # PrintWindow omits layered page contents. Documentation uses
                        # the actual visible app, not the incomplete backing capture.
                        from PIL import ImageGrab
                        u.SetForegroundWindow.argtypes = [w.HWND]
                        if u.SetForegroundWindow(hwnd):
                            time.sleep(.1)
                            ImageGrab.grab(bbox=(rect.left, rect.top, rect.right, rect.bottom), all_screens=True).save(str(capture_path))
                            print(f'Native screen capture: {capture_path}', flush=True)
                    finally:
                        g.DeleteObject(bitmap)
                        g.DeleteDC(dc)
                        u.ReleaseDC(hwnd, source)

                until(lambda: bool(control(110)) and u.IsWindowVisible(hwnd))
                if splash:
                    until(lambda: not u.IsWindow(splash))
                for page in pages:
                    self.assertTrue(u.GetDlgItem(hwnd, page), f'Missing native page {page}')
                    self.assertEqual(u.GetParent(u.GetDlgItem(hwnd, page)), hwnd)
                for id, page in ((142, 301), (101, 302), (102, 302), (161, 303)):
                    self.assertEqual(u.GetParent(control(id)), u.GetDlgItem(hwnd, page))
                self.assertFalse(control(133), 'Fullscreen is keyboard-only; old button must not exist')
                for id in (121, 122, 134, 135, 170):
                    self.assertEqual(u.GetParent(control(id)), hwnd)
                assert_section(134)
                capture('project-splitter-gui-home.png')
                click(135)
                assert_section(135)
                self.assertIn('SHA-256', text(161))
                capture('project-splitter-gui-guide.png')
                click(163)
                assert_section(122)
                click(134)
                assert_section(134)
                click(148)
                assert_section(121)
                class MonitorInfo(c.Structure):
                    _fields_ = [('size', w.DWORD), ('monitor', w.RECT), ('work', w.RECT), ('flags', w.DWORD)]
                monitor = MonitorInfo()
                monitor.size = c.sizeof(monitor)
                self.assertTrue(u.GetMonitorInfoW(u.MonitorFromWindow(hwnd, 2), c.byref(monitor)))
                def bounds():
                    rect = w.RECT()
                    u.GetWindowRect(hwnd, c.byref(rect))
                    return tuple(getattr(rect, name) for name in ('left', 'top', 'right', 'bottom'))
                u.SendMessageW(hwnd, 0, 0, 0)  # Wait for startup to finish on the UI thread.
                original = w.RECT()
                u.GetWindowRect(hwnd, c.byref(original))
                original_bounds = tuple(getattr(original, name) for name in ('left', 'top', 'right', 'bottom'))
                original_style = u.GetWindowLongPtrW(hwnd, -16)
                u.IsZoomed.argtypes = [w.HWND]
                # Standard maximize retains its title bar and normal window state.
                u.SendMessageW(hwnd, 0x112, 0xF030, 0)  # SC_MAXIMIZE
                until(lambda: u.IsZoomed(hwnd))
                self.assertEqual(u.GetWindowLongPtrW(hwnd, -16) & 0x00C00000, 0x00C00000)
                dispatch(135)
                assert_section(135)
                capture('project-splitter-maximized-guide.png')
                maximized_bounds = bounds()
                maximized_style = u.GetWindowLongPtrW(hwnd, -16)
                # F11 temporarily enters fullscreen; Escape restores maximized state.
                u.PostMessageW(control(161), 0x100, 0x7A, 0)
                until(lambda: not u.GetWindowLongPtrW(hwnd, -16) & 0x00C00000)
                u.PostMessageW(control(161), 0x100, 0x1B, 0)
                until(lambda: u.IsZoomed(hwnd) and bounds() == maximized_bounds and u.GetWindowLongPtrW(hwnd, -16) == maximized_style)
                u.SendMessageW(hwnd, 0x112, 0xF120, 0)  # SC_RESTORE
                until(lambda: not u.IsZoomed(hwnd) and bounds() == original_bounds)
                for entry in ('keyboard', 'f11'):
                    # Change pages immediately before entering/exiting fullscreen so
                    # either an active composition or its native fallback is exercised.
                    section = 121 if entry == 'keyboard' else 135
                    dispatch(134)
                    dispatch(section)
                    u.PostMessageW(control(101), 0x100, 0x7A, 0)  # F11 from a focused child
                    until(lambda: not u.GetWindowLongPtrW(hwnd, -16) & 0x00C00000 and bounds() == tuple(getattr(monitor.monitor, name) for name in ('left', 'top', 'right', 'bottom')))
                    actual = w.RECT()
                    u.GetWindowRect(hwnd, c.byref(actual))
                    self.assertEqual(tuple(getattr(actual, name) for name in ('left', 'top', 'right', 'bottom')), tuple(getattr(monitor.monitor, name) for name in ('left', 'top', 'right', 'bottom')))
                    self.assertTrue(u.IsWindowVisible(control(170)))
                    capture(f'project-splitter-fullscreen-{entry}.png')
                    assert_section(section)
                    page = u.GetDlgItem(hwnd, 302 if section == 121 else 303)
                    page_rect = w.RECT()
                    u.GetWindowRect(page, c.byref(page_rect))
                    self.assertEqual(page_rect.bottom, monitor.monitor.bottom, 'Retained page must cover full monitor height')
                    for id in ((110, 111, 116, 119) if section == 121 else (161, 162, 163)):
                        child_rect = w.RECT()
                        u.GetWindowRect(control(id), c.byref(child_rect))
                        self.assertLessEqual(child_rect.bottom, page_rect.bottom)
                        self.assertGreaterEqual(child_rect.top, page_rect.top)
                    # No global taskbar setting is changed; the app covers its monitor.
                    dispatch(135)
                    dispatch(121)
                    if entry == 'keyboard':
                        u.PostMessageW(control(101), 0x100, 0x1B, 0)  # Escape
                    else:
                        u.PostMessageW(control(101), 0x100, 0x7A, 0)  # F11 leaves fullscreen too.
                    u.SendMessageW(hwnd, 0, 0, 0)
                    try:
                        until(lambda: u.GetWindowLongPtrW(hwnd, -16) == original_style and bounds() == original_bounds)
                    except AssertionError:
                        self.fail(f'{entry}: restored style {u.GetWindowLongPtrW(hwnd, -16):#x} vs {original_style:#x}; bounds {bounds()} vs {original_bounds}')
                    u.GetWindowRect(hwnd, c.byref(actual))
                    self.assertEqual(tuple(getattr(actual, name) for name in ('left', 'top', 'right', 'bottom')), original_bounds)
                    assert_section(121)
                dispatch(170)
                assert_section(170)
                capture('project-splitter-settings.png')
                u.SendMessageW(control(404), 0x14F, 1, 0)  # CB_SHOWDROPDOWN
                self.assertTrue(u.SendMessageW(control(404), 0x157, 0, 0))  # CB_GETDROPPEDSTATE
                u.SendMessageW(control(404), 0x100, 0x1B, 0)  # Native Escape closes dropdown.
                self.assertFalse(u.SendMessageW(control(404), 0x157, 0, 0))
                set_text(409, '123')
                u.SendMessageW(control(409), 0xB1, 0, -1)  # EM_SETSEL
                u.SendMessageW(control(409), 0x102, ord('7'), 0)  # WM_CHAR replaces selection.
                self.assertEqual(text(409), '7')
                u.SendMessageW(control(404), 0x14E, 0, 0)
                u.SendMessageW(control(404), 0x100, 0x28, 0)  # Down changes native selection.
                self.assertEqual(u.SendMessageW(control(404), 0x147, 0, 0), 1)
                u.SendMessageW(control(404), 0x100, 0x26, 0)  # Up restores System.
                self.assertEqual(u.SendMessageW(control(404), 0x147, 0, 0), 0)
                set_text(409, '0')
                click(417)
                self.assertFalse(settings_path.exists(), 'Invalid settings must not be persisted')
                set_text(409, '2')
                set_text(413, root / 'missing-folder')
                click(417)
                self.assertFalse(settings_path.exists(), 'Missing output folder must not be persisted')
                set_text(413, root)
                set_text(416, '*.private\r\nlocal-cache/**')
                u.SendMessageW(control(404), 0x14E, 1, 0)
                u.SendMessageW(control(406), 0x14E, 1, 0)
                u.SendMessageW(control(411), 0x14E, 1, 0)
                click(417)
                self.assertTrue(settings_path.is_file())
                saved = json.loads(settings_path.read_text(encoding='utf-8'))
                self.assertEqual(saved['part_mib'], 2)
                self.assertEqual(saved['compression'], 1)
                self.assertTrue(saved['reduce_motion'])
                self.assertFalse(saved['show_splash'])
                dispatch(121)
                assert_section(121)
                self.assertEqual(text(108), '2')
                self.assertEqual(text(105), str(root))
                self.assertIn('*.private', text(107))
                dispatch(170)
                assert_section(170)
                click(418)
                self.assertEqual(json.loads(settings_path.read_text(encoding='utf-8')), saved, 'Reset drafts must not silently persist')
                click(417)
                self.assertEqual(json.loads(settings_path.read_text(encoding='utf-8'))['part_mib'], 100)
                dispatch(121)
                assert_section(121)
                set_text(101, project)
                set_text(102, root / 'draft-manifest.json')
                set_text(105, root)
                dispatch(122)
                set_text(105, root / 'draft.zip')
                # Do not settle between reversals: only the latest requested section
                # may remain visible, including switches within the shared workspace.
                for latest, sequence in (
                    (134, (135, 121, 122, 121, 135, 134)),
                    (135, (122, 134, 121, 122, 134, 135)),
                    (121, (134, 122, 135, 134, 122, 121)),
                    (122, (121, 135, 134, 121, 135, 122)),
                ):
                    for section in sequence:
                        dispatch(section)
                    assert_section(latest)
                    time.sleep(.25)  # An older settle must not overwrite the latest selection.
                    assert_section(latest)
                    self.assertEqual(text(101), str(project))
                    self.assertEqual(text(102), str(root / 'draft-manifest.json'))
                    if latest in (121, 122):
                        self.assertEqual(text(105), str(root if latest == 121 else root / 'draft.zip'))
                dispatch(121)
                assert_section(121)
                run(110)
                self.assertIn('3 files selected', text(123))
                self.assertEqual(u.SendMessageW(control(116), 0x18B, 0, 0), 3)  # LB_GETCOUNT
                preview_state = workspace_state()
                click(134)
                assert_section(134)
                click(135)
                assert_section(135)
                click(162)
                assert_section(121)
                self.assertEqual(workspace_state(), preview_state)
                self.assertEqual(text(101), str(project))
                self.assertIn('3 files selected', text(123))
                self.assertEqual(u.SendMessageW(control(116), 0x18B, 0, 0), 3)
                timings = []
                for section in (134, 135, 121, 134, 135, 121, 134, 135, 121, 134, 135, 121):
                    sender = control(section)
                    started = time.perf_counter()
                    # BM_CLICK includes native synthetic press/release behavior; dispatch
                    # the same BN_CLICKED notification to isolate section work and paint.
                    u.SendMessageW(hwnd, 0x111, section, sender)
                    u.RedrawWindow(hwnd, None, None, 0x185)
                    timings.append((time.perf_counter() - started) * 1000)
                assert_section(121)
                self.assertEqual(workspace_state(), preview_state)
                print(f'Navigation WM_COMMAND + native redraw (not FPS or compositor frame time): median {median(timings):.2f}ms; max {max(timings):.2f}ms; 12 section changes', flush=True)
                for section in (135, 121, 134, 135, 121):
                    dispatch(section)
                assert_section(121)
                self.assertEqual(workspace_state(), preview_state)
                dispatch(135)
                left, top, right, bottom = bounds()
                self.assertTrue(u.MoveWindow(hwnd, left, top, right-left-10, bottom-top, True))
                assert_section(135)
                self.assertTrue(u.MoveWindow(hwnd, left, top, right-left, bottom-top, True))
                assert_section(135)
                dispatch(121)
                assert_section(121)
                self.assertEqual(workspace_state(), preview_state)
                set_text(117, 'no such file')
                self.assertEqual(u.SendMessageW(control(116), 0x18B, 0, 0), 0)
                self.assertIn('0/3', text(132))
                set_text(117, '')
                set_text(107, '*.bin')
                run(110)
                self.assertIn('2 files selected', text(123))
                set_text(107, '')
                set_text(105, root)
                set_text(124, 'archive-parts')
                set_text(108, '0')
                click(111)
                self.assertEqual(text(118), 'Check the input')
                self.assertFalse((root / 'archive-parts').exists())
                set_text(108, '1')
                u.SendMessageW(control(109), 0x14E, 0, 0)  # CB_SETCURSEL
                run(111)
                manifest = root / 'archive-parts/manifest.json'
                payload = json.loads(manifest.read_text())
                self.assertEqual(len(payload['parts']), 2)
                self.assertTrue(all(part['size'] <= 1024 * 1024 for part in payload['parts']))
                run(111, False)
                self.assertEqual(json.loads(manifest.read_text()), payload)
                run(110)
                capture('project-splitter-gui-pack.png')

                # Both cancellation and successful native selection must preserve
                # the right preview contract; WM_SETTEXT alone misses reentrancy.
                picker_state = workspace_state()
                u.PostMessageW(control(103), 0xF5, 0, 0)
                dialog = until(lambda: (active if (active := u.GetLastActivePopup(hwnd)) != hwnd else None))
                u.PostMessageW(dialog, 0x111, 2, 0)  # IDCANCEL
                until(lambda: not u.IsWindow(dialog))
                until(lambda: u.IsWindowEnabled(hwnd))
                until(lambda: u.IsWindowEnabled(control(103)))
                self.assertEqual(workspace_state(), picker_state)
                other_project = root / 'مشروع آخر'
                other_project.mkdir()
                (other_project / 'selected-by-picker.txt').write_text('new project', encoding='utf-8')
                u.PostMessageW(control(103), 0xF5, 0, 0)
                dialog = until(lambda: (active if (active := u.GetLastActivePopup(hwnd)) != hwnd else None))
                # BFFM_SETSELECTIONW takes a pointer in the dialog process, unlike
                # marshalled WM_SETTEXT. Use its documented native selection API.
                kernel = c.WinDLL('kernel32', use_last_error=True)
                kernel.OpenProcess.argtypes = [w.DWORD, w.BOOL, w.DWORD]
                kernel.OpenProcess.restype = w.HANDLE
                kernel.VirtualAllocEx.argtypes = [w.HANDLE, c.c_void_p, c.c_size_t, w.DWORD, w.DWORD]
                kernel.VirtualAllocEx.restype = c.c_void_p
                kernel.WriteProcessMemory.argtypes = [w.HANDLE, c.c_void_p, c.c_void_p, c.c_size_t, c.POINTER(c.c_size_t)]
                kernel.VirtualFreeEx.argtypes = [w.HANDLE, c.c_void_p, c.c_size_t, w.DWORD]
                kernel.CloseHandle.argtypes = [w.HANDLE]
                remote_process = kernel.OpenProcess(0x28, False, process.pid)  # VM_OPERATION | VM_WRITE
                self.assertTrue(remote_process, c.get_last_error())
                remote_path = None
                try:
                    path_buffer = c.create_unicode_buffer(str(other_project))
                    remote_path = kernel.VirtualAllocEx(remote_process, None, c.sizeof(path_buffer), 0x3000, 0x04)
                    self.assertTrue(remote_path, c.get_last_error())
                    written = c.c_size_t()
                    self.assertTrue(kernel.WriteProcessMemory(remote_process, remote_path, path_buffer, c.sizeof(path_buffer), c.byref(written)), c.get_last_error())
                    self.assertEqual(written.value, c.sizeof(path_buffer))
                    u.SendMessageW(dialog, 0x467, 1, remote_path)  # BFFM_SETSELECTIONW
                finally:
                    if remote_path:
                        kernel.VirtualFreeEx(remote_process, remote_path, 0, 0x8000)
                    kernel.CloseHandle(remote_process)
                until(lambda: u.IsWindowEnabled(u.GetDlgItem(dialog, 1)))
                u.PostMessageW(dialog, 0x111, 1, u.GetDlgItem(dialog, 1))  # IDOK
                until(lambda: not u.IsWindow(dialog))
                until(lambda: u.IsWindowEnabled(hwnd) and u.IsWindowEnabled(control(103)))
                self.assertEqual(text(101), str(other_project))
                self.assertEqual(u.SendMessageW(control(116), 0x18B, 0, 0), 0)
                self.assertEqual(text(123), 'Selection changed. Preview files before packing.')
                self.assertFalse(u.IsWindowEnabled(control(115)), 'Previous output must not remain attached to a new selection')
                capture('project-splitter-picker-selection-invalidated.png')
                run(110)
                self.assertIn('1 files selected', text(123))
                self.assertIn('selected-by-picker.txt', workspace_state()[2][0])
                set_text(101, project)
                self.assertEqual(u.SendMessageW(control(116), 0x18B, 0, 0), 0)
                self.assertEqual(text(123), 'Selection changed. Preview files before packing.')
                run(110)
                self.assertIn('3 files selected', text(123))
                click(122)
                assert_section(122)
                set_text(102, manifest)
                run(112)
                self.assertIn('checksums match', text(119))
                output = root / 'restored.zip'
                set_text(105, output)
                run(113)
                with zipfile.ZipFile(output) as archive:
                    self.assertIsNone(archive.testzip())
                    self.assertEqual({name: archive.read(name) for name in archive.namelist()}, contents)
                run(113, False)
                original_zip = output.read_bytes()
                self.assertTrue(original_zip)
                u.PostMessageW(control(106), 0xF5, 0, 0)
                dialog = until(lambda: (active if (active := u.GetLastActivePopup(hwnd)) != hwnd else None))
                u.PostMessageW(dialog, 0x111, 2, 0)  # IDCANCEL
                until(lambda: not u.IsWindow(dialog))
                until(lambda: u.IsWindowEnabled(hwnd))
                until(lambda: u.IsWindowEnabled(control(106)))
                self.assertEqual(text(105), str(output))
                run(112)
                restore_state = workspace_state()
                for section in (134, 135, 134, 122, 135, 122):
                    dispatch(section)
                assert_section(122)
                self.assertEqual(workspace_state(), restore_state)
                capture('project-splitter-gui-restore.png')

                part = manifest.parent / payload['parts'][0]['name']
                data = part.read_bytes()
                part.write_bytes(b'X' + data[1:])
                run(112, False)
                set_text(105, root / 'bad.zip')
                run(113, False)
                self.assertFalse((root / 'bad.zip').exists())
                self.assertEqual(output.read_bytes(), original_zip)
                part.write_bytes(data)
                part.unlink()
                run(112, False)
                part.write_bytes(data)

                click(121)
                assert_section(121)
                self.assertEqual(text(105), str(root))  # Pack destination draft survives mode changes.
                empty = root / 'empty'
                empty.mkdir()
                set_text(101, empty)
                run(110, False)
                self.assertIn('No files remain', text(119))
                set_text(101, project)
                set_text(105, project)
                set_text(124, 'inside')
                run(111, False)
                self.assertFalse((project / 'inside').exists())
                set_text(105, root)
                set_text(124, 'cancelled')
                (project / 'cancel.bin').write_bytes(b'cancel test' * (4 * 1024 * 1024))
                u.SendMessageW(control(109), 0x14E, 3, 0)
                click(111)
                self.assertFalse(u.IsWindowEnabled(control(111)))
                self.assertTrue(u.IsWindowEnabled(control(114)))
                u.SendMessageW(hwnd, 0x111, 2, 0)  # Escape / IDCANCEL routes to cooperative cancellation.
                until(lambda: text(118) == 'Cancelled')
                self.assertFalse((root / 'cancelled').exists())
                self.assertEqual((project / 'main.rs').read_bytes(), contents['main.rs'])
                dispatch(135)
                self.assertTrue(u.MoveWindow(hwnd, 20, 20, 850, 740, True))
                assert_section(135)
                dispatch(121)
                assert_section(121)
                run(110)
                capture('project-splitter-gui-compact.png')
                # Main controls remain within the resized client surface.
                client = w.RECT()
                u.GetClientRect(hwnd, c.byref(client))
                for id in (110, 111, 114, 116, 119):
                    rect = w.RECT()
                    u.GetWindowRect(control(id), c.byref(rect))
                    self.assertGreater(rect.bottom - rect.top, 10)
                dispatch(170)
                assert_section(170)
                capture('project-splitter-settings-compact.png')
                page_rect = w.RECT()
                u.GetWindowRect(u.GetDlgItem(hwnd, 304), c.byref(page_rect))
                for id in (404, 406, 409, 411, 413, 414, 416, 417, 418, 419, 428, 429, 430):
                    rect = w.RECT()
                    u.GetWindowRect(control(id), c.byref(rect))
                    self.assertGreaterEqual(rect.left, page_rect.left)
                    self.assertLessEqual(rect.right, page_rect.right)
                    self.assertGreaterEqual(rect.top, page_rect.top)
                    self.assertLessEqual(rect.bottom, page_rect.bottom)
                set_text(409, '3')
                set_text(413, root)
                set_text(416, '*.private')
                u.SendMessageW(control(404), 0x14E, 1, 0)
                u.SendMessageW(control(406), 0x14E, 1, 0)
                u.SendMessageW(control(411), 0x14E, 3, 0)
                click(417)
                print('PASS: native GUI preview/filter, Unicode paths, multipart pack, verify, ZIP byte equality, empty result, invalid size, no overwrite, nested output, damaged/missing parts, cancellation cleanup, native dialogs, draft retention, compact layout.')
                dispatch(134)
                u.PostMessageW(hwnd, 0x10, 0, 0)
                process.wait(timeout=5)
                self.assertFalse(u.IsWindow(hwnd), 'Close during navigation must destroy the main window')
                self.assertFalse(own_window('ProjectSplitterTransition'), 'No transition window may survive close')
                process = subprocess.Popen([str(EXE)], env=process_env)
                hwnd = until(own_window)
                until(lambda: u.IsWindowVisible(hwnd))
                self.assertFalse(own_window('ProjectSplitterStartup'), 'Saved startup preference must skip splash')
                dispatch(170)
                assert_section(170)
                self.assertEqual(text(409), '3')
                self.assertEqual(text(413), str(root))
                self.assertEqual(text(416), '*.private')
                self.assertEqual(u.SendMessageW(control(411), 0x147, 0, 0), 3)
                self.assertEqual(u.SendMessageW(control(404), 0x147, 0, 0), 1)
                self.assertEqual(u.SendMessageW(control(406), 0x147, 0, 0), 1)
                u.PostMessageW(control(409), 0x100, 0x7A, 0)
                until(lambda: not u.GetWindowLongPtrW(hwnd, -16) & 0x00C00000)
                assert_section(170)
                capture('project-splitter-settings-fullscreen.png')
                u.PostMessageW(control(409), 0x100, 0x1B, 0)
                until(lambda: u.GetWindowLongPtrW(hwnd, -16) & 0x00C00000)
                u.PostMessageW(hwnd, 0x10, 0, 0)
                process.wait(timeout=5)
                print('PASS: settings validation, save, draft reset, persistence, startup/motion preferences, compact/fullscreen settings layout.', flush=True)
            finally:
                if process.poll() is None:
                    if hwnd:
                        u.PostMessageW(hwnd, 0x10, 0, 0)
                    try:
                        process.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        process.kill()
                        process.wait()


    def test_small_logical_viewport_settings_reachability(self):
        # Constrain this window, not the user's resolution, DPI, work area or
        # animation preference. The same small logical canvas works at any DPI.
        with tempfile.TemporaryDirectory(prefix='splitter-small-viewport-') as directory:
            root = Path(directory)
            settings_path = root / 'settings.json'
            settings_path.write_text(json.dumps({
                'reduce_motion': True, 'show_splash': False,
                'output_folder': str(root),
            }), encoding='utf-8')
            process = subprocess.Popen([str(EXE)], env=dict(os.environ, PROJECT_SPLITTER_SETTINGS_PATH=str(settings_path)))
            hwnd = None
            try:
                hwnd = until(lambda: find_process_window(process.pid))
                until(lambda: u.IsWindowVisible(hwnd))
                def control(id):
                    child = u.GetDlgItem(hwnd, id)
                    if child:
                        return child
                    for page in (301, 302, 303, 304):
                        child = u.GetDlgItem(u.GetDlgItem(hwnd, page), id)
                        if child:
                            return child
                    self.fail(f'Missing control {id}')
                def text(id):
                    buffer = c.create_unicode_buffer(32768)
                    u.SendMessageW(control(id), 0xD, len(buffer), c.addressof(buffer))
                    return buffer.value
                def set_text(id, value):
                    buffer = c.create_unicode_buffer(str(value))
                    self.assertTrue(u.SendMessageW(control(id), 0xC, 0, c.addressof(buffer)))
                def dispatch(id):
                    focus(id)
                    self.assertTrue(inside_client(id))
                    u.SendMessageW(control(id), 0xF5, 0, 0)
                def inside_client(id, whole=True):
                    rect, client, origin = w.RECT(), w.RECT(), w.POINT()
                    u.GetWindowRect(control(id), c.byref(rect))
                    u.GetClientRect(hwnd, c.byref(client))
                    u.ClientToScreen(hwnd, c.byref(origin))
                    return (rect.right > rect.left and rect.bottom > rect.top
                            and rect.left >= origin.x and rect.top >= origin.y
                            and rect.left < origin.x + client.right
                            and rect.top < origin.y + client.bottom
                            and (not whole or (rect.right <= origin.x + client.right
                                               and rect.bottom <= origin.y + client.bottom)))
                class GuiThreadInfo(c.Structure):
                    _fields_ = [('size', w.DWORD), ('flags', w.DWORD),
                                ('active', w.HWND), ('focus', w.HWND),
                                ('capture', w.HWND), ('menu_owner', w.HWND),
                                ('move_size', w.HWND), ('caret', w.HWND),
                                ('caret_rect', w.RECT)]
                u.GetGUIThreadInfo.argtypes = [w.DWORD, c.c_void_p]
                thread = u.GetWindowThreadProcessId(hwnd, None)
                def focused():
                    info = GuiThreadInfo()
                    info.size = c.sizeof(info)
                    self.assertTrue(u.GetGUIThreadInfo(thread, c.byref(info)))
                    return info.focus
                def focus(id, whole=True):
                    # Walk the real native tab order, including scroll-to-focus;
                    # do not send a fake WM_SETFOCUS notification to the target.
                    target = control(id)
                    for _ in range(60):
                        current = focused()
                        if current == target:
                            break
                        u.PostMessageW(current or hwnd, 0x100, 0x09, 0)
                        until(lambda: focused() != current)
                    self.assertEqual(focused(), target, f'Control {id} unreachable by Tab')
                    until(lambda: inside_client(id, whole))
                scale = u.GetDpiForWindow(hwnd) / 96
                work = w.RECT()
                self.assertTrue(u.SystemParametersInfoW(0x0030, 0, c.byref(work), 0))  # SPI_GETWORKAREA
                initial = w.RECT()
                u.GetWindowRect(hwnd, c.byref(initial))
                self.assertGreaterEqual(initial.left, work.left)
                self.assertGreaterEqual(initial.top, work.top)
                self.assertLessEqual(initial.right, work.right)
                self.assertLessEqual(initial.bottom, work.bottom)
                small_width = min(round(560 * scale), work.right - work.left - 40)
                small_height = min(round(420 * scale), work.bottom - work.top - 40)
                class MinMaxInfo(c.Structure):
                    _fields_ = [('reserved', w.POINT), ('max_size', w.POINT),
                                ('max_position', w.POINT), ('min_track', w.POINT),
                                ('max_track', w.POINT)]
                limits = MinMaxInfo()
                u.SendMessageW(hwnd, 0x24, 0, c.addressof(limits))  # WM_GETMINMAXINFO
                self.assertLessEqual(limits.min_track.x, small_width)
                self.assertLessEqual(limits.min_track.y, small_height)
                self.assertTrue(u.MoveWindow(hwnd, 20, 20, small_width, small_height, True))
                actual, client = w.RECT(), w.RECT()
                u.GetWindowRect(hwnd, c.byref(actual))
                u.GetClientRect(hwnd, c.byref(client))
                self.assertEqual(actual.right - actual.left, small_width)
                self.assertEqual(actual.bottom - actual.top, small_height)
                self.assertLess(client.right / scale, 850)
                self.assertLess(client.bottom / scale, 710)
                until(lambda: u.GetWindowLongPtrW(hwnd, -16) & 0x00100000, seconds=2)
                until(lambda: u.GetWindowLongPtrW(hwnd, -16) & 0x00200000, seconds=2)
                dispatch(170)
                until(lambda: u.IsWindowVisible(u.GetDlgItem(hwnd, 304)))
                focus(404)
                # A real keyboard Tab must bring the next field into the viewport.
                u.PostMessageW(control(404), 0x100, 0x09, 0)
                until(lambda: inside_client(406))
                set_text(409, '7')
                set_text(413, root)
                # Bottom settings actions are initially outside this logical view.
                self.assertFalse(inside_client(417))
                focus(417)
                self.assertTrue(inside_client(418))
                u.SendMessageW(control(417), 0xF5, 0, 0)
                self.assertEqual(json.loads(settings_path.read_text(encoding='utf-8'))['part_mib'], 7)
                self.assertIn('Settings saved.', text(419))
                u.SendMessageW(hwnd, 0x115, 7, 0)  # SB_BOTTOM reveals feedback too.
                self.assertTrue(inside_client(419, whole=False))
                try:
                    from PIL import ImageGrab
                except ImportError:
                    pass
                else:
                    u.SetForegroundWindow.argtypes = [w.HWND]
                    if u.SetForegroundWindow(hwnd):
                        time.sleep(.1)
                        rect = w.RECT()
                        u.GetWindowRect(hwnd, c.byref(rect))
                        image_path = Path(tempfile.gettempdir()) / 'project-splitter-settings-small-viewport-screen.png'
                        ImageGrab.grab(bbox=(rect.left, rect.top, rect.right, rect.bottom), all_screens=True).save(str(image_path))
                        print(f'Native small-viewport capture: {image_path}', flush=True)
                focus(418)
                u.SendMessageW(control(418), 0xF5, 0, 0)
                self.assertEqual(text(409), '100')
                self.assertEqual(json.loads(settings_path.read_text(encoding='utf-8'))['part_mib'], 7)
                self.assertIn('Default values are ready.', text(419))
                # Native scrollbar commands and wheel messages move the canvas,
                # not isolated controls. Test both axes without machine settings.
                u.SendMessageW(hwnd, 0x115, 6, 0)  # WM_VSCROLL / SB_TOP
                self.assertEqual(u.GetScrollPos(hwnd, 1), 0)
                wheel_lines = w.UINT()
                u.SystemParametersInfoW(0x0068, 0, c.byref(wheel_lines), 0)  # SPI_GETWHEELSCROLLLINES
                u.SendMessageW(hwnd, 0x20A, ((-120 & 0xffff) << 16), 0)
                if wheel_lines.value:
                    self.assertGreater(u.GetScrollPos(hwnd, 1), 0)
                u.SendMessageW(hwnd, 0x114, 7, 0)  # WM_HSCROLL / SB_RIGHT
                self.assertGreater(u.GetScrollPos(hwnd, 0), 0)
                u.SendMessageW(hwnd, 0x115, 7, 0)  # WM_VSCROLL / SB_BOTTOM
                self.assertGreater(u.GetScrollPos(hwnd, 1), 0)
                focus(417)
                self.assertTrue(inside_client(417))
                # Every page retains accessible actions after scrolling/navigation.
                for section, targets in (
                    (134, (148, 149)), (121, (101, 110, 111, 116, 119)),
                    (122, (102, 112, 113)), (135, (161, 162, 163)),
                    (170, (409, 417, 418)),
                ):
                    dispatch(section)
                    for target in targets:
                        focus(target, whole=target != 161)
                # Resizing to fullscreen must discard stale scroll offsets when
                # the monitor can fit the canvas; leaving it restores reachability.
                u.PostMessageW(control(417), 0x100, 0x7A, 0)
                until(lambda: not u.GetWindowLongPtrW(hwnd, -16) & 0x00C00000)
                focus(417)
                self.assertTrue(inside_client(417))
                u.PostMessageW(control(417), 0x100, 0x1B, 0)
                until(lambda: u.GetWindowLongPtrW(hwnd, -16) & 0x00C00000)
                focus(418)
                self.assertTrue(inside_client(418))
            finally:
                if process.poll() is None:
                    if hwnd:
                        u.PostMessageW(hwnd, 0x10, 0, 0)
                    try:
                        process.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        process.kill()
                        process.wait()


if __name__ == '__main__':
    unittest.main()
