use crate::appearance::{self, Activity, Fullscreen};
use crate::core;
use crate::settings::Settings;
use anyhow::{Context, Result, ensure};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::OsString;
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Instant;
use winapi::shared::minwindef::*;
use winapi::shared::windef::*;
use winapi::um::combaseapi::{CoInitializeEx, CoTaskMemFree, CoUninitialize};
use winapi::um::commctrl::*;
use winapi::um::commdlg::*;
use winapi::um::libloaderapi::GetModuleHandleW;
use winapi::um::objbase::COINIT_APARTMENTTHREADED;
use winapi::um::shellapi::ShellExecuteW;
use winapi::um::shlobj::*;
use winapi::um::wingdi::*;
use winapi::um::winuser::*;

const PROJECT: i32 = 101;
const PARTS: i32 = 102;
const PROJECT_BROWSE: i32 = 103;
const PARTS_BROWSE: i32 = 104;
const OUTPUT: i32 = 105;
const OUTPUT_BROWSE: i32 = 106;
const EXCLUDES: i32 = 107;
const PART_SIZE: i32 = 108;
const COMPRESSION: i32 = 109;
const PREVIEW: i32 = 110;
const PACK: i32 = 111;
const VERIFY: i32 = 112;
const JOIN: i32 = 113;
const CANCEL: i32 = 114;
const OPEN: i32 = 115;
const FILES: i32 = 116;
const FILTER: i32 = 117;
const STATUS: i32 = 118;
const LOG: i32 = 119;
const PROGRESS: i32 = 120;
const TAB_PACK: i32 = 121;
const TAB_RESTORE: i32 = 122;
const SUMMARY: i32 = 123;
const OUTPUT_NAME: i32 = 124;
const OUTPUT_NAME_LABEL: i32 = 125;
const SOURCE_LABEL: i32 = 126;
const OUTPUT_LABEL: i32 = 127;
const SIZE_LABEL: i32 = 128;
const COMP_LABEL: i32 = 129;
const EXCLUDE_LABEL: i32 = 130;
const FOOTNOTE: i32 = 131;
const FILTER_LABEL: i32 = 132;
const TAB_HOME: i32 = 134;
const TAB_GUIDE: i32 = 135;
const HOME_TITLE: i32 = 140;
const HOME_NOTE: i32 = 141;
const PACK_IMAGE: i32 = 142;
const RESTORE_IMAGE: i32 = 143;
const PACK_TITLE: i32 = 144;
const RESTORE_TITLE: i32 = 145;
const PACK_NOTE: i32 = 146;
const RESTORE_NOTE: i32 = 147;
const START_PACK: i32 = 148;
const START_RESTORE: i32 = 149;
const HOME_SAFETY: i32 = 150;
const GUIDE_TITLE: i32 = 160;
const GUIDE_TEXT: i32 = 161;
const GUIDE_PACK: i32 = 162;
const GUIDE_RESTORE: i32 = 163;
const TAB_SETTINGS: i32 = 170;
const SETTINGS_TITLE: i32 = 400;
const SETTINGS_INTRO: i32 = 401;
const SETTINGS_GENERAL: i32 = 402;
const SETTINGS_MOTION_LABEL: i32 = 403;
const SETTINGS_MOTION: i32 = 404;
const SETTINGS_SPLASH_LABEL: i32 = 405;
const SETTINGS_SPLASH: i32 = 406;
const SETTINGS_ARCHIVE: i32 = 407;
const SETTINGS_PART_LABEL: i32 = 408;
const SETTINGS_PART: i32 = 409;
const SETTINGS_COMPRESSION_LABEL: i32 = 410;
const SETTINGS_COMPRESSION: i32 = 411;
const SETTINGS_OUTPUT: i32 = 412;
const SETTINGS_FOLDER: i32 = 413;
const SETTINGS_BROWSE: i32 = 414;
const SETTINGS_EXCLUSIONS: i32 = 415;
const SETTINGS_EXCLUDES: i32 = 416;
const SETTINGS_SAVE: i32 = 417;
const SETTINGS_RESET: i32 = 418;
const SETTINGS_STATUS: i32 = 419;
const SETTINGS_MOTION_HINT: i32 = 420;
const SETTINGS_SPLASH_HINT: i32 = 421;
const SETTINGS_PART_HINT: i32 = 422;
const SETTINGS_COMPRESSION_HINT: i32 = 423;
const SETTINGS_FOLDER_LABEL: i32 = 424;
const SETTINGS_FOLDER_HINT: i32 = 425;
const SETTINGS_EXCLUDES_HINT: i32 = 426;
const SETTINGS_SAVE_HINT: i32 = 427;
const SETTINGS_THEME_LABEL: i32 = 428;
const SETTINGS_THEME: i32 = 429;
const SETTINGS_THEME_HINT: i32 = 430;
const MIB: u64 = 1024 * 1024;
const FOCUS_CHANGED: UINT = WM_APP + 1;
const VIEWPORT_SUBCLASS: usize = 0x5356;
const CONTENT_WIDTH: i32 = 850;
const CONTENT_HEIGHT: i32 = 710;

#[repr(C)]
struct BrowseInfo {
    owner: HWND,
    root: *const std::ffi::c_void,
    display: *mut u16,
    title: *const u16,
    flags: UINT,
    callback: Option<unsafe extern "system" fn(HWND, UINT, LPARAM, LPARAM) -> i32>,
    parameter: LPARAM,
    image: i32,
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn SHBrowseForFolderW(info: *mut BrowseInfo) -> *mut std::ffi::c_void;
}

struct WindowState {
    app: RefCell<App>,
    composer: RefCell<Option<crate::composition::Composer>>,
    resize_pending: Cell<bool>,
    brush: HBRUSH,
    header_brush: HBRUSH,
    input_brush: HBRUSH,
    scale: f32,
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

#[derive(Clone)]
struct Request {
    operation: i32,
    project: PathBuf,
    output: PathBuf,
    manifest: PathBuf,
    part_mib: u64,
    compression: u32,
    excludes: Vec<String>,
}

struct Report {
    summary: String,
    detail: String,
    files: Vec<String>,
    reveal: Option<PathBuf>,
}

fn perform(request: Request) -> Result<Report> {
    let Request {
        operation,
        project,
        output,
        manifest,
        part_mib,
        compression,
        excludes,
    } = request;
    match operation {
        PREVIEW => {
            let project = core::inspect(&project, &excludes)?;
            let mut bytes = 0_u64;
            let mut files = Vec::with_capacity(project.files.len());
            for name in project.files {
                core::check_cancelled()?;
                let size = project.root.join(&name).metadata()?.len();
                bytes = bytes
                    .checked_add(size)
                    .context("Selected files exceed the supported size")?;
                files.push(format!("{}    {}", core::human_size(size), name.display()));
            }
            Ok(Report {
                summary: format!(
                    "{} files selected · {} before compression",
                    files.len(),
                    core::human_size(bytes)
                ),
                detail: format!(
                    "{}\r\nPreview only. Nothing written.\r\nReview the selection for secrets before packing.",
                    project.mode
                ),
                files,
                reveal: None,
            })
        }
        PACK => {
            let part_bytes = part_mib
                .checked_mul(MIB)
                .context("Part size is too large")?;
            ensure!(part_bytes > 0, "Part size must be positive");
            let result = core::pack(&core::PackOptions {
                project,
                output: output.clone(),
                part_bytes,
                compression,
                excludes,
            })?;
            let bytes = result.manifest.parts.iter().map(|p| p.size).sum();
            Ok(Report {
                summary: format!(
                    "Packed {} files into {} parts · {}",
                    result.manifest.files,
                    result.manifest.parts.len(),
                    core::human_size(bytes)
                ),
                detail: format!(
                    "{}\r\nSaved to: {}\r\nKeep ALL parts together with manifest.json. Upload them to a GitHub Release, not as repository source.",
                    result.mode,
                    output.display()
                ),
                files: result
                    .manifest
                    .parts
                    .into_iter()
                    .map(|part| format!("{}    {}", core::human_size(part.size), part.name))
                    .collect(),
                reveal: Some(output),
            })
        }
        VERIFY => {
            let result = core::verify(&manifest)?;
            Ok(Report {
                summary: format!(
                    "Verified {} parts · {}",
                    result.parts,
                    core::human_size(result.bytes)
                ),
                detail: "All part sizes and SHA-256 checksums match. Nothing written.".into(),
                files: Vec::new(),
                reveal: manifest.parent().map(PathBuf::from),
            })
        }
        JOIN => {
            core::join(&manifest, &output)?;
            Ok(Report {
                summary: "ZIP rebuilt and verified".into(),
                detail: format!(
                    "Saved to: {}\r\nThe ZIP was not extracted. Original parts are unchanged.",
                    output.display()
                ),
                files: Vec::new(),
                reveal: output.parent().map(PathBuf::from),
            })
        }
        _ => unreachable!(),
    }
}

struct App {
    hwnd: HWND,
    controls: HashMap<i32, HWND>,
    font: HFONT,
    title_font: HFONT,
    section_font: HFONT,
    restoring: bool,
    page: i32,
    pages: [HWND; 4],
    settings: Settings,
    settings_load_error: Option<String>,
    control_error: Option<String>,
    layout_key: Cell<(i32, i32, i32, i32, bool)>,
    wheel_remainder: [i32; 2],
    receiver: Option<Receiver<Result<Report>>>,
    files: Vec<String>,
    reveal: Option<PathBuf>,
    close_pending: bool,
    pack_destination: PathBuf,
    zip_destination: PathBuf,
    fullscreen: Fullscreen,
    activity: Activity,
    artwork: RefCell<crate::artwork::Gallery>,
    scale: f32,
}

impl App {
    unsafe fn control(&mut self, id: i32, class: &str, text: &str, style: DWORD) {
        unsafe {
            let style = if class == "BUTTON" {
                (style & !BS_TYPEMASK) | BS_OWNERDRAW
            } else if matches!(class, "EDIT" | "LISTBOX") {
                style & !WS_BORDER
            } else {
                style
            };
            let child = CreateWindowExW(
                0,
                wide(class).as_ptr(),
                wide(text).as_ptr(),
                WS_CHILD | WS_VISIBLE | style,
                0,
                0,
                0,
                0,
                match page_index(id) {
                    Some(index) => self.pages[index],
                    None => self.hwnd,
                },
                id as usize as HMENU,
                GetModuleHandleW(null()),
                null_mut(),
            );
            if child.is_null() && self.control_error.is_none() {
                self.control_error = Some(format!(
                    "Could not create control {id}: {}",
                    std::io::Error::last_os_error()
                ));
            }
            SendMessageW(child, WM_SETFONT, self.font as WPARAM, 1);
            if !child.is_null() {
                if class == "BUTTON" {
                    appearance::install_button(child);
                } else if matches!(class, "EDIT" | "LISTBOX" | "COMBOBOX") {
                    appearance::install_field(child, class == "COMBOBOX");
                }
            }
            if !child.is_null() {
                SetWindowSubclass(
                    child,
                    Some(viewport_control_proc),
                    VIEWPORT_SUBCLASS,
                    self.hwnd as usize,
                );
            }
            self.controls.insert(id, child);
        }
    }

