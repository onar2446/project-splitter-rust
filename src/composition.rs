//! Live layered-child composition, following Microsoft's layered child window sample:
//! https://learn.microsoft.com/windows/win32/directcomp/how-to--animate-the-bitmap-of-a-layered-child-window
//!
//! The HWND surfaces remain live: no application-owned bitmap or rendering loop is involved.

use std::mem::{size_of, zeroed};
use std::ptr::null_mut;
use winapi::ctypes::c_void;
use winapi::shared::guiddef::GUID;
use winapi::shared::minwindef::{BOOL, DWORD, HMODULE};
use winapi::shared::ntdef::HRESULT;
use winapi::shared::windef::{HWND, POINT, RECT};
use winapi::um::libloaderapi::{
    FreeLibrary, GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use winapi::um::unknwnbase::{IUnknown, IUnknownVtbl};
use winapi::um::winuser::{
    GetDpiForWindow, GetWindowRect, RDW_ALLCHILDREN, RDW_ERASE, RDW_INVALIDATE, RedrawWindow,
    ScreenToClient,
};

const DURATION: f32 = 0.160;
const DWMWA_CLOAK: DWORD = 13;
const DEVICE_IID: GUID = GUID {
    Data1: 0xc37ea93a,
    Data2: 0xe7aa,
    Data3: 0x450d,
    Data4: [0xb1, 0x6f, 0x97, 0x46, 0xcb, 0x04, 0x07, 0xf3],
};

type CreateDevice =
    unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut Device) -> HRESULT;
type SetWindowAttribute = unsafe extern "system" fn(HWND, DWORD, *const c_void, DWORD) -> HRESULT;

// Only the used portion of each COM vtable is bound here. Reserved entries retain the
// exact SDK slot order but are never called. Enabling winapi's dcomp feature would
// unconditionally link dcomp.lib (and its rendering dependencies) on GNU toolchains.
type ReservedMethod = unsafe extern "system" fn();

#[repr(C)]
struct Device {
    vtable: *const DeviceVtable,
}

#[repr(C)]
struct DeviceVtable {
    unknown: IUnknownVtbl,
    commit: unsafe extern "system" fn(*mut Device) -> HRESULT,
    wait_for_commit_completion: ReservedMethod,
    get_frame_statistics: ReservedMethod,
    create_target_for_hwnd:
        unsafe extern "system" fn(*mut Device, HWND, BOOL, *mut *mut Target) -> HRESULT,
    create_visual: unsafe extern "system" fn(*mut Device, *mut *mut Visual) -> HRESULT,
    create_surface: ReservedMethod,
    create_virtual_surface: ReservedMethod,
    create_surface_from_handle: ReservedMethod,
    create_surface_from_hwnd:
        unsafe extern "system" fn(*mut Device, HWND, *mut *mut IUnknown) -> HRESULT,
    create_translate_transform: ReservedMethod,
    create_scale_transform: ReservedMethod,
    create_rotate_transform: ReservedMethod,
    create_skew_transform: ReservedMethod,
    create_matrix_transform: ReservedMethod,
    create_transform_group: ReservedMethod,
    create_translate_transform_3d: ReservedMethod,
    create_scale_transform_3d: ReservedMethod,
    create_rotate_transform_3d: ReservedMethod,
    create_matrix_transform_3d: ReservedMethod,
    create_transform_3d_group: ReservedMethod,
    create_effect_group: ReservedMethod,
    create_rectangle_clip: ReservedMethod,
    create_animation: unsafe extern "system" fn(*mut Device, *mut *mut Animation) -> HRESULT,
}

#[repr(C)]
struct Target {
    vtable: *const TargetVtable,
}

#[repr(C)]
struct TargetVtable {
    unknown: IUnknownVtbl,
    set_root: unsafe extern "system" fn(*mut Target, *mut Visual) -> HRESULT,
}

#[repr(C)]
struct Visual {
    vtable: *const VisualVtable,
}

#[repr(C)]
struct Clip {
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
}

