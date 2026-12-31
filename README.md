# Project Splitter

Create a filtered project ZIP, split it into size-limited parts, and rebuild it later with SHA-256 verification. The source folder is not modified.

- **Windows desktop app:** native GUI for previewing files, creating parts, verifying downloads, and rebuilding a ZIP.
- **Cross-platform CLI:** commands and an interactive folder browser for Windows, Linux, and macOS.

This is an archive-sharing tool, not a replacement for Git history or a source checkout. Share archive parts as **GitHub Release assets**, not as repository source files.

[Download the latest release](https://github.com/onar2446/project-splitter-rust/releases/latest) · [Report an issue](https://github.com/onar2446/project-splitter-rust/issues)

## Windows desktop

Run `project-splitter-gui.exe` from a Windows release or build it below. The desktop interface is Windows-only; use `project-splitter` elsewhere.

1. Open **Pack a project**, choose a project folder, and select an output parent folder outside the project. Enter a new folder name for the parts.
2. Use **Preview files** and review the selection for secrets. Add exclusion patterns if needed, then choose **Create parts**.
3. Send **every numbered part and `manifest.json`** together.
4. In **Check / rebuild**, select the manifest. Use **Verify parts** to check the download or **Rebuild ZIP** to create a new ZIP file.

The GUI starts with **100 MiB parts** and compression **6**. Settings can change these defaults; its compression choices are **0, 1, 6, and 9**.

### Screenshots

![Project Splitter home screen](docs/screenshots/home.png)

<details>
<summary>Preview, pack, and rebuild screens</summary>

![Preview and pack a project](docs/screenshots/pack.png)

![Verify parts and rebuild a ZIP](docs/screenshots/restore.png)

</details>

## CLI quick start

These examples assume `project-splitter` is on your `PATH`. For a local build, use `./target/release/project-splitter` on Linux/macOS or `.\target\release\project-splitter.exe` in Windows PowerShell.

```sh
# Inspect the selection without writing an archive.
project-splitter preview ./my-project --list --exclude 'build'

# Create a NEW output directory outside the source project.
project-splitter pack ./my-project -o ./my-project-parts --exclude 'build'

# Keep all parts beside the manifest before verifying or joining.
project-splitter verify ./my-project-parts/manifest.json
project-splitter join ./my-project-parts/manifest.json -o ./my-project.zip
```

`join` verifies part sizes, part SHA-256 hashes, and the complete archive hash while rebuilding. **It does not extract the ZIP.** Open the completed ZIP with your archive tool to extract it.

| Command / option | Behavior / default |
| --- | --- |
| No arguments | Interactive menu with a folder browser; numbered input when interactive terminal controls are unavailable |
| `preview PROJECT --list` | List selected files and sizes; write nothing |
| `pack PROJECT -o NEW_DIRECTORY` | Create parts and `manifest.json`; output must be outside the project |
| `--part-mib N` | CLI default **49 MiB** per part; positive whole number; 1 MiB = 1,048,576 bytes |
| `--compression N` | CLI default **6**; **0–9**, where 0 stores without compression, 1 is fast, and 9 favors size |
| `--exclude PATTERN` | Additional exclusion for `preview` or `pack`; repeat for multiple patterns |
| `verify MANIFEST` | Verify all parts without creating a ZIP |
| `join MANIFEST -o NEW_ZIP` | Verify and rebuild a ZIP without overwriting an existing path |
| `--help` / `--version` | Show usage / version; each command also has `--help` |

Use Ctrl+C to cancel a CLI operation. Set `NO_COLOR` to disable terminal colors; redirected output and `TERM=dumb` also disable colors.

## File selection and exclusions

When Git is available and the selected folder is inside a worktree, selection includes **tracked files plus non-ignored untracked files** under that folder. Tracked files remain eligible even if they now match `.gitignore`; the built-in and custom exclusions still apply to them.

Initialized Git submodules are included recursively, using each repository's ignore rules. An included, uninitialized submodule is an error, not an empty folder silently omitted. Initialize it first, or exclude its path:

```sh
git -C ./my-project submodule update --init --recursive
project-splitter preview ./my-project --exclude 'vendor/unused-module'
```

Outside a Git worktree, or when Git is not installed, selection uses a filesystem scan. **Git ignore rules are not applied in that mode.** Symbolic links are skipped; empty directories are not stored.

Built-in filters are case-insensitive and exclude these names at any depth, including matching ancestor directories:

- Directories: `.git`, `node_modules`, `.venv`, `venv`, `__pycache__`, `.pytest_cache`, `.mypy_cache`, `.ruff_cache`.
- System files: `.DS_Store`, `Thumbs.db`, `desktop.ini`.
- Potential secret names: `.env`, `.env.*`, `*.pem`, `*.key`, `id_rsa*`, `id_ed25519*`, `credentials.json`, `.npmrc`, `.pypirc`, `*.p12`, `*.pfx`.
- Exceptions: `.env.example`, `.env.sample`, and `.env.template` remain eligible. Review their contents too.

Custom patterns use **case-sensitive, top-level project-relative paths with `/` separators**. They are checked against each file and each of its ancestor paths, always relative to the selected project root—even inside a submodule. For example, `build` excludes the root `build` tree; use `vendor/build` for that nested tree. `src/*.tmp` also matches deeper paths such as `src/generated/result.tmp`, because `*` can match `/`. Other supported patterns include `?`, `[abc]`, `[a-z]`, and `[!abc]`. These are not `.gitignore` rules: there is no `!` re-inclusion or brace expansion. In the GUI, enter one pattern per line.

**Filename filters are not a secret scanner.** They do not inspect file contents and cannot detect tokens in otherwise allowed files. Review the preview and source contents before sharing. Archives are not encrypted. Checksums detect corruption against the supplied manifest; they do not prove who created it.

## Output and disk space

A completed pack contains files such as:

```text
my-project-parts/
  manifest.json
  project.zip.part000001
  project.zip.part000002
  ...
```

Every listed part is required, including the last one. Keep the original names and place all parts beside the manifest. Individual parts are chunks of one ZIP, not independently extractable ZIP files.

Packing writes the ZIP **directly into the final part files**; it does not stage another full-size temporary ZIP. The destination still needs enough free space for the complete compressed archive plus the manifest, and compression may not make already-compressed data smaller. Joining needs space for a complete rebuilt ZIP **in addition to** the downloaded parts. Extraction, if you choose to do it later, requires more space again.

Packing refuses an existing output directory, even an empty one. Joining refuses an existing output file or other existing destination path. Choose a new destination instead of expecting files to be replaced. Failed or cancelled operations remove the output they created, not unrelated existing files.

## Build from source

Requirements:

- Current stable Rust and Cargo with Rust **2024 edition** support.
- A native linker/toolchain for the target platform. Git is recommended for Git-aware selection and is needed for the Git-specific tests.
- On Windows, prefer the **MSVC toolchain**, with Visual Studio Build Tools' **Desktop development with C++** workload and a Windows SDK installed.
- A Windows **GNU** build additionally needs MinGW-w64's resource compiler on `PATH` as `windres`, or `WINDRES` set to its executable. The build script uses it to embed the GUI manifest. This requirement also applies when building only the CLI for a Windows GNU target.

From the repository root, build both Windows executables:

```powershell
cargo build --locked --release --bins
.\target\release\project-splitter-gui.exe
.\target\release\project-splitter.exe --help
```

If your default Windows Rust toolchain is GNU, install and select MSVC explicitly:

```powershell
rustup toolchain install stable-x86_64-pc-windows-msvc
cargo +stable-x86_64-pc-windows-msvc build --locked --release --bins
```

For a GNU build, set `WINDRES` when the resource compiler has a prefixed name, for example:

```powershell
$env:WINDRES = 'x86_64-w64-mingw32-windres'
cargo build --locked --release --bins
```

Build the cross-platform CLI on Linux or macOS:

```sh
cargo build --locked --release --bin project-splitter
./target/release/project-splitter --help
```

## Tests

Run these from the repository root. These commands describe the available checks, not a claim that they have passed.

Rust core and terminal-interface unit tests:

```sh
cargo test --locked --bin project-splitter
```

On Windows, GUI settings unit tests:

```powershell
cargo test --locked --bin project-splitter-gui settings::tests
```

Windows desktop automation needs Python 3, an interactive Windows desktop, and a built GUI executable. By default it uses `target/release/project-splitter-gui.exe`; set `PROJECT_SPLITTER_GUI` to use another build.

```powershell
cargo build --locked --release --bin project-splitter-gui
python -B -m unittest discover -s tests -p test_gui.py -v
```

`test_gui.py` includes archive workflows and small-viewport settings reachability. It drives real windows; it is not a headless, cross-platform test.

The CLI integration suite covers selection, recursive submodules, exclusions, and archive safety. Build the Rust debug CLI first; `RUST_SPLITTER_EXE` can override its default `target/debug/project-splitter` path (`.exe` on Windows).

```sh
cargo build --locked --bin project-splitter
python -B -m unittest discover -s tests -p test_compat.py -v
```

Cross-language checks are optional and skip when the separate compatible Python implementation is unavailable. It is **not bundled here**. Set `PY_SPLITTER_PATH` to enable them:

```powershell
cargo build --locked --bin project-splitter
# Replace this example with the path to your external Python implementation.
$env:PY_SPLITTER_PATH = (Resolve-Path '../python-implementation/project_splitter.py').Path
python -B -m unittest discover -s tests -p test_compat.py -v
```

With the Python implementation supplied, the suite also checks interoperability in both directions. CI runs the Rust-only integration cases on Windows and Linux; Git-dependent cases require Git.

## البدء السريع بالعربية

- على Windows شغّل `project-splitter-gui.exe`، ثم افتح **Pack a project** واختر مجلد المشروع ومجلد إخراج خارج المشروع.
- اضغط **Preview files** وراجع الملفات بحثًا عن كلمات المرور والمفاتيح والبيانات الخاصة، ثم اضغط **Create parts**. التصفية حسب اسم الملف لا تكشف الأسرار داخل المحتوى.
- أرسل **جميع الأجزاء مع ملف `manifest.json`** دون تغيير أسمائها. يمكن إرفاقها بإصدار على GitHub Releases.
- لإعادة التجميع افتح **Check / rebuild** واختر ملف manifest، ثم استخدم **Verify parts** للفحص أو **Rebuild ZIP** لإنشاء ملف ZIP جديد. هذه الخطوة **لا تفك الضغط** ولا تستبدل ملفًا موجودًا.
- تعمل واجهة سطر الأوامر على Windows وLinux وmacOS. مثال، بعد إضافة البرنامج إلى `PATH`:

```sh
project-splitter preview ./my-project --list
project-splitter pack ./my-project -o ./my-project-parts
project-splitter join ./my-project-parts/manifest.json -o ./my-project.zip
```

الحجم الافتراضي للجزء هو **49 MiB** في سطر الأوامر و**100 MiB** في الواجهة الرسومية قبل تغيير الإعدادات. احتفظ بمساحة كافية لكل الأجزاء، وبمساحة إضافية لملف ZIP عند إعادة التجميع.