    unsafe fn initialize(&mut self) -> Result<()> {
        unsafe {
            let instance = GetModuleHandleW(null());
            let mut class: WNDCLASSW = zeroed();
            class.lpfnWndProc = Some(page_proc);
            class.hInstance = instance;
            class.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
            let name = wide("ProjectSplitterPage");
            class.lpszClassName = name.as_ptr();
            RegisterClassW(&class);
            for index in 0..self.pages.len() {
                self.pages[index] = CreateWindowExW(
                    WS_EX_CONTROLPARENT | WS_EX_LAYERED,
                    name.as_ptr(),
                    null(),
                    WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
                    0,
                    0,
                    0,
                    0,
                    self.hwnd,
                    (301 + index) as HMENU,
                    instance,
                    null_mut(),
                );
                ensure!(
                    !self.pages[index].is_null(),
                    "Could not create page {}: {}",
                    301 + index,
                    std::io::Error::last_os_error()
                );
                ensure!(
                    SetLayeredWindowAttributes(self.pages[index], 0, 255, LWA_ALPHA) != 0,
                    "Could not initialize page {}: {}",
                    301 + index,
                    std::io::Error::last_os_error()
                );
            }
            self.control(200, "STATIC", "Project Splitter", SS_LEFT);
            SendMessageW(
                self.controls[&200],
                WM_SETFONT,
                self.title_font as WPARAM,
                1,
            );
            self.control(
                201,
                "STATIC",
                "Prepare a project. Keep its source untouched.",
                SS_LEFT,
            );
            self.control(
                TAB_PACK,
                "BUTTON",
                "&Pack a project",
                WS_TABSTOP | BS_AUTORADIOBUTTON | BS_PUSHLIKE | WS_GROUP,
            );
            self.control(
                TAB_RESTORE,
                "BUTTON",
                "&Check / rebuild",
                WS_TABSTOP | BS_AUTORADIOBUTTON | BS_PUSHLIKE,
            );
            self.control(TAB_SETTINGS, "BUTTON", "&Settings", WS_TABSTOP);
            self.control(TAB_HOME, "BUTTON", "&Home", WS_TABSTOP);
            self.control(TAB_GUIDE, "BUTTON", "&Guide", WS_TABSTOP);
            self.control(
                HOME_TITLE,
                "STATIC",
                "Your project. Ready to share.",
                SS_LEFT,
            );
            SendMessageW(
                self.controls[&HOME_TITLE],
                WM_SETFONT,
                self.title_font as WPARAM,
                1,
            );
            self.control(
                HOME_NOTE,
                "STATIC",
                "Split a project into portable parts, or bring an archive back together.",
                SS_LEFT,
            );
            self.control(
                PACK_IMAGE,
                "STATIC",
                "Project folder becoming archive parts",
                SS_OWNERDRAW,
            );
            self.control(
                RESTORE_IMAGE,
                "STATIC",
                "Archive parts verified with a shield",
                SS_OWNERDRAW,
            );
            self.control(PACK_TITLE, "STATIC", "Pack a project", SS_LEFT);
            self.control(
                RESTORE_TITLE,
                "STATIC",
                "Verify & rebuild",
                SS_LEFT | SS_NOPREFIX,
            );
            self.control(PACK_NOTE, "STATIC", "Preview your files, choose a part limit, then create a filtered ZIP split into parts.", SS_LEFT);
            self.control(
                RESTORE_NOTE,
                "STATIC",
                "Check part sizes and SHA-256 checksums. Rebuild a ZIP when you need it.",
                SS_LEFT,
            );
            self.control(START_PACK, "BUTTON", "Start packing", WS_TABSTOP);
            self.control(START_RESTORE, "BUTTON", "Open an archive", WS_TABSTOP);
            self.control(HOME_SAFETY, "STATIC", "Your source stays untouched. Existing outputs are never overwritten.\r\nReview files for secrets before sharing; filename filters are not a secret scanner.", SS_LEFT);
            self.control(
                GUIDE_TITLE,
                "STATIC",
                "A safe path from project to archive",
                SS_LEFT,
            );
            SendMessageW(
                self.controls[&GUIDE_TITLE],
                WM_SETFONT,
                self.title_font as WPARAM,
                1,
            );
            self.control(GUIDE_TEXT, "EDIT", "PACK A PROJECT\r\nChoose your project folder and a destination outside it. Use Preview files to review what will be included. Git ignore rules are used when available; add exclusion globs for anything else you want to leave out.\r\n\r\nCREATE PORTABLE PARTS\r\nChoose a part limit in MiB and a compression level. Create parts writes a new folder containing numbered parts and manifest.json. Keep every part together with the manifest. For GitHub distribution, attach them to a Release rather than committing them as source.\r\n\r\nVERIFY OR REBUILD\r\nOpen manifest.json in Check / rebuild. Verify checks all part sizes and SHA-256 checksums without writing a ZIP. Rebuild ZIP verifies first and writes a new ZIP; it does not extract files.\r\n\r\nSAFETY & SHORTCUTS\r\nOriginal files are not modified. Existing outputs are not overwritten. Cancel waits for incomplete-output cleanup. Filename exclusions cannot detect every secret. F11 enters or exits full screen; Escape leaves full screen.", WS_TABSTOP | ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL | WS_VSCROLL);
            self.control(GUIDE_PACK, "BUTTON", "Go to packing", WS_TABSTOP);
            self.control(GUIDE_RESTORE, "BUTTON", "Go to verification", WS_TABSTOP);
            self.control(SOURCE_LABEL, "STATIC", "Project folder", SS_LEFT);
            self.control(PROJECT, "EDIT", "", WS_TABSTOP | ES_AUTOHSCROLL);
            self.control(PROJECT_BROWSE, "BUTTON", "Browse…", WS_TABSTOP);
            self.control(PARTS, "EDIT", "", WS_TABSTOP | ES_AUTOHSCROLL);
            self.control(PARTS_BROWSE, "BUTTON", "Browse…", WS_TABSTOP);
            self.control(
                OUTPUT_LABEL,
                "STATIC",
                "Save parts inside this parent folder",
                SS_LEFT,
            );
            self.control(OUTPUT, "EDIT", "", WS_TABSTOP | ES_AUTOHSCROLL);
            self.control(OUTPUT_BROWSE, "BUTTON", "Browse…", WS_TABSTOP);
            self.control(OUTPUT_NAME_LABEL, "STATIC", "New folder name", SS_LEFT);
            self.control(
                OUTPUT_NAME,
                "EDIT",
                "project-parts",
                WS_TABSTOP | ES_AUTOHSCROLL,
            );
            self.control(SIZE_LABEL, "STATIC", "Part limit (MiB)", SS_LEFT);
            self.control(
                PART_SIZE,
                "EDIT",
                "49",
                WS_TABSTOP | ES_NUMBER | ES_AUTOHSCROLL,
            );
            self.control(COMP_LABEL, "STATIC", "Compression", SS_LEFT);
            self.control(
                COMPRESSION,
                "COMBOBOX",
                "",
                WS_TABSTOP | CBS_DROPDOWNLIST | WS_VSCROLL,
            );
            for label in [
                "0 · No compression",
                "1 · Fast",
                "6 · Balanced",
                "9 · Smallest",
            ] {
                SendMessageW(
                    self.controls[&COMPRESSION],
                    CB_ADDSTRING,
                    0,
                    wide(label).as_ptr() as LPARAM,
                );
            }
            SendMessageW(self.controls[&COMPRESSION], CB_SETCURSEL, 2, 0);
            self.control(
                EXCLUDE_LABEL,
                "STATIC",
                "Extra exclusions · one glob per line, e.g. dist/*",
                SS_LEFT,
            );
            self.control(
                EXCLUDES,
                "EDIT",
                "",
                WS_TABSTOP | ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN | WS_VSCROLL,
            );
            self.control(PREVIEW, "BUTTON", "Pre&view files", WS_TABSTOP);
            self.control(
                PACK,
                "BUTTON",
                "Create &parts",
                WS_TABSTOP | BS_DEFPUSHBUTTON,
            );
            self.control(VERIFY, "BUTTON", "&Verify parts", WS_TABSTOP);
            self.control(
                JOIN,
                "BUTTON",
                "Rebuild &ZIP",
                WS_TABSTOP | BS_DEFPUSHBUTTON,
            );
            self.control(CANCEL, "BUTTON", "Cancel", WS_TABSTOP);
            self.control(OPEN, "BUTTON", "Open output &folder", WS_TABSTOP);
            self.control(FILTER_LABEL, "STATIC", "Files / archive parts", SS_LEFT);
            self.control(FILTER, "EDIT", "", WS_TABSTOP | ES_AUTOHSCROLL);
            SendMessageW(
                self.controls[&FILTER],
                EM_SETCUEBANNER,
                0,
                wide("Filter results by name").as_ptr() as LPARAM,
            );
            self.control(
                FILES,
                "LISTBOX",
                "",
                WS_TABSTOP | WS_VSCROLL | WS_HSCROLL | LBS_NOINTEGRALHEIGHT | LBS_NOTIFY,
            );
            self.control(
                SUMMARY,
                "STATIC",
                "Choose a project, then preview its files.",
                SS_LEFT,
            );
            self.control(STATUS, "STATIC", "Ready", SS_LEFT);
            self.control(PROGRESS, "STATIC", "", SS_OWNERDRAW);
            self.control(LOG, "EDIT", "Existing outputs are never overwritten.\r\nCommon secret and runtime files are excluded. Filename filters are not a secret scanner.", WS_TABSTOP | ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL | WS_VSCROLL);
            self.control(
                FOOTNOTE,
                "STATIC",
                "Git ignore rules are used when available. Review files before sharing.",
                SS_LEFT,
            );
            self.control(SETTINGS_TITLE, "STATIC", "Settings", SS_LEFT);
            SendMessageW(
                self.controls[&SETTINGS_TITLE],
                WM_SETFONT,
                self.title_font as WPARAM,
                1,
            );
            self.control(SETTINGS_INTRO, "STATIC", "Choose your preferences and packing defaults. Save to apply them now and next time.", SS_LEFT);
            self.control(SETTINGS_GENERAL, "STATIC", "General", SS_LEFT);
            self.control(SETTINGS_THEME_LABEL, "STATIC", "Dark mode", SS_LEFT);
            self.control(
                SETTINGS_THEME,
                "COMBOBOX",
                "",
                WS_TABSTOP | CBS_DROPDOWNLIST | WS_VSCROLL,
            );
            self.control(
                SETTINGS_THEME_HINT,
                "STATIC",
                "Changes apply and save immediately.",
                SS_LEFT,
            );
            self.control(SETTINGS_MOTION_LABEL, "STATIC", "Animation", SS_LEFT);
            self.control(
                SETTINGS_MOTION,
                "COMBOBOX",
                "",
                WS_TABSTOP | CBS_DROPDOWNLIST | WS_VSCROLL,
            );
            self.control(SETTINGS_SPLASH_LABEL, "STATIC", "Startup screen", SS_LEFT);
            self.control(
                SETTINGS_SPLASH,
                "COMBOBOX",
                "",
                WS_TABSTOP | CBS_DROPDOWNLIST | WS_VSCROLL,
            );
            self.control(SETTINGS_ARCHIVE, "STATIC", "Archive defaults", SS_LEFT);
            self.control(SETTINGS_PART_LABEL, "STATIC", "Part limit (MiB)", SS_LEFT);
            self.control(
                SETTINGS_PART,
                "EDIT",
                "",
                WS_TABSTOP | ES_NUMBER | ES_AUTOHSCROLL,
            );
            self.control(SETTINGS_COMPRESSION_LABEL, "STATIC", "Compression", SS_LEFT);
            self.control(
                SETTINGS_COMPRESSION,
                "COMBOBOX",
                "",
                WS_TABSTOP | CBS_DROPDOWNLIST | WS_VSCROLL,
            );
            self.control(SETTINGS_OUTPUT, "STATIC", "Save location", SS_LEFT);
            self.control(
                SETTINGS_FOLDER_LABEL,
                "STATIC",
                "Parent folder for new parts",
                SS_LEFT,
            );
            self.control(SETTINGS_FOLDER, "EDIT", "", WS_TABSTOP | ES_AUTOHSCROLL);
            self.control(SETTINGS_BROWSE, "BUTTON", "Browse…", WS_TABSTOP);
            self.control(SETTINGS_EXCLUSIONS, "STATIC", "Exclusions", SS_LEFT);
            self.control(
                SETTINGS_EXCLUDES,
                "EDIT",
                "",
                WS_TABSTOP | ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN | WS_VSCROLL,
            );
            self.control(SETTINGS_SAVE, "BUTTON", "Save settings", WS_TABSTOP);
            self.control(SETTINGS_RESET, "BUTTON", "Reset defaults", WS_TABSTOP);
            self.control(SETTINGS_STATUS, "STATIC", "", SS_LEFT | SS_NOPREFIX);
            self.control(
                SETTINGS_MOTION_HINT,
                "STATIC",
                "System follows Windows animation preferences.",
                SS_LEFT,
            );
            self.control(
                SETTINGS_SPLASH_HINT,
                "STATIC",
                "Takes effect the next time you open the app.",
                SS_LEFT,
            );
            self.control(
                SETTINGS_PART_HINT,
                "STATIC",
                "Maximum size of each archive part.",
                SS_LEFT,
            );
            self.control(
                SETTINGS_COMPRESSION_HINT,
                "STATIC",
                "Balanced is a good starting point.",
                SS_LEFT,
            );
            self.control(
                SETTINGS_FOLDER_HINT,
                "STATIC",
                "Each archive gets a new folder here. Existing files stay untouched.",
                SS_LEFT,
            );
            self.control(
                SETTINGS_EXCLUDES_HINT,
                "STATIC",
                "One glob per line, for example dist/*. Added to the built-in filters.",
                SS_LEFT,
            );
            self.control(
                SETTINGS_SAVE_HINT,
                "STATIC",
                "Save also updates the current packing options. Reset only changes this draft.",
                SS_LEFT,
            );
            if let Some(error) = self.control_error.take() {
                anyhow::bail!(error);
            }
            SendMessageW(
                self.controls[&SETTINGS_EXCLUDES],
                EM_SETLIMITTEXT as UINT,
                1024 * 1024,
                0,
            );
            for id in [
                SETTINGS_GENERAL,
                SETTINGS_ARCHIVE,
                SETTINGS_OUTPUT,
                SETTINGS_EXCLUSIONS,
            ] {
                SendMessageW(
                    self.controls[&id],
                    WM_SETFONT,
                    self.section_font as WPARAM,
                    1,
                );
            }
            for (id, labels) in [
                (SETTINGS_THEME, &["Off", "On"][..]),
                (SETTINGS_MOTION, &["System", "Off"][..]),
                (SETTINGS_SPLASH, &["Show", "Skip"][..]),
                (
                    SETTINGS_COMPRESSION,
                    &[
                        "0 · No compression",
                        "1 · Fast",
                        "6 · Balanced",
                        "9 · Smallest",
                    ][..],
                ),
            ] {
                for label in labels {
                    ensure!(
                        SendMessageW(
                            self.controls[&id],
                            CB_ADDSTRING,
                            0,
                            wide(label).as_ptr() as LPARAM
                        ) >= 0,
                        "Could not fill settings options."
                    );
                }
            }
            self.fill_settings(&self.settings);
            self.apply_settings();
            self.mode(false);
            self.navigate(TAB_HOME);
            EnableWindow(self.controls[&CANCEL], 0);
            EnableWindow(self.controls[&OPEN], 0);
            if let Some(error) = &self.settings_load_error {
                self.set(SETTINGS_STATUS, error);
                self.set(LOG, error);
                self.navigate(TAB_SETTINGS);
            } else {
                self.set(
                    SETTINGS_STATUS,
                    "Changes stay in this draft until you save them.",
                );
            }
            SetTimer(self.hwnd, 1, 100, None);
            Ok(())
        }
    }