#[repr(C)]
struct VisualVtable {
    unknown: IUnknownVtbl,
    set_offset_x_animation: unsafe extern "system" fn(*mut Visual, *mut Animation) -> HRESULT,
    set_offset_x: unsafe extern "system" fn(*mut Visual, f32) -> HRESULT,
    set_offset_y_animation: ReservedMethod,
    set_offset_y: unsafe extern "system" fn(*mut Visual, f32) -> HRESULT,
    set_transform_object: ReservedMethod,
    set_transform_matrix: ReservedMethod,
    set_transform_parent: ReservedMethod,
    set_effect: ReservedMethod,
    set_bitmap_interpolation_mode: ReservedMethod,
    set_border_mode: ReservedMethod,
    set_clip_object: ReservedMethod,
    set_clip_rect: unsafe extern "system" fn(*mut Visual, *const Clip) -> HRESULT,
    set_content: unsafe extern "system" fn(*mut Visual, *mut IUnknown) -> HRESULT,
    add_visual: unsafe extern "system" fn(*mut Visual, *mut Visual, BOOL, *mut Visual) -> HRESULT,
    remove_visual: ReservedMethod,
    remove_all_visuals: unsafe extern "system" fn(*mut Visual) -> HRESULT,
}

#[repr(C)]
struct Animation {
    vtable: *const AnimationVtable,
}

#[repr(C)]
struct AnimationVtable {
    unknown: IUnknownVtbl,
    reset: unsafe extern "system" fn(*mut Animation) -> HRESULT,
    set_absolute_begin_time: ReservedMethod,
    add_cubic: unsafe extern "system" fn(*mut Animation, f64, f32, f32, f32, f32) -> HRESULT,
    add_sinusoidal: ReservedMethod,
    add_repeat: ReservedMethod,
    end: unsafe extern "system" fn(*mut Animation, f64, f32) -> HRESULT,
}

/// An owned COM reference. All supported interfaces have IUnknown as their first base.
struct Com<T>(*mut T);

impl<T> Com<T> {
    unsafe fn create(create: impl FnOnce(*mut *mut T) -> HRESULT) -> Option<Self> {
        let mut pointer = null_mut();
        let result = create(&mut pointer);
        if pointer.is_null() {
            return None;
        }
        let owned = Self(pointer);
        (result >= 0).then_some(owned)
    }
}

impl<T> Drop for Com<T> {
    fn drop(&mut self) {
        unsafe {
            (*(self.0 as *mut IUnknown)).Release();
        }
    }
}

struct Library(HMODULE);