    fn fill_settings(&self, settings: &Settings) {
        unsafe {
            SendMessageW(
                self.controls[&SETTINGS_THEME],
                CB_SETCURSEL,
                settings.dark_mode as WPARAM,
                0,
            );
            SendMessageW(
                self.controls[&SETTINGS_MOTION],
                CB_SETCURSEL,
                settings.reduce_motion as WPARAM,
                0,
            );
            SendMessageW(
                self.controls[&SETTINGS_SPLASH],
                CB_SETCURSEL,
                (!settings.show_splash) as WPARAM,
                0,
            );
            let compression = [0, 1, 6, 9]
                .iter()
                .position(|&value| value == settings.compression)
                .unwrap_or(2);
            SendMessageW(
                self.controls[&SETTINGS_COMPRESSION],
                CB_SETCURSEL,
                compression,
                0,
            );
        }
        self.set(SETTINGS_PART, &settings.part_mib.to_string());
        self.set_path(SETTINGS_FOLDER, &settings.output_folder);
        self.set(
            SETTINGS_EXCLUDES,
            &settings
                .excludes
                .replace("\r\n", "\n")
                .replace('\n', "\r\n"),
        );
    }

    unsafe fn apply_theme(&mut self) {
        unsafe {
            appearance::set_dark_mode(self.settings.dark_mode);
            let state = GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) as *mut WindowState;
            if !state.is_null() {
                for (slot, color) in [
                    (&mut (*state).brush, appearance::page()),
                    (&mut (*state).header_brush, appearance::header()),
                    (&mut (*state).input_brush, appearance::surface()),
                ] {
                    let replacement = CreateSolidBrush(color);
                    if !replacement.is_null() {
                        DeleteObject(*slot as _);
                        *slot = replacement;
                    }
                }
                // Layered pages retain a redirected bitmap. Renew it so the new
                // palette reaches the page surface, not just the parent header.
                for &page in &self.pages {
                    if page.is_null() {
                        continue;
                    }
                    let style = GetWindowLongPtrW(page, GWL_EXSTYLE);
                    SetWindowLongPtrW(page, GWL_EXSTYLE, style & !(WS_EX_LAYERED as isize));
                    SetWindowLongPtrW(page, GWL_EXSTYLE, style);
                    SetLayeredWindowAttributes(page, 0, 255, LWA_ALPHA);
                }
                if let Some(composer) = (*state).composer.borrow_mut().as_mut() {
                    composer.refresh_surfaces();
                }
                for &page in &self.pages {
                    if !page.is_null() {
                        RedrawWindow(
                            page,
                            null(),
                            null_mut(),
                            RDW_INVALIDATE
                                | RDW_ERASE
                                | RDW_FRAME
                                | RDW_ALLCHILDREN
                                | RDW_UPDATENOW,
                        );
                    }
                }
            }
            appearance::window_material(self.hwnd);
            RedrawWindow(
                self.hwnd,
                null(),
                null_mut(),
                RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN | RDW_FRAME,
            );
        }
    }

    unsafe fn apply_settings(&mut self) {
        unsafe {
            self.apply_theme();
            appearance::set_reduced_motion(self.settings.reduce_motion);
            self.activity.motion = appearance::motion_enabled();
            for &control in self.controls.values() {
                SendMessageW(control, WM_SETTINGCHANGE, 0, 0);
            }
            if !self.activity.motion {
                KillTimer(self.hwnd, 2);
            }
            self.set(PART_SIZE, &self.settings.part_mib.to_string());
            let compression = [0, 1, 6, 9]
                .iter()
                .position(|&value| value == self.settings.compression)
                .unwrap_or(2);
            SendMessageW(self.controls[&COMPRESSION], CB_SETCURSEL, compression, 0);
            self.set(
                EXCLUDES,
                &self
                    .settings
                    .excludes
                    .replace("\r\n", "\n")
                    .replace('\n', "\r\n"),
            );
            self.pack_destination
                .clone_from(&self.settings.output_folder);
            if !self.restoring {
                self.set_path(OUTPUT, &self.settings.output_folder);
            }
            self.files.clear();
            self.refresh_files();
            self.set(
                SUMMARY,
                if self.restoring {
                    "Choose a manifest to verify or rebuild its ZIP."
                } else {
                    "Packing defaults updated. Preview files before packing."
                },
            );
        }
    }

    fn settings_draft(&self) -> Result<Settings> {
        let selection = |id| unsafe { SendMessageW(self.controls[&id], CB_GETCURSEL, 0, 0) };
        let theme = selection(SETTINGS_THEME);
        ensure!(matches!(theme, 0 | 1), "Choose On or Off for dark mode.");
        let motion = selection(SETTINGS_MOTION);
        let splash = selection(SETTINGS_SPLASH);
        ensure!(
            matches!(motion, 0 | 1),
            "Choose System or Off for animation."
        );
        ensure!(
            matches!(splash, 0 | 1),
            "Choose Show or Skip for the startup screen."
        );
        let compression = *[0, 1, 6, 9]
            .get(selection(SETTINGS_COMPRESSION) as usize)
            .context("Choose a compression level.")?;
        let settings = Settings {
            dark_mode: theme == 1,
            reduce_motion: motion == 1,
            show_splash: splash == 0,
            part_mib: self
                .text(SETTINGS_PART)
                .trim()
                .parse()
                .context("Part limit must be a positive whole number in MiB.")?,
            compression,
            output_folder: self
                .path(SETTINGS_FOLDER)
                .context("Check the default parent folder.")?,
            excludes: self.text(SETTINGS_EXCLUDES).replace("\r\n", "\n"),
        };
        settings.validate()?;
        Ok(settings)
    }

    unsafe fn update_theme(&mut self) {
        unsafe {
            let selected = SendMessageW(self.controls[&SETTINGS_THEME], CB_GETCURSEL, 0, 0);
            if !matches!(selected, 0 | 1) {
                return;
            }
            self.settings.dark_mode = selected == 1;
            self.apply_theme();
            let status = if self.settings_load_error.is_some() {
                "Dark mode applied. Fix the settings file before saving.".to_owned()
            } else {
                match self.settings.save() {
                    Ok(()) => "Dark mode saved.".to_owned(),
                    Err(error) => format!("Dark mode applied, but could not be saved: {error:#}"),
                }
            };
            self.set(SETTINGS_STATUS, &status);
        }
    }

    unsafe fn save_settings(&mut self) {
        unsafe {
            let settings = match self.settings_draft() {
                Ok(settings) => settings,
                Err(error) => {
                    self.set(SETTINGS_STATUS, &format!("Settings not saved: {error:#}"));
                    return;
                }
            };
            if self.settings_load_error.is_some() && MessageBoxW(
                self.hwnd,
                wide("The saved settings file could not be read. Replace it with these values? Choose No to leave it untouched.").as_ptr(),
                wide("Replace unreadable settings?").as_ptr(),
                MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
            ) != IDYES {
                self.set(SETTINGS_STATUS, "Settings not saved. The existing settings file is untouched.");
                return;
            }
            if let Err(error) = settings.save() {
                self.set(SETTINGS_STATUS, &format!("Settings not saved: {error:#}"));
                return;
            }
            self.settings = settings;
            self.settings_load_error = None;
            self.apply_settings();
            self.set(SETTINGS_STATUS, "Settings saved. Packing defaults are updated; startup screen changes apply next time.");
        }
    }

    fn raw_path(&self, id: i32) -> PathBuf {
        unsafe {
            let hwnd = self.controls[&id];
            let mut buffer = vec![0u16; GetWindowTextLengthW(hwnd) as usize + 1];
            let length = GetWindowTextW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32);
            buffer.truncate(length as usize);
            PathBuf::from(OsString::from_wide(&buffer))
        }
    }

    fn text(&self, id: i32) -> String {
        unsafe {
            let hwnd = self.controls[&id];
            let length = GetWindowTextLengthW(hwnd);
            let mut buffer = vec![0u16; length as usize + 1];
            let count = GetWindowTextW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32);
            String::from_utf16_lossy(&buffer[..count as usize])
        }
    }

    fn set(&self, id: i32, text: &str) {
        unsafe {
            SetWindowTextW(self.controls[&id], wide(text).as_ptr());
        }
    }

    fn set_path(&self, id: i32, path: &std::path::Path) {
        let text: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        unsafe {
            SetWindowTextW(self.controls[&id], text.as_ptr());
        }
    }

    fn path(&self, id: i32) -> Result<PathBuf> {
        // Use UTF-16 directly so Windows paths never round-trip through lossy UTF-8.
        let path = self.raw_path(id);
        ensure!(
            !path.as_os_str().is_empty(),
            "Choose the required file or folder first."
        );
        core::expand_path(&path)
    }

    unsafe fn navigate(&mut self, page: i32) {
        unsafe {
            if self.page == page {
                return;
            }
            let is_workspace = matches!(page, TAB_PACK | TAB_RESTORE);
            self.page = page;
            if is_workspace && self.restoring != (page == TAB_RESTORE) {
                self.mode(page == TAB_RESTORE);
            }
            for id in [TAB_HOME, TAB_PACK, TAB_RESTORE, TAB_GUIDE, TAB_SETTINGS] {
                InvalidateRect(self.controls[&id], null(), 0);
            }
            self.layout();
            let selected = section_index(page);
            for (index, &container) in self.pages.iter().enumerate() {
                SetWindowPos(
                    container,
                    null_mut(),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE
                        | SWP_NOSIZE
                        | SWP_NOZORDER
                        | SWP_NOACTIVATE
                        | SWP_NOREDRAW
                        | if index == selected {
                            SWP_SHOWWINDOW
                        } else {
                            SWP_HIDEWINDOW
                        },
                );
            }
            RedrawWindow(
                self.pages[selected],
                null(),
                null_mut(),
                RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN,
            );
            SetFocus(
                self.controls[&match page {
                    TAB_HOME => START_PACK,
                    TAB_GUIDE => GUIDE_TEXT,
                    TAB_SETTINGS => SETTINGS_MOTION,
                    TAB_RESTORE => PARTS,
                    _ => PROJECT,
                }],
            );
        }
    }

    unsafe fn mode(&mut self, restoring: bool) {
        unsafe {
            if self.restoring {
                self.zip_destination = self.raw_path(OUTPUT);
            } else {
                self.pack_destination = self.raw_path(OUTPUT);
            }
            self.restoring = restoring;
            SendMessageW(
                self.controls[&TAB_PACK],
                BM_SETCHECK,
                (!restoring) as WPARAM,
                0,
            );
            SendMessageW(
                self.controls[&TAB_RESTORE],
                BM_SETCHECK,
                restoring as WPARAM,
                0,
            );
            for id in [
                PROJECT,
                PROJECT_BROWSE,
                OUTPUT_NAME,
                OUTPUT_NAME_LABEL,
                SIZE_LABEL,
                PART_SIZE,
                COMP_LABEL,
                COMPRESSION,
                EXCLUDE_LABEL,
                EXCLUDES,
                PREVIEW,
                PACK,
            ] {
                ShowWindow(
                    self.controls[&id],
                    if restoring { SW_HIDE } else { SW_SHOW },
                );
            }
            for id in [PARTS, PARTS_BROWSE, VERIFY, JOIN] {
                ShowWindow(
                    self.controls[&id],
                    if restoring { SW_SHOW } else { SW_HIDE },
                );
            }
            self.set(
                SOURCE_LABEL,
                if restoring {
                    "Archive manifest (manifest.json)"
                } else {
                    "Project folder"
                },
            );
            self.set(
                OUTPUT_LABEL,
                if restoring {
                    "New ZIP path · used only for Rebuild ZIP"
                } else {
                    "Save parts inside this parent folder"
                },
            );
            self.set(FOOTNOTE, if restoring { "All parts must stay next to manifest.json. Rebuild verifies first; it does not extract files." } else { "Git ignore rules are used when available. Review files before sharing." });
            self.files.clear();
            self.refresh_files();
            self.set(
                SUMMARY,
                if restoring {
                    "Choose a manifest to verify or rebuild its ZIP."
                } else {
                    "Choose a project, then preview its files."
                },
            );
            // Each workflow keeps its own destination, not a folder reused as a ZIP path.
            self.set_path(
                OUTPUT,
                if restoring {
                    &self.zip_destination
                } else {
                    &self.pack_destination
                },
            );
            InvalidateRect(self.controls[&TAB_PACK], null(), 0);
            InvalidateRect(self.controls[&TAB_RESTORE], null(), 0);
            self.layout();
        }
    }

    unsafe fn toggle_fullscreen(&mut self) {
        unsafe {
            self.fullscreen.toggle(self.hwnd);
            self.layout();
        }
    }

    unsafe fn layout(&self) {
        unsafe {
            if !self.controls.contains_key(&FOOTNOTE) {
                return;
            }
            let mut area: RECT = zeroed();
            GetClientRect(self.hwnd, &mut area);
            // Keep the existing desktop canvas, but never force its dimensions on
            // the monitor. Native window scrollbars expose it on small/high-DPI
            // clients, including the header and navigation rather than clipped tabs.
            let style = GetWindowLongPtrW(self.hwnd, GWL_STYLE) as DWORD;
            let bar_width = GetSystemMetrics(SM_CXVSCROLL);
            let bar_height = GetSystemMetrics(SM_CYHSCROLL);
            let available_width = area.right
                + if style & WS_VSCROLL != 0 {
                    bar_width
                } else {
                    0
                };
            let available_height = area.bottom
                + if style & WS_HSCROLL != 0 {
                    bar_height
                } else {
                    0
                };
            let min_width = (CONTENT_WIDTH as f32 * self.scale).ceil() as i32;
            let min_height = (CONTENT_HEIGHT as f32 * self.scale).ceil() as i32;
            let mut horizontal = available_width < min_width;
            let mut vertical = available_height < min_height;
            for _ in 0..2 {
                horizontal |= available_width - (if vertical { bar_width } else { 0 }) < min_width;
                vertical |=
                    available_height - (if horizontal { bar_height } else { 0 }) < min_height;
            }
            ShowScrollBar(self.hwnd, SB_HORZ as i32, horizontal as BOOL);
            ShowScrollBar(self.hwnd, SB_VERT as i32, vertical as BOOL);
            GetClientRect(self.hwnd, &mut area);
            let canvas_width = area.right.max(min_width);
            let canvas_height = area.bottom.max(min_height);
            let width = (canvas_width as f32 / self.scale) as i32;
            let height = (canvas_height as f32 / self.scale) as i32;
            for (bar, extent, visible) in [
                (SB_HORZ as i32, canvas_width, area.right),
                (SB_VERT as i32, canvas_height, area.bottom),
            ] {
                let mut info: SCROLLINFO = zeroed();
                info.cbSize = size_of::<SCROLLINFO>() as UINT;
                info.fMask = SIF_RANGE | SIF_PAGE;
                info.nMax = extent - 1;
                info.nPage = visible.max(0) as UINT;
                SetScrollInfo(self.hwnd, bar, &mut info, 1);
            }
            let scroll_x = GetScrollPos(self.hwnd, SB_HORZ as i32);
            let scroll_y = GetScrollPos(self.hwnd, SB_VERT as i32);
            let key = (
                canvas_width,
                canvas_height,
                scroll_x,
                scroll_y,
                self.restoring,
            );
            let previous = self.layout_key.replace(key);
            if previous == key {
                return;
            }
            let same_canvas = previous.0 == canvas_width && previous.1 == canvas_height;
            let only_actions = same_canvas && previous.2 == scroll_x && previous.3 == scroll_y;
            let only_scroll = same_canvas && previous.4 == self.restoring && !only_actions;
            for &container in &self.pages {
                SetWindowPos(
                    container,
                    null_mut(),
                    -scroll_x,
                    content_top(self.scale) - scroll_y,
                    canvas_width,
                    (canvas_height - content_top(self.scale)).max(0),
                    SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOREDRAW,
                );
            }
            let gap = 24;
            let left = (width - gap * 3) / 2;
            let right = width - left - gap * 3;
            let x = left + gap * 2;
            let place = |id, px, py, w, h| {
                if (only_actions && !matches!(id, PREVIEW | PACK | VERIFY | JOIN | CANCEL | OPEN))
                    || (only_scroll && page_index(id).is_some())
                {
                    return;
                }
                if let Some(&control) = self.controls.get(&id) {
                    let in_page = page_index(id).is_some();
                    let x = (px as f32 * self.scale) as i32 - if in_page { 0 } else { scroll_x };
                    let y = (py as f32 * self.scale) as i32
                        - if in_page {
                            content_top(self.scale)
                        } else {
                            scroll_y
                        };
                    let mut origin = POINT { x: 0, y: 0 };
                    ClientToScreen(GetParent(control), &mut origin);
                    let width = (w as f32 * self.scale) as i32;
                    let height = (h as f32 * self.scale) as i32;
                    let mut current: RECT = zeroed();
                    GetWindowRect(control, &mut current);
                    let moved = current.left != origin.x + x || current.top != origin.y + y;
                    let sized = current.right - current.left != width
                        || current.bottom - current.top != height;
                    if moved || sized {
                        SetWindowPos(
                            control,
                            null_mut(),
                            x,
                            y,
                            width,
                            height,
                            SWP_NOREDRAW
                                | SWP_NOZORDER
                                | SWP_NOACTIVATE
                                | if moved { 0 } else { SWP_NOMOVE }
                                | if sized { 0 } else { SWP_NOSIZE },
                        );
                    }
                }
            };
            place(200, gap, 18, 400, 38);
            place(201, gap, 60, width - 240, 24);
            place(TAB_SETTINGS, width - 170, 26, 146, 36);
            let nav_x = (width - 600) / 2;
            place(TAB_HOME, nav_x, 99, 110, 36);
            place(TAB_PACK, nav_x + 110, 99, 180, 36);
            place(TAB_RESTORE, nav_x + 290, 99, 190, 36);
            place(TAB_GUIDE, nav_x + 480, 99, 120, 36);
            place(HOME_TITLE, gap, 163, width - gap * 2, 38);
            place(HOME_NOTE, gap, 207, width - gap * 2, 28);
            let art_height = (height - 500).clamp(130, 230);
            place(PACK_IMAGE, gap, 249, left, art_height);
            place(RESTORE_IMAGE, x, 249, right, art_height);
            let card_y = 249 + art_height + 16;
            place(PACK_TITLE, gap + 8, card_y, left - 16, 26);
            place(RESTORE_TITLE, x + 8, card_y, right - 16, 26);
            place(PACK_NOTE, gap + 8, card_y + 33, left - 16, 48);
            place(RESTORE_NOTE, x + 8, card_y + 33, right - 16, 48);
            place(START_PACK, gap, card_y + 88, left, 42);
            place(START_RESTORE, x, card_y + 88, right, 42);
            place(HOME_SAFETY, gap + 8, height - 79, width - gap * 2 - 16, 62);
            place(GUIDE_TITLE, gap, 163, width - gap * 2, 38);
            place(GUIDE_TEXT, gap, 221, width - gap * 2, height - 313);
            place(GUIDE_PACK, gap, height - 70, left, 42);
            place(GUIDE_RESTORE, x, height - 70, right, 42);
            let settings_width = (width - gap * 2).min(850);
            let settings_x = (width - settings_width) / 2;
            let column = (settings_width - 40) / 2;
            let second = settings_x + column + 40;
            place(SETTINGS_TITLE, settings_x, 163, column, 38);
            place(SETTINGS_INTRO, settings_x, 209, column, 44);
            place(SETTINGS_GENERAL, settings_x, 257, column, 26);
            place(SETTINGS_ARCHIVE, second, 257, column, 26);
            let label_width = 146;
            for (label, input, hint, cx, cy) in [
                (
                    SETTINGS_THEME_LABEL,
                    SETTINGS_THEME,
                    SETTINGS_THEME_HINT,
                    second,
                    163,
                ),
                (
                    SETTINGS_MOTION_LABEL,
                    SETTINGS_MOTION,
                    SETTINGS_MOTION_HINT,
                    settings_x,
                    298,
                ),
                (
                    SETTINGS_SPLASH_LABEL,
                    SETTINGS_SPLASH,
                    SETTINGS_SPLASH_HINT,
                    settings_x,
                    369,
                ),
                (
                    SETTINGS_PART_LABEL,
                    SETTINGS_PART,
                    SETTINGS_PART_HINT,
                    second,
                    298,
                ),
                (
                    SETTINGS_COMPRESSION_LABEL,
                    SETTINGS_COMPRESSION,
                    SETTINGS_COMPRESSION_HINT,
                    second,
                    369,
                ),
            ] {
                place(label, cx, cy + 4, label_width - 8, 25);
                place(
                    input,
                    cx + label_width,
                    cy,
                    column - label_width,
                    if input == SETTINGS_PART { 30 } else { 180 },
                );
                place(hint, cx, cy + 36, column, 28);
            }
            place(SETTINGS_OUTPUT, settings_x, 446, column, 26);
            place(SETTINGS_EXCLUSIONS, second, 446, column, 26);
            place(SETTINGS_FOLDER_LABEL, settings_x, 483, column, 23);
            place(SETTINGS_FOLDER, settings_x, 511, column - 98, 30);
            place(SETTINGS_BROWSE, settings_x + column - 90, 511, 90, 30);
            place(SETTINGS_FOLDER_HINT, settings_x, 550, column, 44);
            place(SETTINGS_EXCLUDES, second, 483, column, 58);
            place(SETTINGS_EXCLUDES_HINT, second, 550, column, 44);
            place(SETTINGS_SAVE, settings_x, 606, 158, 38);
            place(SETTINGS_RESET, settings_x + 170, 606, 146, 38);
            place(
                SETTINGS_SAVE_HINT,
                settings_x + 336,
                606,
                settings_width - 336,
                44,
            );
            place(
                SETTINGS_STATUS,
                settings_x,
                657,
                settings_width,
                (height - 666).max(38),
            );
            place(SOURCE_LABEL, gap, 158, left, 22);
            place(PROJECT, gap, 184, left - 114, 30);
            place(PROJECT_BROWSE, gap + left - 108, 184, 108, 30);
            place(PARTS, gap, 184, left - 114, 30);
            place(PARTS_BROWSE, gap + left - 108, 184, 108, 30);
            place(OUTPUT_LABEL, gap, 230, left, 22);
            place(OUTPUT, gap, 256, left - 114, 30);
            place(OUTPUT_BROWSE, gap + left - 108, 256, 108, 30);
            place(OUTPUT_NAME_LABEL, gap, 302, left, 22);
            place(OUTPUT_NAME, gap, 328, left, 30);
            place(SIZE_LABEL, gap, 376, 132, 22);
            place(COMP_LABEL, gap + 145, 376, left - 145, 22);
            place(PART_SIZE, gap, 402, 132, 30);
            place(COMPRESSION, gap + 145, 402, left - 145, 180);
            place(EXCLUDE_LABEL, gap, 451, left, 24);
            place(EXCLUDES, gap, 479, left, (height - 628).max(62));
            let buttons_y = if self.restoring { 313 } else { height - 125 };
            let action_width = (left - 10) / 2;
            place(PREVIEW, gap, buttons_y, action_width, 38);
            place(PACK, gap + action_width + 10, buttons_y, action_width, 38);
            place(VERIFY, gap, buttons_y, action_width, 38);
            place(JOIN, gap + action_width + 10, buttons_y, action_width, 38);
            place(CANCEL, gap, buttons_y + 48, action_width, 32);
            place(
                OPEN,
                gap + action_width + 10,
                buttons_y + 48,
                action_width,
                32,
            );
            place(FOOTNOTE, gap, height - 32, width - gap * 2, 24);
            place(FILTER_LABEL, x, 158, 180, 24);
            place(FILTER, x + 185, 151, (right - 185).max(80), 30);
            place(FILES, x, 194, right, height - 413);
            place(SUMMARY, x, height - 207, right, 25);
            place(STATUS, x, height - 172, right - 90, 24);
            place(PROGRESS, x + right - 85, height - 165, 85, 6);
            place(LOG, x, height - 139, right, 91);
            if only_actions {
                area.top = (content_top(self.scale) - scroll_y).max(0);
            }
            RedrawWindow(
                self.hwnd,
                &area,
                null_mut(),
                RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN,
            );
        }
    }

    unsafe fn scroll_to(&self, bar: i32, position: i32) {
        unsafe {
            let previous = GetScrollPos(self.hwnd, bar);
            let mut info: SCROLLINFO = zeroed();
            info.cbSize = size_of::<SCROLLINFO>() as UINT;
            info.fMask = SIF_POS;
            info.nPos = position;
            SetScrollInfo(self.hwnd, bar, &mut info, 1);
            if GetScrollPos(self.hwnd, bar) != previous {
                let state = GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) as *mut WindowState;
                if !state.is_null() {
                    settle_composition(state, self.hwnd);
                }
                self.layout();
            }
        }
    }

    unsafe fn scroll(&self, bar: i32, action: UINT) {
        unsafe {
            let mut info: SCROLLINFO = zeroed();
            info.cbSize = size_of::<SCROLLINFO>() as UINT;
            info.fMask = SIF_ALL;
            GetScrollInfo(self.hwnd, bar, &mut info);
            let line = (24.0 * self.scale) as i32;
            let position = match action {
                value if value == SB_LINEUP as UINT => info.nPos - line,
                value if value == SB_LINEDOWN as UINT => info.nPos + line,
                value if value == SB_PAGEUP as UINT => info.nPos - info.nPage as i32,
                value if value == SB_PAGEDOWN as UINT => info.nPos + info.nPage as i32,
                value if value == SB_THUMBPOSITION as UINT || value == SB_THUMBTRACK as UINT => {
                    info.nTrackPos
                }
                value if value == SB_TOP as UINT => info.nMin,
                value if value == SB_BOTTOM as UINT => info.nMax,
                _ => return,
            };
            self.scroll_to(bar, position);
        }
    }

    unsafe fn wheel(&mut self, horizontal: bool, delta: i32) {
        unsafe {
            let index = horizontal as usize;
            self.wheel_remainder[index] += delta;
            let steps = self.wheel_remainder[index] / WHEEL_DELTA as i32;
            self.wheel_remainder[index] %= WHEEL_DELTA as i32;
            if steps == 0 {
                return;
            }
            let mut lines: UINT = 3;
            SystemParametersInfoW(
                if horizontal {
                    SPI_GETWHEELSCROLLCHARS
                } else {
                    SPI_GETWHEELSCROLLLINES
                },
                0,
                &mut lines as *mut UINT as *mut _,
                0,
            );
            let bar = if horizontal {
                SB_HORZ as i32
            } else {
                SB_VERT as i32
            };
            let distance = if lines == WHEEL_PAGESCROLL {
                let mut info: SCROLLINFO = zeroed();
                info.cbSize = size_of::<SCROLLINFO>() as UINT;
                info.fMask = SIF_PAGE;
                GetScrollInfo(self.hwnd, bar, &mut info);
                info.nPage as i32
            } else {
                (24.0 * self.scale) as i32 * lines as i32
            };
            self.scroll_to(bar, GetScrollPos(self.hwnd, bar) - steps * distance);
        }
    }

    unsafe fn reveal_focus(&self) {
        unsafe {
            let focus = GetFocus();
            if focus.is_null() || IsChild(self.hwnd, focus) == 0 || IsWindowVisible(focus) == 0 {
                return;
            }
            let mut rect: RECT = zeroed();
            let mut client: RECT = zeroed();
            GetWindowRect(focus, &mut rect);
            MapWindowPoints(
                null_mut(),
                self.hwnd,
                &mut rect as *mut RECT as *mut POINT,
                2,
            );
            GetClientRect(self.hwnd, &mut client);
            let margin = (8.0 * self.scale) as i32;
            for (bar, start, end, extent) in [
                (SB_HORZ as i32, rect.left, rect.right, client.right),
                (SB_VERT as i32, rect.top, rect.bottom, client.bottom),
            ] {
                let delta = if start < margin {
                    start - margin
                } else if end > extent - margin {
                    (end - extent + margin).min((start - margin).max(0))
                } else {
                    0
                };
                if delta != 0 {
                    self.scroll_to(bar, GetScrollPos(self.hwnd, bar) + delta);
                }
            }
        }
    }

    fn invalidate_selection(&mut self) {
        self.files.clear();
        self.refresh_files();
        self.set(SUMMARY, "Selection changed. Preview files before packing.");
        self.reveal = None;
        unsafe {
            EnableWindow(self.controls[&OPEN], 0);
        }
    }

    fn refresh_files(&self) {
        unsafe {
            let list = self.controls[&FILES];
            let query = self.text(FILTER).to_lowercase();
            SendMessageW(list, WM_SETREDRAW, 0, 0);
            SendMessageW(list, LB_RESETCONTENT, 0, 0);
            let mut longest = 0;
            let mut visible = 0;
            for file in &self.files {
                if query.is_empty() || file.to_lowercase().contains(&query) {
                    SendMessageW(list, LB_ADDSTRING, 0, wide(file).as_ptr() as LPARAM);
                    longest = longest.max(file.chars().count());
                    visible += 1;
                }
            }
            SendMessageW(
                list,
                LB_SETHORIZONTALEXTENT,
                (longest as f32 * 9.0 * self.scale) as WPARAM,
                0,
            );
            SendMessageW(list, WM_SETREDRAW, 1, 0);
            InvalidateRect(list, null(), 1);
            self.set(
                FILTER_LABEL,
                &format!("Files / parts · {visible}/{}", self.files.len()),
            );
        }
    }

    fn request(&self, operation: i32) -> Result<Request> {
        let packing = operation == PREVIEW || operation == PACK;
        let project = if packing {
            self.path(PROJECT)?
        } else {
            PathBuf::new()
        };
        let manifest = if packing {
            PathBuf::new()
        } else {
            self.path(PARTS)?
        };
        let output = if operation == PACK {
            let parent = self.path(OUTPUT)?;
            let name = self.path(OUTPUT_NAME)?;
            ensure!(
                name.components().count() == 1
                    && matches!(
                        name.components().next(),
                        Some(std::path::Component::Normal(_))
                    ),
                "Enter one new folder name, not a path."
            );
            parent.join(name)
        } else if operation == JOIN {
            self.path(OUTPUT)?
        } else {
            PathBuf::new()
        };
        let part_mib = if operation == PACK {
            let size: u64 = self
                .text(PART_SIZE)
                .trim()
                .parse()
                .context("Part size must be a positive whole number in MiB.")?;
            ensure!(
                size > 0 && size.checked_mul(MIB).is_some(),
                "Part size is out of range."
            );
            size
        } else {
            49
        };
        let index = unsafe { SendMessageW(self.controls[&COMPRESSION], CB_GETCURSEL, 0, 0) };
        let compression = [0, 1, 6, 9].get(index as usize).copied().unwrap_or(6);
        let excludes = self
            .text(EXCLUDES)
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(String::from)
            .collect();
        Ok(Request {
            operation,
            project,
            output,
            manifest,
            part_mib,
            compression,
            excludes,
        })
    }

    unsafe fn busy(&mut self, busy: bool) {
        unsafe {
            for id in [
                PROJECT,
                PARTS,
                PROJECT_BROWSE,
                PARTS_BROWSE,
                OUTPUT,
                OUTPUT_BROWSE,
                OUTPUT_NAME,
                EXCLUDES,
                PART_SIZE,
                COMPRESSION,
                PREVIEW,
                PACK,
                VERIFY,
                JOIN,
                TAB_PACK,
                TAB_RESTORE,
                TAB_HOME,
                TAB_GUIDE,
                TAB_SETTINGS,
                SETTINGS_SAVE,
                SETTINGS_RESET,
                SETTINGS_BROWSE,
            ] {
                EnableWindow(self.controls[&id], (!busy) as BOOL);
            }
            EnableWindow(self.controls[&CANCEL], busy as BOOL);
            EnableWindow(
                self.controls[&OPEN],
                (!busy && self.reveal.is_some()) as BOOL,
            );
            self.activity.running = busy;
            self.activity.started = Instant::now();
            self.activity.settling = if busy { None } else { Some(Instant::now()) };
            ShowWindow(
                self.controls[&PROGRESS],
                if matches!(self.page, TAB_PACK | TAB_RESTORE) {
                    SW_SHOW
                } else {
                    SW_HIDE
                },
            );
            if self.activity.motion {
                SetTimer(self.hwnd, 2, 16, None);
            }
            InvalidateRect(self.controls[&PROGRESS], null(), 0);
        }
    }

    unsafe fn start(&mut self, operation: i32) {
        unsafe {
            if self.receiver.is_some() {
                return;
            }
            let request = match self.request(operation) {
                Ok(request) => request,
                Err(error) => {
                    self.set(STATUS, "Check the input");
                    self.set(LOG, &format!("{error:#}"));
                    return;
                }
            };
            core::reset_cancelled();
            let (sender, receiver) = mpsc::channel();
            // A single worker owns the core cancellation flag and all archive output.
            match std::thread::Builder::new()
                .name("archive-worker".into())
                .spawn(move || {
                    let _ = sender.send(perform(request));
                }) {
                Ok(_) => {
                    self.receiver = Some(receiver);
                    self.files.clear();
                    self.refresh_files();
                    self.reveal = None;
                    self.set(SUMMARY, "Working…");
                    self.set(
                        LOG,
                        "The source stays unchanged. You can cancel this operation.",
                    );
                    self.set(
                        STATUS,
                        match operation {
                            PREVIEW => "Scanning project…",
                            PACK => "Compressing and splitting…",
                            VERIFY => "Checking checksums…",
                            _ => "Verifying and rebuilding ZIP…",
                        },
                    );
                    self.busy(true);
                    SetFocus(self.controls[&CANCEL]);
                }
                Err(error) => self.set(LOG, &format!("Could not start the operation: {error}")),
            }
        }
    }

    unsafe fn poll(&mut self) {
        unsafe {
            let result = match &self.receiver {
                None => return,
                Some(receiver) => match receiver.try_recv() {
                    Ok(result) => result,
                    Err(TryRecvError::Empty) => return,
                    Err(TryRecvError::Disconnected) => {
                        Err(anyhow::anyhow!("The archive worker stopped unexpectedly."))
                    }
                },
            };
            self.receiver = None;
            match result {
                Ok(report) => {
                    self.set(SUMMARY, &report.summary);
                    self.set(LOG, &report.detail);
                    self.set(STATUS, "Complete");
                    self.files = report.files;
                    self.reveal = report.reveal;
                }
                Err(error) => {
                    let cancelled = core::is_cancelled();
                    self.set(
                        STATUS,
                        if cancelled {
                            "Cancelled"
                        } else {
                            "Operation failed"
                        },
                    );
                    self.set(
                        SUMMARY,
                        if cancelled {
                            "Cancelled. No completed output was reported."
                        } else {
                            "Nothing completed. Check the details below."
                        },
                    );
                    self.set(
                        LOG,
                        &format!(
                            "{error:#}\r\nExisting files and project sources were not overwritten."
                        ),
                    );
                }
            }
            self.refresh_files();
            self.busy(false);
            SetFocus(self.controls[&if self.restoring { VERIFY } else { PREVIEW }]);
            if self.close_pending {
                DestroyWindow(self.hwnd);
            }
        }
    }

    unsafe fn command(&mut self, id: i32, notification: u16) {
        unsafe {
            let id = if id == IDCANCEL && self.receiver.is_some() {
                CANCEL
            } else {
                id
            };
            if matches!(id, PROJECT | EXCLUDES) && notification == EN_CHANGE {
                self.invalidate_selection();
                return;
            }
            if id == FILTER && notification == EN_CHANGE {
                self.refresh_files();
                return;
            }
            if id == SETTINGS_THEME && notification == CBN_SELCHANGE {
                self.update_theme();
                return;
            }
            if notification != BN_CLICKED {
                return;
            }
            if self.receiver.is_some() && id != CANCEL {
                return;
            }
            let browsing = matches!(
                id,
                PROJECT_BROWSE | PARTS_BROWSE | OUTPUT_BROWSE | SETTINGS_BROWSE
            );
            if browsing {
                EnableWindow(self.controls[&id], 0);
            }
            match id {
                TAB_HOME | TAB_PACK | TAB_RESTORE | TAB_GUIDE | TAB_SETTINGS => self.navigate(id),
                SETTINGS_BROWSE => {
                    if let Some(path) = pick_folder(
                        self.hwnd,
                        "Choose the default parent folder for archive parts",
                    ) {
                        self.set_path(SETTINGS_FOLDER, &path);
                    }
                }
                SETTINGS_SAVE => self.save_settings(),
                SETTINGS_RESET => {
                    self.fill_settings(&Settings::default());
                    self.set(
                        SETTINGS_STATUS,
                        "Default values are ready. Choose Save settings to apply them.",
                    );
                }
                START_PACK | GUIDE_PACK => self.navigate(TAB_PACK),
                START_RESTORE | GUIDE_RESTORE => self.navigate(TAB_RESTORE),
                PROJECT_BROWSE => {
                    if let Some(path) = pick_folder(self.hwnd, "Choose the project folder") {
                        self.set_path(PROJECT, &path);
                        // SetWindowText sends EN_CHANGE synchronously while App is
                        // borrowed, so that nested notification is intentionally ignored.
                        self.invalidate_selection();
                        if let Some(name) = path.file_name() {
                            self.set(OUTPUT_NAME, &format!("{}-parts", name.to_string_lossy()));
                        }
                    }
                }
                PARTS_BROWSE => {
                    if let Some(path) = pick_file(self.hwnd, false) {
                        self.set_path(PARTS, &path);
                        self.set_path(OUTPUT, &path.with_file_name("rebuilt.zip"));
                    }
                }
                OUTPUT_BROWSE => {
                    if self.restoring {
                        if let Some(path) = pick_file(self.hwnd, true) {
                            self.set_path(OUTPUT, &path);
                        }
                    } else if let Some(path) =
                        pick_folder(self.hwnd, "Choose a parent folder outside the project")
                    {
                        self.set_path(OUTPUT, &path);
                    }
                }
                PREVIEW | PACK | VERIFY | JOIN => self.start(id),
                CANCEL => {
                    core::cancel();
                    self.set(STATUS, "Cancelling… cleaning up incomplete output");
                    EnableWindow(self.controls[&CANCEL], 0);
                }
                OPEN => {
                    if let Some(path) = &self.reveal {
                        let path: Vec<u16> =
                            path.as_os_str().encode_wide().chain(Some(0)).collect();
                        if ShellExecuteW(
                            self.hwnd,
                            wide("open").as_ptr(),
                            path.as_ptr(),
                            null(),
                            null(),
                            SW_SHOWNORMAL,
                        ) as isize
                            <= 32
                        {
                            self.set(LOG, "Could not open the output folder. Copy its path from the result details.");
                        }
                    }
                }
                _ => {}
            }
            if browsing {
                EnableWindow(self.controls[&id], 1);
            }
        }
    }
}