impl Library {
    unsafe fn load(name: &[u16]) -> Option<Self> {
        unsafe {
            let module = LoadLibraryExW(name.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
            if module.is_null() {
                None
            } else {
                Some(Self(module))
            }
        }
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        unsafe {
            FreeLibrary(self.0);
        }
    }
}

struct Page {
    visual: Com<Visual>,
    _surface: Com<IUnknown>,
}

impl Page {
    unsafe fn new(device: &Com<Device>, window: HWND) -> Option<Self> {
        unsafe {
            let methods = &*(*device.0).vtable;
            let visual = Com::create(|out| (methods.create_visual)(device.0, out))?;
            let surface =
                Com::create(|out| (methods.create_surface_from_hwnd)(device.0, window, out))?;
            if ((*(*visual.0).vtable).set_content)(visual.0, surface.0) < 0 {
                return None;
            }
            Some(Self {
                visual,
                _surface: surface,
            })
        }
    }
}

// Release the target before the visual tree, and the device after its children.
struct Scene {
    target: Com<Target>,
    root: Com<Visual>,
    pages: [Page; 4],
    animation: Com<Animation>,
    device: Com<Device>,
}

impl Scene {
    unsafe fn clear(&self, index: usize) -> bool {
        unsafe {
            let removed = ((*(*self.root.0).vtable).remove_all_visuals)(self.root.0) >= 0;
            let visual = self.pages[index].visual.0;
            let reset = ((*(*visual).vtable).set_offset_x)(visual, 0.0) >= 0;
            let committed = ((*(*self.device.0).vtable).commit)(self.device.0) >= 0;
            removed && reset && committed
        }
    }
}

/// Owns one persistent main-window target and four live HWND surfaces.
/// Use and destroy this object on the windows' UI thread, before destroying the HWNDs.
/// The parent owns visibility, painting, focus, and a single post-animation cleanup timer.
pub struct Composer {
    scene: Option<Scene>,
    main: HWND,
    windows: [HWND; 4],
    selected: Option<usize>,
    cloaked: Option<usize>,
    set_window_attribute: SetWindowAttribute,
    // Keep the DLLs loaded until every COM reference and function call is finished.
    _libraries: [Library; 2],
}

impl Composer {
    /// Pages must be layered children initialized with opaque layered attributes.
    /// Failure leaves all pages untouched and usable as ordinary native windows.
    pub unsafe fn new(main: HWND, pages: [HWND; 4]) -> Option<Self> {
        unsafe {
            let dcomp = Library::load(&[100, 99, 111, 109, 112, 46, 100, 108, 108, 0])?;
            let dwm = Library::load(&[100, 119, 109, 97, 112, 105, 46, 100, 108, 108, 0])?;
            let create_address = GetProcAddress(dcomp.0, c"DCompositionCreateDevice".as_ptr());
            let cloak_address = GetProcAddress(dwm.0, c"DwmSetWindowAttribute".as_ptr());
            if create_address.is_null() || cloak_address.is_null() {
                return None;
            }
            let create_device: CreateDevice = std::mem::transmute(create_address);
            let set_window_attribute: SetWindowAttribute = std::mem::transmute(cloak_address);
            // A DXGI device is unnecessary for HWND-backed surfaces; no drawn surfaces exist.
            let device = Com::create(|out| create_device(null_mut(), &DEVICE_IID, out))?;
            let methods = &*(*device.0).vtable;
            let target =
                Com::create(|out| (methods.create_target_for_hwnd)(device.0, main, 1, out))?;
            let root = Com::create(|out| (methods.create_visual)(device.0, out))?;
            let page_objects = [
                Page::new(&device, pages[0])?,
                Page::new(&device, pages[1])?,
                Page::new(&device, pages[2])?,
                Page::new(&device, pages[3])?,
            ];
            let animation = Com::create(|out| (methods.create_animation)(device.0, out))?;
            if ((*(*target.0).vtable).set_root)(target.0, root.0) < 0
                || (methods.commit)(device.0) < 0
            {
                return None;
            }
            Some(Self {
                scene: Some(Scene {
                    target,
                    root,
                    pages: page_objects,
                    animation,
                    device,
                }),
                main,
                windows: pages,
                selected: None,
                cloaked: None,
                set_window_attribute,
                _libraries: [dcomp, dwm],
            })
        }
    }

    unsafe fn cloak(&self, index: usize, enabled: bool) -> bool {
        unsafe {
            let enabled: BOOL = enabled.into();
            (self.set_window_attribute)(
                self.windows[index],
                DWMWA_CLOAK,
                (&enabled as *const BOOL).cast(),
                size_of::<BOOL>() as DWORD,
            ) >= 0
        }
    }

    /// Stop using a failed device altogether: dropping its target removes any stale tree.
    unsafe fn abandon(&mut self) {
        unsafe {
            if let Some(scene) = self.scene.take() {
                ((*(*scene.target.0).vtable).set_root)(scene.target.0, null_mut());
                ((*(*scene.device.0).vtable).commit)(scene.device.0);
                drop(scene);
            }
            if let Some(index) = self.cloaked.take() {
                self.cloak(index, false);
            }
        }
    }