unsafe fn pick_folder(owner: HWND, title: &str) -> Option<PathBuf> {
    unsafe {
        let title = wide(title);
        let mut display = vec![0u16; 32768];
        let mut info: BrowseInfo = zeroed();
        info.owner = owner;
        info.display = display.as_mut_ptr();
        info.title = title.as_ptr();
        info.flags = 0x0001 | 0x0040 | 0x0010; // Filesystem folders, resizable dialog, editable path.
        let item = SHBrowseForFolderW(&mut info);
        if item.is_null() {
            return None;
        }
        let success =
            SHGetPathFromIDListEx(item as _, display.as_mut_ptr(), display.len() as DWORD, 0);
        CoTaskMemFree(item as *mut _);
        if success == 0 {
            return None;
        }
        let length = display
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(display.len());
        Some(PathBuf::from(OsString::from_wide(&display[..length])))
    }
}

unsafe fn pick_file(owner: HWND, save: bool) -> Option<PathBuf> {
    unsafe {
        let mut buffer = vec![0u16; 32768];
        if save {
            let initial = wide("rebuilt.zip");
            buffer[..initial.len()].copy_from_slice(&initial);
        }
        let filter = wide(if save {
            "ZIP archive (*.zip)\0*.zip\0\0"
        } else {
            "Archive manifest (manifest.json)\0*.json\0\0"
        });
        let title = wide(if save {
            "Choose a new ZIP path"
        } else {
            "Open manifest.json"
        });
        let extension = wide(if save { "zip" } else { "json" });
        let mut dialog: OPENFILENAMEW = zeroed();
        dialog.lStructSize = size_of::<OPENFILENAMEW>() as DWORD;
        dialog.hwndOwner = owner;
        dialog.lpstrFilter = filter.as_ptr();
        dialog.lpstrFile = buffer.as_mut_ptr();
        dialog.nMaxFile = buffer.len() as DWORD;
        dialog.lpstrTitle = title.as_ptr();
        dialog.lpstrDefExt = extension.as_ptr();
        dialog.Flags = OFN_EXPLORER
            | OFN_NOCHANGEDIR
            | OFN_PATHMUSTEXIST
            | if save { 0 } else { OFN_FILEMUSTEXIST };
        let success = if save {
            GetSaveFileNameW(&mut dialog)
        } else {
            GetOpenFileNameW(&mut dialog)
        };
        if success == 0 {
            return None;
        }
        let length = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
        Some(PathBuf::from(OsString::from_wide(&buffer[..length])))
    }
}

fn section_index(page: i32) -> usize {
    match page {
        TAB_HOME => 0,
        TAB_GUIDE => 2,
        TAB_SETTINGS => 3,
        _ => 1,
    }
}

fn page_index(id: i32) -> Option<usize> {
    match id {
        HOME_TITLE..=HOME_SAFETY => Some(0),
        GUIDE_TITLE..=GUIDE_RESTORE => Some(2),
        SETTINGS_TITLE..=SETTINGS_THEME_HINT => Some(3),
        PROJECT..=FILTER_LABEL if !matches!(id, TAB_PACK | TAB_RESTORE) => Some(1),
        _ => None,
    }
}

unsafe extern "system" fn viewport_control_proc(
    hwnd: HWND,
    message: UINT,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    owner: usize,
) -> LRESULT {
    unsafe {
        if message == WM_GETDLGCODE && wp == VK_TAB as usize {
            // Multiline edits otherwise consume Tab before IsDialogMessage can
            // move focus. Keep text editing keys, but reserve Tab for navigation.
            return DefSubclassProc(hwnd, message, wp, lp)
                & !((DLGC_WANTTAB | DLGC_WANTALLKEYS) as LRESULT);
        }
        if matches!(message, WM_MOUSEWHEEL | WM_MOUSEHWHEEL) {
            let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as DWORD;
            let mut class = [0u16; 16];
            GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
            // Preserve native scrolling in lists, multiline edits and combos.
            if style & (WS_VSCROLL | WS_HSCROLL) == 0
                && !class.starts_with(&['C' as u16, 'o' as u16, 'm' as u16])
            {
                return SendMessageW(owner as HWND, message, wp, lp);
            }
        }
        let result = DefSubclassProc(hwnd, message, wp, lp);
        if message == WM_SETFOCUS {
            // Navigation and worker completion can change focus while App is
            // borrowed. Defer visibility until the outer native action completes.
            PostMessageW(owner as HWND, FOCUS_CHANGED, 0, 0);
        } else if message == WM_NCDESTROY {
            RemoveWindowSubclass(hwnd, Some(viewport_control_proc), VIEWPORT_SUBCLASS);
        }
        result
    }
}