    /// The parent must show and paint the incoming page and hide the outgoing page first.
    /// Returns true only when an animation was committed: schedule one ~180ms cleanup.
    /// False means the ordinary native page is revealed, including when animate is false.
    pub unsafe fn select(&mut self, index: usize, animate: bool) -> bool {
        unsafe {
            self.settle();
            if index >= self.windows.len() {
                return false;
            }
            let previous = self.selected.replace(index);
            if !animate || self.scene.is_none() {
                self.cloak(index, false);
                return false;
            }
            let scene = self.scene.as_ref().unwrap();
            let mut bounds: RECT = zeroed();
            let mut origin: POINT = zeroed();
            if GetWindowRect(self.windows[index], &mut bounds) == 0 {
                self.abandon();
                return false;
            }
            origin.x = bounds.left;
            origin.y = bounds.top;
            if ScreenToClient(self.main, &mut origin) == 0 {
                self.abandon();
                return false;
            }
            let clip = Clip {
                left: 0.0,
                top: 0.0,
                right: (bounds.right - bounds.left) as f32,
                bottom: (bounds.bottom - bounds.top) as f32,
            };
            let direction = if previous.is_some_and(|old| index < old) {
                -1.0
            } else {
                1.0
            };
            let distance = direction * 12.0 * GetDpiForWindow(self.main).max(96) as f32 / 96.0;
            let root = scene.root.0;
            let root_methods = &*(*root).vtable;
            let visual = scene.pages[index].visual.0;
            let animation = scene.animation.0;
            let animation_methods = &*(*animation).vtable;
            // x(t) = distance * (1 - t / duration)^3: zero terminal velocity.
            let prepared = (animation_methods.reset)(animation) >= 0
                && (animation_methods.add_cubic)(
                    animation,
                    0.0,
                    distance,
                    -3.0 * distance / DURATION,
                    3.0 * distance / (DURATION * DURATION),
                    -distance / (DURATION * DURATION * DURATION),
                ) >= 0
                && (animation_methods.end)(animation, DURATION as f64, 0.0) >= 0
                && (root_methods.set_offset_x)(root, origin.x as f32) >= 0
                && (root_methods.set_offset_y)(root, origin.y as f32) >= 0
                && (root_methods.set_clip_rect)(root, &clip) >= 0
                && (root_methods.remove_all_visuals)(root) >= 0
                && ((*(*visual).vtable).set_offset_x_animation)(visual, animation) >= 0
                && (root_methods.add_visual)(root, visual, 1, null_mut()) >= 0;
            if !prepared || !self.cloak(index, true) {
                self.abandon();
                self.cloak(index, false);
                return false;
            }
            self.cloaked = Some(index);
            if ((*(*scene.device.0).vtable).commit)(scene.device.0) < 0 {
                self.abandon();
                return false;
            }
            true
        }
    }

    /// Reveal the native page and empty the retained root after the compositor finishes.
    /// Also safe for early cancellation; never waits for the compositor or advances frames.
    pub unsafe fn settle(&mut self) {
        unsafe {
            let Some(index) = self.cloaked.take() else {
                return;
            };
            let revealed = self.cloak(index, false);
            let cleared = self.scene.as_ref().is_none_or(|scene| scene.clear(index));
            if !revealed || !cleared {
                self.cloaked = (!revealed).then_some(index);
                self.abandon();
            }
            // Uncloaking does not guarantee the redirected native surface is dirty.
            // Invalidate here; the owner flushes only after releasing its App borrow.
            RedrawWindow(
                self.windows[index],
                std::ptr::null(),
                null_mut(),
                RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN,
            );
        }
    }

    /// HWND redirection surfaces must be renewed after the native layered backing
    /// stores change size. Keep the existing target, device, and empty visual root.
    pub unsafe fn refresh_surfaces(&mut self) {
        unsafe {
            self.settle();
            let Some(scene) = self.scene.as_mut() else {
                return;
            };
            let refreshed = (|| {
                Some([
                    Page::new(&scene.device, self.windows[0])?,
                    Page::new(&scene.device, self.windows[1])?,
                    Page::new(&scene.device, self.windows[2])?,
                    Page::new(&scene.device, self.windows[3])?,
                ])
            })();
            if let Some(pages) = refreshed {
                scene.pages = pages;
            } else {
                self.abandon();
            }
        }
    }

    pub unsafe fn cancel(&mut self) {
        unsafe {
            self.settle();
        }
    }
}

impl Drop for Composer {
    fn drop(&mut self) {
        unsafe {
            self.settle();
            self.abandon();
            for index in 0..self.windows.len() {
                self.cloak(index, false);
            }
        }
    }
}