unsafe extern "system" fn page_proc(hwnd: HWND, message: UINT, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let owner = GetParent(hwnd);
        match message {
            WM_COMMAND | WM_DRAWITEM | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX | WM_CTLCOLORSTATIC => {
                SendMessageW(owner, message, wp, lp)
            }
            WM_SIZE => {
                // Moving a layered container with SWP_NOREDRAW does not refresh
                // its descendants or newly exposed background automatically.
                // Do not synchronously paint here: App may still be in layout.
                RedrawWindow(
                    hwnd,
                    null(),
                    null_mut(),
                    RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN,
                );
                0
            }
            WM_ERASEBKGND => {
                let state = GetWindowLongPtrW(owner, GWLP_USERDATA) as *mut WindowState;
                if !state.is_null() {
                    let mut rect: RECT = zeroed();
                    GetClientRect(hwnd, &mut rect);
                    FillRect(wp as HDC, &rect, (*state).brush);
                    return 1;
                }
                DefWindowProcW(hwnd, message, wp, lp)
            }
            _ => DefWindowProcW(hwnd, message, wp, lp),
        }
    }
}

unsafe fn settle_composition(state: *mut WindowState, hwnd: HWND) {
    unsafe {
        KillTimer(hwnd, 3);
        if let Some(composer) = (*state).composer.borrow_mut().as_mut() {
            composer.cancel();
        }
    }
}

fn content_top(scale: f32) -> i32 {
    (145.0 * scale) as i32
}

/// Flush pending invalidations only after App's mutable borrow has ended:
/// owner-drawn native controls synchronously borrow App from WM_DRAWITEM.
unsafe fn flush_paint(hwnd: HWND) {
    unsafe {
        let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut WindowState;
        if state.is_null() {
            return;
        }
        // WM_SIZE can run inside Fullscreen::toggle while App is mutably borrowed.
        // Layout, layered-surface refresh, and synchronous owner drawing belong here,
        // after the outer action releases that borrow.
        let Ok(app) = (*state).app.try_borrow() else {
            return;
        };
        let resized = (*state).resize_pending.replace(false);
        if resized {
            app.layout();
        }
        let pages = app.pages;
        let selected = section_index(app.page);
        let ready = app.controls.contains_key(&FOOTNOTE);
        drop(app);
        if !ready {
            (*state).resize_pending.set(true);
            return;
        }
        if resized {
            if let Some(composer) = (*state).composer.borrow_mut().as_mut() {
                composer.cancel();
            }
            // A resized layered child can retain an old-size redirected bitmap even
            // when descendants are invalidated. Renew its native backing surface.
            for &page in &pages {
                let style = GetWindowLongPtrW(page, GWL_EXSTYLE);
                SetWindowLongPtrW(page, GWL_EXSTYLE, style & !(WS_EX_LAYERED as isize));
                SetWindowLongPtrW(page, GWL_EXSTYLE, style);
                SetLayeredWindowAttributes(page, 0, 255, LWA_ALPHA);
            }
            if let Some(composer) = (*state).composer.borrow_mut().as_mut() {
                composer.refresh_surfaces();
            }
        }
        let redraw = RDW_UPDATENOW
            | RDW_ALLCHILDREN
            | if resized {
                RDW_INVALIDATE | RDW_ERASE | RDW_FRAME
            } else {
                0
            };
        RedrawWindow(hwnd, null(), null_mut(), redraw);
        // Layered children own their update regions, independent of the parent's.
        RedrawWindow(pages[selected], null(), null_mut(), redraw);
    }
}

fn navigation_target(id: i32) -> Option<i32> {
    match id {
        TAB_HOME | TAB_PACK | TAB_RESTORE | TAB_GUIDE | TAB_SETTINGS => Some(id),
        START_PACK | GUIDE_PACK => Some(TAB_PACK),
        START_RESTORE | GUIDE_RESTORE => Some(TAB_RESTORE),
        _ => None,
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: UINT,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        let pointer = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut WindowState;
        if message == WM_NCCREATE {
            let create = &*(lparam as *const CREATESTRUCTW);
            let pointer = create.lpCreateParams as *mut WindowState;
            (*pointer).app.borrow_mut().hwnd = hwnd;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, pointer as isize);
            return 1;
        }
        if pointer.is_null() {
            return DefWindowProcW(hwnd, message, wparam, lparam);
        }
        // Native dialogs and SendMessage can reenter. Never alias mutable App
        // references; nested notifications are ignored while an action owns it.
        match message {
            WM_SIZE => {
                settle_composition(pointer, hwnd);
                if wparam != SIZE_MINIMIZED as usize {
                    (*pointer).resize_pending.set(true);
                    flush_paint(hwnd);
                }
                0
            }
            WM_WINDOWPOSCHANGING => {
                let position = &*(lparam as *const WINDOWPOS);
                if position.flags & (SWP_NOMOVE | SWP_NOSIZE) != (SWP_NOMOVE | SWP_NOSIZE)
                    || position.flags & SWP_HIDEWINDOW != 0
                {
                    settle_composition(pointer, hwnd);
                }
                DefWindowProcW(hwnd, message, wparam, lparam)
            }
            WM_ENTERSIZEMOVE => {
                settle_composition(pointer, hwnd);
                DefWindowProcW(hwnd, message, wparam, lparam)
            }
            WM_SHOWWINDOW if wparam == 0 => {
                settle_composition(pointer, hwnd);
                DefWindowProcW(hwnd, message, wparam, lparam)
            }
            WM_ACTIVATE if wparam & 0xffff == WA_INACTIVE as usize => {
                settle_composition(pointer, hwnd);
                DefWindowProcW(hwnd, message, wparam, lparam)
            }
            WM_HSCROLL | WM_VSCROLL | WM_MOUSEWHEEL | WM_MOUSEHWHEEL | FOCUS_CHANGED => {
                if let Ok(mut app) = (*pointer).app.try_borrow_mut() {
                    match message {
                        FOCUS_CHANGED => app.reveal_focus(),
                        WM_HSCROLL | WM_VSCROLL => app.scroll(
                            if message == WM_HSCROLL {
                                SB_HORZ as i32
                            } else {
                                SB_VERT as i32
                            },
                            (wparam & 0xffff) as UINT,
                        ),
                        _ => {
                            let horizontal =
                                message == WM_MOUSEHWHEEL || wparam & MK_SHIFT as usize != 0;
                            let delta = ((wparam >> 16) as u16 as i16) as i32;
                            app.wheel(
                                horizontal,
                                if message == WM_MOUSEHWHEEL {
                                    -delta
                                } else {
                                    delta
                                },
                            );
                        }
                    }
                }
                flush_paint(hwnd);
                0
            }
            WM_COMMAND => {
                // Ignore text notifications generated while setting path / log fields.
                let id = (wparam & 0xffff) as i32;
                let notification = ((wparam >> 16) & 0xffff) as u16;
                if notification == BN_CLICKED
                    || (id == SETTINGS_THEME && notification == CBN_SELCHANGE)
                    || (matches!(id, FILTER | PROJECT | EXCLUDES) && notification == EN_CHANGE)
                {
                    let changing = notification == BN_CLICKED
                        && (*pointer).app.try_borrow().is_ok_and(|app| {
                            navigation_target(id).is_some_and(|page| page != app.page)
                                && app.receiver.is_none()
                        });
                    if changing {
                        settle_composition(pointer, hwnd);
                    }
                    let handled = if let Ok(mut app) = (*pointer).app.try_borrow_mut() {
                        app.command(id, notification);
                        true
                    } else {
                        false
                    };
                    if handled {
                        if !(*pointer).app.borrow().activity.motion {
                            settle_composition(pointer, hwnd);
                        }
                        flush_paint(hwnd);
                        if changing {
                            let app = (*pointer).app.borrow();
                            if let Some(composer) = (*pointer).composer.borrow_mut().as_mut() {
                                if composer.select(section_index(app.page), app.activity.motion)
                                    && SetTimer(hwnd, 3, 180, None) == 0
                                {
                                    composer.settle();
                                }
                            }
                        }
                    }
                }
                0
            }
            WM_TIMER => {
                if wparam == 3 {
                    settle_composition(pointer, hwnd);
                    flush_paint(hwnd);
                    return 0;
                }
                if let Ok(mut app) = (*pointer).app.try_borrow_mut() {
                    if wparam == 1 {
                        app.poll();
                    }
                    if wparam == 2 {
                        InvalidateRect(app.controls[&PROGRESS], null(), 0);
                        if !app.activity.running
                            && app
                                .activity
                                .settling
                                .is_none_or(|t| t.elapsed().as_millis() >= 350)
                        {
                            KillTimer(hwnd, 2);
                        }
                    }
                }
                0
            }
            WM_SETTINGCHANGE => {
                if let Ok(mut app) = (*pointer).app.try_borrow_mut() {
                    for &control in app.controls.values() {
                        SendMessageW(control, WM_SETTINGCHANGE, wparam, lparam);
                    }
                    app.activity.motion = appearance::motion_enabled();
                    if !app.activity.motion {
                        settle_composition(pointer, hwnd);
                        KillTimer(hwnd, 2);
                    } else if app.activity.running {
                        SetTimer(hwnd, 2, 16, None);
                    }
                    InvalidateRect(app.controls[&PROGRESS], null(), 0);
                }
                flush_paint(hwnd);
                0
            }
            WM_DISPLAYCHANGE => {
                settle_composition(pointer, hwnd);
                if let Ok(mut app) = (*pointer).app.try_borrow_mut() {
                    if app.fullscreen.active {
                        app.toggle_fullscreen();
                    }
                }
                (*pointer).resize_pending.set(true);
                flush_paint(hwnd);
                0
            }
            WM_DRAWITEM => {
                let item = &*(lparam as *const DRAWITEMSTRUCT);
                if let Ok(app) = (*pointer).app.try_borrow() {
                    if matches!(item.CtlID as i32, PACK_IMAGE | RESTORE_IMAGE) {
                        app.artwork
                            .borrow_mut()
                            .paint(item, item.CtlID == RESTORE_IMAGE as UINT);
                    } else if item.CtlID == PROGRESS as UINT {
                        app.activity.paint(item);
                    } else {
                        let selected = item.CtlID == app.page as UINT;
                        appearance::paint_button(
                            item,
                            app.font,
                            selected,
                            matches!(
                                item.CtlID as i32,
                                PACK | JOIN | START_PACK | GUIDE_PACK | SETTINGS_SAVE
                            ),
                        );
                    }
                }
                1
            }
            WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
                SetBkColor(wparam as HDC, appearance::surface());
                SetTextColor(wparam as HDC, appearance::ink());
                (*pointer).input_brush as LRESULT
            }
            WM_CTLCOLORSTATIC => {
                let mut class = [0u16; 16];
                GetClassNameW(lparam as HWND, class.as_mut_ptr(), class.len() as i32);
                if class.starts_with(&['E' as u16, 'd' as u16, 'i' as u16, 't' as u16, 0]) {
                    SetBkColor(wparam as HDC, appearance::surface());
                    SetTextColor(wparam as HDC, appearance::ink());
                    return (*pointer).input_brush as LRESULT;
                }
                let id = GetDlgCtrlID(lparam as HWND);
                let header = matches!(id, 200 | 201);
                SetBkMode(wparam as HDC, TRANSPARENT as i32);
                let color = if id == 200 {
                    appearance::ink()
                } else if id == 201 {
                    appearance::muted()
                } else if id == STATUS {
                    let mut label = [0u16; 32];
                    GetWindowTextW(lparam as HWND, label.as_mut_ptr(), label.len() as i32);
                    if label.starts_with(&['O' as u16, 'p' as u16])
                        || label.starts_with(&['C' as u16, 'h' as u16])
                    {
                        if appearance::dark_mode() {
                            RGB(255, 150, 135)
                        } else {
                            RGB(176, 55, 40)
                        }
                    } else {
                        appearance::ACCENT
                    }
                } else if matches!(
                    id,
                    201 | FOOTNOTE
                        | FILTER_LABEL
                        | SETTINGS_INTRO
                        | SETTINGS_THEME_HINT
                        | SETTINGS_MOTION_HINT..=SETTINGS_SAVE_HINT
                ) {
                    appearance::muted()
                } else {
                    appearance::ink()
                };
                SetTextColor(wparam as HDC, color);
                if id == LOG {
                    SetBkColor(wparam as HDC, appearance::surface());
                    (*pointer).input_brush as LRESULT
                } else if header {
                    (*pointer).header_brush as LRESULT
                } else {
                    (*pointer).brush as LRESULT
                }
            }
            WM_ERASEBKGND => {
                let mut rect = zeroed();
                GetClientRect(hwnd, &mut rect);
                FillRect(wparam as HDC, &rect, (*pointer).brush);
                rect.bottom = ((90.0 * (*pointer).scale) as i32
                    - GetScrollPos(hwnd, SB_VERT as i32))
                .clamp(0, rect.bottom);
                FillRect(wparam as HDC, &rect, (*pointer).header_brush);
                1
            }
            WM_CLOSE => {
                settle_composition(pointer, hwnd);
                let Ok(mut app) = (*pointer).app.try_borrow_mut() else {
                    return 0;
                };
                if app.receiver.is_some() {
                    if MessageBoxW(
                        hwnd,
                        wide("Cancel the current operation and close after cleanup?").as_ptr(),
                        wide("Operation in progress").as_ptr(),
                        MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
                    ) == IDYES
                    {
                        app.close_pending = true;
                        core::cancel();
                        app.set(STATUS, "Cancelling before closing…");
                    }
                } else {
                    DestroyWindow(hwnd);
                }
                0
            }
            WM_DESTROY => {
                (*pointer).composer.borrow_mut().take();
                settle_composition(pointer, hwnd);
                KillTimer(hwnd, 1);
                KillTimer(hwnd, 2);
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, message, wparam, lparam),
        }
    }
}

pub fn run() {
    unsafe {
        SetProcessDPIAware();
        let com = CoInitializeEx(null_mut(), COINIT_APARTMENTTHREADED);
        let controls = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as DWORD,
            dwICC: ICC_PROGRESS_CLASS | ICC_STANDARD_CLASSES,
        };
        InitCommonControlsEx(&controls);
        let screen = GetDC(null_mut());
        let scale = GetDeviceCaps(screen, LOGPIXELSY) as f32 / 96.0;
        ReleaseDC(null_mut(), screen);
        let font = CreateFontW(
            -(15.0 * scale) as i32,
            0,
            0,
            0,
            FW_NORMAL,
            0,
            0,
            0,
            DEFAULT_CHARSET as DWORD,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            DEFAULT_PITCH,
            wide("Segoe UI").as_ptr(),
        );
        let title_font = CreateFontW(
            -(27.0 * scale) as i32,
            0,
            0,
            0,
            FW_SEMIBOLD,
            0,
            0,
            0,
            DEFAULT_CHARSET as DWORD,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            DEFAULT_PITCH,
            wide("Segoe UI").as_ptr(),
        );
        let section_font = CreateFontW(
            -(18.0 * scale) as i32,
            0,
            0,
            0,
            FW_SEMIBOLD,
            0,
            0,
            0,
            DEFAULT_CHARSET as DWORD,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            DEFAULT_PITCH,
            wide("Segoe UI").as_ptr(),
        );
        let brush = CreateSolidBrush(appearance::page());
        let header_brush = CreateSolidBrush(appearance::header());
        let input_brush = CreateSolidBrush(appearance::surface());
        let (settings, settings_load_error) = match Settings::load() {
            Ok(settings) => (settings, None),
            Err(error) => (
                Settings::default(),
                Some(format!(
                    "Settings could not be loaded: {error:#}. Your saved file has not been changed."
                )),
            ),
        };
        appearance::set_reduced_motion(settings.reduce_motion);
        let app = App {
            hwnd: null_mut(),
            controls: HashMap::new(),
            font,
            title_font,
            section_font,
            restoring: false,
            page: TAB_PACK,
            pages: [null_mut(); 4],
            settings,
            settings_load_error,
            control_error: None,
            layout_key: Cell::new((-1, -1, -1, -1, false)),
            wheel_remainder: [0; 2],
            receiver: None,
            files: Vec::new(),
            reveal: None,
            close_pending: false,
            pack_destination: PathBuf::new(),
            zip_destination: PathBuf::new(),
            fullscreen: Fullscreen::new(),
            activity: Activity::new(),
            artwork: RefCell::new(crate::artwork::Gallery::new()),
            scale,
        };
        let mut state = Box::new(WindowState {
            app: RefCell::new(app),
            composer: RefCell::new(None),
            resize_pending: Cell::new(true),
            brush,
            header_brush,
            input_brush,
            scale,
        });
        let name = wide("ProjectSplitterDesktop");
        let instance = GetModuleHandleW(null());
        let mut class: WNDCLASSW = zeroed();
        class.lpfnWndProc = Some(window_proc);
        class.hInstance = instance;
        class.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
        let app_icon = appearance::app_icon(scale);
        let small_icon = appearance::app_icon(scale * 0.5);
        class.hIcon = app_icon;
        class.lpszClassName = name.as_ptr();
        class.hbrBackground = brush;
        RegisterClassW(&class);
        let mut work_area: RECT = zeroed();
        SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut work_area as *mut RECT as *mut _, 0);
        let initial_width =
            ((1040.0 * scale) as i32).min((work_area.right - work_area.left - 24).max(1));
        let initial_height =
            ((810.0 * scale) as i32).min((work_area.bottom - work_area.top - 24).max(1));
        let hwnd = CreateWindowExW(
            WS_EX_CONTROLPARENT,
            name.as_ptr(),
            wide("Project Splitter · Desktop").as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN | WS_HSCROLL | WS_VSCROLL,
            work_area.left + 12,
            work_area.top + 12,
            initial_width,
            initial_height,
            null_mut(),
            null_mut(),
            instance,
            &mut *state as *mut WindowState as *mut _,
        );
        if !hwnd.is_null() {
            SendMessageW(hwnd, WM_SETICON, ICON_BIG as WPARAM, app_icon as LPARAM);
            SendMessageW(hwnd, WM_SETICON, ICON_SMALL as WPARAM, small_icon as LPARAM);
            appearance::window_material(hwnd);
            let initialized = state.app.borrow_mut().initialize();
            if let Err(error) = initialized {
                MessageBoxW(
                    hwnd,
                    wide(&format!("Could not initialize the interface: {error:#}")).as_ptr(),
                    wide("Project Splitter").as_ptr(),
                    MB_OK | MB_ICONERROR,
                );
                DestroyWindow(hwnd);
            } else {
                state.app.borrow_mut().busy(false);
                *state.composer.borrow_mut() =
                    crate::composition::Composer::new(hwnd, state.app.borrow().pages);
                flush_paint(hwnd);
                if state.app.borrow().settings.show_splash {
                    crate::startup::show(hwnd, font, title_font, scale);
                } else {
                    ShowWindow(hwnd, SW_SHOW);
                    flush_paint(hwnd);
                }
            }
            let mut message = zeroed();
            while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
                if message.message == WM_KEYDOWN
                    && message.wParam == VK_F11 as usize
                    && message.lParam & (1 << 30) == 0
                {
                    KillTimer(hwnd, 3);
                    if let Some(composer) = state.composer.borrow_mut().as_mut() {
                        composer.cancel();
                    }
                    state.app.borrow_mut().toggle_fullscreen();
                    flush_paint(hwnd);
                    continue;
                }
                if message.message == WM_KEYDOWN
                    && message.wParam == VK_ESCAPE as usize
                    && state.app.borrow().fullscreen.active
                {
                    KillTimer(hwnd, 3);
                    if let Some(composer) = state.composer.borrow_mut().as_mut() {
                        composer.cancel();
                    }
                    state.app.borrow_mut().toggle_fullscreen();
                    flush_paint(hwnd);
                    continue;
                }
                if IsDialogMessageW(hwnd, &mut message) == 0 {
                    TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
        } else {
            MessageBoxW(
                null_mut(),
                wide("Could not create the application window.").as_ptr(),
                wide("Project Splitter").as_ptr(),
                MB_OK | MB_ICONERROR,
            );
        }
        UnregisterClassW(name.as_ptr(), instance);
        if !app_icon.is_null() {
            DestroyIcon(app_icon);
        }
        if !small_icon.is_null() {
            DestroyIcon(small_icon);
        }
        DeleteObject(font as _);
        DeleteObject(title_font as _);
        DeleteObject(section_font as _);
        DeleteObject(brush as _);
        DeleteObject(header_brush as _);
        DeleteObject(input_brush as _);
        if com >= 0 {
            CoUninitialize();
        }
    }
}
