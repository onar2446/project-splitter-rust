use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

const BUFFER: usize = 1024 * 1024;
static CANCELLED: AtomicBool = AtomicBool::new(false);
const SKIP_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    ".venv",
    "venv",
    "__pycache__",
    ".pytest_cache",
    ".mypy_cache",
    ".ruff_cache",
];
const SECRET_PATTERNS: &[&str] = &[
    ".env",
    ".env.*",
    "*.pem",
    "*.key",
    "id_rsa*",
    "id_ed25519*",
    "credentials.json",
    ".npmrc",
    ".pypirc",
    "*.p12",
    "*.pfx",
];
const ENV_TEMPLATES: &[&str] = &[".env.example", ".env.sample", ".env.template"];
const SKIP_FILES: &[&str] = &[".ds_store", "thumbs.db", "desktop.ini"];

pub struct PackOptions {
    pub project: PathBuf,
    pub output: PathBuf,
    pub part_bytes: u64,
    pub excludes: Vec<String>,
    pub compression: u32,
}

pub struct Project {
    pub root: PathBuf,
    pub files: Vec<PathBuf>,
    pub mode: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Part {
    pub name: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Manifest {
    pub version: u32,
    pub files: usize,
    pub sha256: String,
    pub parts: Vec<Part>,
}

pub struct PackReport {
    pub manifest: Manifest,
    pub mode: String,
}

pub struct VerifyReport {
    pub parts: usize,
    pub bytes: u64,
}

pub fn cancel() {
    CANCELLED.store(true, Ordering::Relaxed);
}

pub fn reset_cancelled() {
    CANCELLED.store(false, Ordering::Relaxed);
}

pub fn is_cancelled() -> bool {
    CANCELLED.load(Ordering::Relaxed)
}

pub fn check_cancelled() -> Result<()> {
    ensure!(!is_cancelled(), "Operation cancelled");
    Ok(())
}

pub fn expand_path(path: &Path) -> Result<PathBuf> {
    let mut components = path.components();
    if matches!(components.next(), Some(Component::Normal(name)) if name == "~") {
        let mut expanded = dirs::home_dir().context("Cannot determine the home directory")?;
        expanded.extend(components);
        Ok(expanded)
    } else {
        Ok(path.to_path_buf())
    }
}

pub fn human_size(bytes: u64) -> String {
    let mut size = bytes as f64;
    for unit in ["B", "KiB", "MiB", "GiB", "TiB"] {
        if size < 1024.0 || unit == "TiB" {
            return format!("{size:.1} {unit}");
        }
        size /= 1024.0;
    }
    unreachable!()
}

// Python fnmatchcase semantics: stars include '/', backslashes and braces are
// literal, and a malformed '[' is an ordinary character.
#[derive(Debug)]
enum PatternToken {
    Literal(char),
    Any,
    Star,
    Class {
        negated: bool,
        ranges: Vec<(char, char)>,
    },
}

struct Pattern(Vec<PatternToken>);

impl Pattern {
    fn new(pattern: &str) -> Self {
        let chars: Vec<char> = pattern.chars().collect();
        let mut tokens = Vec::new();
        let mut i = 0;
        while i < chars.len() {
            match chars[i] {
                '*' => {
                    if !matches!(tokens.last(), Some(PatternToken::Star)) {
                        tokens.push(PatternToken::Star);
                    }
                }
                '?' => tokens.push(PatternToken::Any),
                '[' => {
                    let start = i + 1;
                    let negated = chars.get(start) == Some(&'!');
                    let first = start + usize::from(negated);
                    let mut end = first;
                    if chars.get(end) == Some(&']') {
                        end += 1;
                    }
                    while end < chars.len() && chars[end] != ']' {
                        end += 1;
                    }
                    if end == chars.len() {
                        tokens.push(PatternToken::Literal('['));
                    } else {
                        let mut ranges = Vec::new();
                        let mut j = first;
                        while j < end {
                            if j + 2 < end && chars[j + 1] == '-' {
                                ranges.push((chars[j], chars[j + 2]));
                                j += 3;
                            } else {
                                ranges.push((chars[j], chars[j]));
                                j += 1;
                            }
                        }
                        tokens.push(PatternToken::Class { negated, ranges });
                        i = end;
                    }
                }
                ch => tokens.push(PatternToken::Literal(ch)),
            }
            i += 1;
        }
        Self(tokens)
    }

    fn matches(&self, text: &str) -> bool {
        let mut token = 0;
        let mut offset = 0;
        let mut star = None;
        while offset < text.len() {
            if matches!(self.0.get(token), Some(PatternToken::Star)) {
                star = Some((token, offset));
                token += 1;
                continue;
            }
            let ch = text[offset..].chars().next().unwrap();
            let matched = match self.0.get(token) {
                Some(PatternToken::Literal(expected)) => ch == *expected,
                Some(PatternToken::Any) => true,
                Some(PatternToken::Class { negated, ranges }) => {
                    ranges.iter().any(|&(low, high)| low <= ch && ch <= high) != *negated
                }
                _ => false,
            };
            if matched {
                offset += ch.len_utf8();
                token += 1;
            } else if let Some((index, consumed)) = star {
                if consumed == text.len() {
                    return false;
                }
                let next = consumed + text[consumed..].chars().next().unwrap().len_utf8();
                star = Some((index, next));
                token = index + 1;
                offset = next;
            } else {
                return false;
            }
        }
        while matches!(self.0.get(token), Some(PatternToken::Star)) {
            token += 1;
        }
        token == self.0.len()
    }
}

struct Exclusions {
    custom: Vec<Pattern>,
    secrets: Vec<Pattern>,
}

impl Exclusions {
    fn new(patterns: &[String]) -> Self {
        Self {
            custom: patterns
                .iter()
                .map(|pattern| Pattern::new(pattern))
                .collect(),
            secrets: SECRET_PATTERNS
                .iter()
                .map(|pattern| Pattern::new(pattern))
                .collect(),
        }
    }

    fn excludes(&self, relative: &Path) -> bool {
        // Git lists files directly; a filesystem walk also visits their parents.
        // Apply the same directory pruning rules in both modes.
        for path in relative
            .ancestors()
            .take_while(|path| !path.as_os_str().is_empty())
        {
            let name = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_lowercase();
            if SKIP_DIRS.contains(&name.as_str())
                || SKIP_FILES.contains(&name.as_str())
                || (!ENV_TEMPLATES.contains(&name.as_str())
                    && self.secrets.iter().any(|pattern| pattern.matches(&name)))
            {
                return true;
            }
            if !self.custom.is_empty() {
                let portable = portable_name(path);
                if self.custom.iter().any(|pattern| pattern.matches(&portable)) {
                    return true;
                }
            }
        }
        false
    }
}

fn portable_name(path: &Path) -> String {
    #[cfg(windows)]
    {
        path.as_os_str().to_string_lossy().replace('\\', "/")
    }
    #[cfg(not(windows))]
    {
        path.as_os_str().to_string_lossy().into_owned()
    }
}

fn normal_relative(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
}

fn no_symlinks(root: &Path, relative: &Path) -> Result<bool> {
    if !normal_relative(relative) {
        return Ok(false);
    }
    let mut path = root.to_path_buf();
    for component in relative.components() {
        path.push(component);
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.file_type().is_symlink() => return Ok(false),
            Ok(_) => (),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(error) => {
                return Err(error).with_context(|| format!("Cannot inspect {}", path.display()));
            }
        }
    }
    Ok(true)
}

#[cfg(unix)]
fn git_path(bytes: &[u8]) -> Result<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    Ok(PathBuf::from(OsString::from_vec(bytes.to_vec())))
}

#[cfg(not(unix))]
fn git_path(bytes: &[u8]) -> Result<PathBuf> {
    Ok(PathBuf::from(OsString::from(
        std::str::from_utf8(bytes).context("Git returned a filename that is not valid UTF-8")?,
    )))
}

fn git_command() -> Command {
    #[cfg(windows)]
    let mut command = Command::new("git");
    #[cfg(not(windows))]
    let command = Command::new("git");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW for the desktop GUI.
    }
    command
}

fn inspect_git(root: &Path, exclusions: &Exclusions, files: &mut Vec<PathBuf>) -> Result<()> {
    let mut repositories = vec![PathBuf::new()];
    while let Some(prefix) = repositories.pop() {
        // Keep staged entries separate from untracked names: an untracked filename
        // can itself contain tabs and look exactly like a staged-entry record.
        for cached in [true, false] {
            check_cancelled()?;
            let mut command = git_command();
            command.arg("-C").arg(root.join(&prefix)).arg("ls-files");
            if cached {
                command.args(["--cached", "--stage"]);
            } else {
                command.args(["--others", "--exclude-standard"]);
            }
            let output = command
                .args(["-z", "--", "."])
                .output()
                .context("Cannot list Git project files")?;
            check_cancelled()?;
            ensure!(
                output.status.success(),
                "Git could not list project files: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            );
            for record in output
                .stdout
                .split(|&byte| byte == 0)
                .filter(|name| !name.is_empty())
            {
                check_cancelled()?;
                let (name, submodule) = if cached {
                    let separator = record
                        .iter()
                        .position(|&byte| byte == b'\t')
                        .context("Invalid staged Git entry")?;
                    (&record[separator + 1..], record.starts_with(b"160000 "))
                } else {
                    (record, false)
                };
                let relative = prefix.join(git_path(name)?);
                ensure!(
                    normal_relative(&relative),
                    "Git returned an invalid relative path"
                );
                if exclusions.excludes(&relative) {
                    continue;
                }
                let source = root.join(&relative);
                if submodule {
                    ensure!(
                        source.join(".git").exists(),
                        "Git submodule {} is not initialized; initialize it or exclude it",
                        relative.display()
                    );
                }
                if !no_symlinks(root, &relative)? {
                    continue;
                }
                let metadata = fs::metadata(&source)?;
                if metadata.is_file() {
                    files.push(relative);
                } else if metadata.is_dir() {
                    ensure!(
                        source.join(".git").exists(),
                        "Git-listed repository {} is not initialized; initialize it or exclude it",
                        relative.display()
                    );
                    repositories.push(relative);
                }
            }
        }
    }
    Ok(())
}

pub fn inspect(project: &Path, excludes: &[String]) -> Result<Project> {
    check_cancelled()?;
    let root = fs::canonicalize(expand_path(project)?)
        .with_context(|| format!("Cannot open project {}", project.display()))?;
    ensure!(root.is_dir(), "Project must be a directory");
    let exclusions = Exclusions::new(excludes);
    let probe = git_command()
        .arg("-C")
        .arg(&root)
        .args(["rev-parse", "--is-inside-work-tree"])
        .output();
    check_cancelled()?;
    let in_git = match probe {
        Ok(output) => output.status.success() && output.stdout.trim_ascii() == b"true",
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => return Err(error).context("Cannot run Git"),
    };
    let mut files = Vec::new();
    let mode;
    if in_git {
        inspect_git(&root, &exclusions, &mut files)?;
        mode = "Git tracked + untracked, respecting ignore rules";
    } else {
        let mut directories = vec![PathBuf::new()];
        while let Some(directory) = directories.pop() {
            check_cancelled()?;
            for entry in fs::read_dir(root.join(&directory))? {
                check_cancelled()?;
                let entry = entry?;
                let relative = directory.join(entry.file_name());
                if exclusions.excludes(&relative) {
                    continue;
                }
                let kind = entry.file_type()?;
                if kind.is_dir() {
                    directories.push(relative);
                } else if kind.is_file() {
                    files.push(relative);
                }
            }
        }
        mode = "Filesystem scan (Git ignore rules unavailable)";
    }
    files.sort_unstable();
    files.dedup();
    ensure!(!files.is_empty(), "No files remain after exclusions");
    Ok(Project {
        root,
        files,
        mode: mode.to_owned(),
    })
}

// Resolve existing components before processing '..', so link/../destination
// is checked against the actual link target rather than its lexical parent.
fn resolved_output(path: &Path) -> Result<PathBuf> {
    let expanded = expand_path(path)?;
    let absolute = if expanded.is_absolute() {
        expanded
    } else {
        std::env::current_dir()?.join(expanded)
    };
    let mut resolved = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::Prefix(_) | Component::RootDir => resolved.push(component),
            Component::CurDir => (),
            Component::ParentDir => {
                resolved.pop();
            }
            Component::Normal(name) => {
                resolved.push(name);
                match fs::symlink_metadata(&resolved) {
                    Ok(_) => {
                        resolved = fs::canonicalize(&resolved).with_context(|| {
                            format!("Cannot resolve output {}", resolved.display())
                        })?
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
                    Err(error) => {
                        return Err(error).with_context(|| {
                            format!("Cannot inspect output {}", resolved.display())
                        });
                    }
                }
            }
        }
    }
    Ok(resolved)
}

fn require_absent(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(_) => bail!("Output already exists: {}", path.display()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => {
            Err(error).with_context(|| format!("Cannot inspect output {}", path.display()))
        }
    }
}

// Only exact paths successfully created by this invocation are removed. In
// particular, never recursively remove the destination if somebody adds files.
#[derive(Default)]
struct CreatedOutput {
    files: Vec<PathBuf>,
    directories: Vec<PathBuf>,
    keep: bool,
}

impl CreatedOutput {
    fn create_file(&mut self, path: &Path) -> Result<File> {
        let file = File::options()
            .write(true)
            .create_new(true)
            .open(path)
            .with_context(|| format!("Cannot create {}", path.display()))?;
        self.files.push(path.to_path_buf());
        Ok(file)
    }

    fn create_parents(&mut self, path: &Path) -> Result<()> {
        let mut missing = Vec::new();
        let mut current = path;
        loop {
            match fs::metadata(current) {
                Ok(metadata) => {
                    ensure!(
                        metadata.is_dir(),
                        "Output parent must be a directory: {}",
                        current.display()
                    );
                    break;
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    missing.push(current.to_path_buf());
                    current = current
                        .parent()
                        .context("Output has no existing parent directory")?;
                }
                Err(error) => return Err(error).context("Cannot inspect output parent"),
            }
        }
        for directory in missing.into_iter().rev() {
            check_cancelled()?;
            fs::create_dir(&directory)?;
            self.directories.push(directory);
        }
        Ok(())
    }
}

impl Drop for CreatedOutput {
    fn drop(&mut self) {
        if !self.keep {
            for path in self.files.iter().rev() {
                let _ = fs::remove_file(path);
            }
            for path in self.directories.iter().rev() {
                let _ = fs::remove_dir(path);
            }
        }
    }
}

// ZIP headers are backpatched after each entry. Expose the parts as one seekable
// stream, keeping only the current part open and never creating a second archive.
struct SplitWriter<'a> {
    destination: &'a Path,
    created: &'a mut CreatedOutput,
    part_bytes: u64,
    position: u64,
    length: u64,
    current: Option<(u64, File)>,
}

impl<'a> SplitWriter<'a> {
    fn new(destination: &'a Path, created: &'a mut CreatedOutput, part_bytes: u64) -> Self {
        Self {
            destination,
            created,
            part_bytes,
            position: 0,
            length: 0,
            current: None,
        }
    }

    fn check_cancelled() -> io::Result<()> {
        if is_cancelled() {
            Err(io::Error::other("Operation cancelled"))
        } else {
            Ok(())
        }
    }
}

impl Write for SplitWriter<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        Self::check_cancelled()?;
        if bytes.is_empty() {
            return Ok(0);
        }
        let index = self.position / self.part_bytes;
        let offset = self.position % self.part_bytes;
        if self.current.as_ref().map(|(active, _)| *active) != Some(index) {
            self.current = None;
            let path = self
                .destination
                .join(format!("project.zip.part{:06}", index + 1));
            let mut file = if index < self.created.files.len() as u64 {
                File::options().write(true).open(path)?
            } else {
                self.created.create_file(&path).map_err(io::Error::other)?
            };
            file.seek(SeekFrom::Start(offset))?;
            self.current = Some((index, file));
        }
        let capacity = (self.part_bytes - offset).min(bytes.len() as u64) as usize;
        let count = self.current.as_mut().unwrap().1.write(&bytes[..capacity])?;
        self.position += count as u64;
        self.length = self.length.max(self.position);
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        if let Some((_, file)) = &mut self.current {
            file.flush()?;
        }
        Ok(())
    }
}

impl Seek for SplitWriter<'_> {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        Self::check_cancelled()?;
        let target = match from {
            SeekFrom::Start(position) => Some(position),
            SeekFrom::End(delta) => self.length.checked_add_signed(delta),
            SeekFrom::Current(delta) => self.position.checked_add_signed(delta),
        }
        .filter(|&position| position <= self.length)
        .ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "ZIP seek outside written data")
        })?;
        if let Some((index, file)) = &mut self.current {
            if *index == target / self.part_bytes {
                file.seek(SeekFrom::Start(target % self.part_bytes))?;
            } else {
                self.current = None;
            }
        }
        self.position = target;
        Ok(target)
    }

    fn stream_position(&mut self) -> io::Result<u64> {
        Ok(self.position)
    }
}

pub fn pack(options: &PackOptions) -> Result<PackReport> {
    check_cancelled()?;
    ensure!(options.part_bytes > 0, "Part size must be positive");
    ensure!(
        options.compression <= 9,
        "Compression must be between 0 and 9"
    );
    let project = inspect(&options.project, &options.excludes)?;
    let expanded = expand_path(&options.output)?;
    require_absent(&expanded)?;
    let destination = resolved_output(&expanded)?;
    ensure!(
        !destination.starts_with(&project.root),
        "Output directory must be outside the project"
    );
    let mut created = CreatedOutput::default();
    created.create_parents(
        destination
            .parent()
            .context("Output has no parent directory")?,
    )?;
    fs::create_dir(&destination)
        .with_context(|| format!("Cannot create output directory {}", destination.display()))?;
    created.directories.push(destination.clone());
    let mut buffer = vec![0u8; BUFFER];
    {
        let mut archive = ZipWriter::new(SplitWriter::new(
            &destination,
            &mut created,
            options.part_bytes,
        ));
        for relative in &project.files {
            check_cancelled()?;
            ensure!(
                no_symlinks(&project.root, relative)?,
                "Project file disappeared or became a symbolic link: {}",
                relative.display()
            );
            let source_path = project.root.join(relative);
            let mut source = File::open(&source_path)
                .with_context(|| format!("Cannot read {}", source_path.display()))?;
            let metadata = source.metadata()?;
            ensure!(
                metadata.is_file(),
                "Project entry is no longer a regular file: {}",
                relative.display()
            );
            let mut settings = SimpleFileOptions::default()
                .compression_method(if options.compression == 0 {
                    CompressionMethod::Stored
                } else {
                    CompressionMethod::Deflated
                })
                .large_file(metadata.len() >= u32::MAX as u64);
            if options.compression > 0 {
                settings = settings.compression_level(Some(i64::from(options.compression)));
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                settings = settings.unix_permissions(metadata.permissions().mode());
            }
            ensure!(
                relative.to_str().is_some(),
                "ZIP filenames must be valid UTF-8: {}",
                relative.display()
            );
            archive.start_file(portable_name(relative), settings)?;
            loop {
                check_cancelled()?;
                let count = source.read(&mut buffer)?;
                if count == 0 {
                    break;
                }
                archive.write_all(&buffer[..count])?;
            }
        }
        archive.finish()?.flush()?;
    }
    check_cancelled()?;
    let mut parts = Vec::with_capacity(created.files.len());
    let mut archive_hash = Sha256::new();
    // Hash finalized bytes, including the ZIP headers rewritten through Seek.
    for path in &created.files {
        check_cancelled()?;
        let mut source = File::open(path)?;
        let mut size = 0;
        let mut digest = Sha256::new();
        loop {
            check_cancelled()?;
            let count = source.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            size += count as u64;
            digest.update(&buffer[..count]);
            archive_hash.update(&buffer[..count]);
        }
        parts.push(Part {
            name: format!("project.zip.part{:06}", parts.len() + 1),
            size,
            sha256: format!("{:x}", digest.finalize()),
        });
    }
    let manifest = Manifest {
        version: 1,
        files: project.files.len(),
        sha256: format!("{:x}", archive_hash.finalize()),
        parts,
    };
    check_cancelled()?;
    {
        let mut file = created.create_file(&destination.join("manifest.json"))?;
        serde_json::to_writer_pretty(&mut file, &manifest)?;
        file.write_all(b"\n")?;
        file.flush()?;
    }
    check_cancelled()?;
    created.keep = true;
    Ok(PackReport {
        manifest,
        mode: project.mode,
    })
}

fn valid_checksum(checksum: &str) -> bool {
    checksum.len() == 64
        && checksum
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn read_manifest(path: &Path) -> Result<Manifest> {
    check_cancelled()?;
    let file =
        File::open(path).with_context(|| format!("Cannot open manifest {}", path.display()))?;
    let manifest: Manifest =
        serde_json::from_reader(std::io::BufReader::new(file)).context("Invalid manifest JSON")?;
    ensure!(manifest.version == 1, "Unsupported manifest version");
    ensure!(manifest.files > 0, "Manifest file count must be positive");
    ensure!(!manifest.parts.is_empty(), "Manifest has no parts");
    ensure!(valid_checksum(&manifest.sha256), "Invalid archive checksum");
    let mut total = 0u64;
    for (index, part) in manifest.parts.iter().enumerate() {
        check_cancelled()?;
        ensure!(
            part.name == format!("project.zip.part{:06}", index + 1),
            "Invalid part name or order"
        );
        ensure!(part.size > 0, "Invalid part size");
        ensure!(valid_checksum(&part.sha256), "Invalid part checksum");
        total = total
            .checked_add(part.size)
            .context("Manifest archive size is too large")?;
    }
    Ok(manifest)
}

fn process_parts(
    path: &Path,
    manifest: &Manifest,
    mut target: Option<&mut File>,
) -> Result<VerifyReport> {
    let mut buffer = vec![0u8; BUFFER];
    let mut archive_hash = Sha256::new();
    let mut total = 0u64;
    for part in &manifest.parts {
        check_cancelled()?;
        let source_path = path
            .parent()
            .context("Manifest has no parent directory")?
            .join(&part.name);
        let metadata = fs::symlink_metadata(&source_path)
            .with_context(|| format!("Cannot open part {}", part.name))?;
        ensure!(
            !metadata.file_type().is_symlink(),
            "Part must not be a symbolic link: {}",
            part.name
        );
        ensure!(
            metadata.is_file(),
            "Part must be a regular file: {}",
            part.name
        );
        ensure!(
            metadata.len() == part.size,
            "Part size mismatch: {}",
            part.name
        );
        let mut source = File::open(&source_path)?;
        let mut digest = Sha256::new();
        let mut size = 0u64;
        loop {
            check_cancelled()?;
            let count = source.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            size = size
                .checked_add(count as u64)
                .context("Part is too large")?;
            ensure!(size <= part.size, "Part size mismatch: {}", part.name);
            if let Some(output) = target.as_deref_mut() {
                output.write_all(&buffer[..count])?;
            }
            digest.update(&buffer[..count]);
            archive_hash.update(&buffer[..count]);
        }
        ensure!(
            size == part.size && format!("{:x}", digest.finalize()) == part.sha256,
            "Damaged part: {}",
            part.name
        );
        total = total.checked_add(size).context("Archive is too large")?;
    }
    ensure!(
        format!("{:x}", archive_hash.finalize()) == manifest.sha256,
        "Archive checksum mismatch"
    );
    check_cancelled()?;
    Ok(VerifyReport {
        parts: manifest.parts.len(),
        bytes: total,
    })
}

fn manifest_path(path: &Path) -> Result<PathBuf> {
    check_cancelled()?;
    fs::canonicalize(expand_path(path)?)
        .with_context(|| format!("Cannot open manifest {}", path.display()))
}

pub fn verify(manifest: &Path) -> Result<VerifyReport> {
    let path = manifest_path(manifest)?;
    let manifest = read_manifest(&path)?;
    process_parts(&path, &manifest, None)
}

pub fn join(manifest: &Path, output: &Path) -> Result<()> {
    let path = manifest_path(manifest)?;
    let manifest = read_manifest(&path)?;
    let output = expand_path(output)?;
    check_cancelled()?;
    let mut created = CreatedOutput::default();
    {
        let mut target = created.create_file(&output)?;
        process_parts(&path, &manifest, Some(&mut target))?;
        target.flush()?;
    }
    check_cancelled()?;
    created.keep = true;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use std::sync::{Mutex, MutexGuard};
    use tempfile::TempDir;
    use zip::ZipArchive;

    // Cancellation is process-wide, just as it is for the executable's Ctrl+C
    // handler. Serialize these operations so cancellation cannot leak between tests.
    static OPERATIONS: Mutex<()> = Mutex::new(());

    struct OperationGuard {
        _lock: MutexGuard<'static, ()>,
    }

    impl Drop for OperationGuard {
        fn drop(&mut self) {
            reset_cancelled();
        }
    }

    fn operation() -> OperationGuard {
        let guard = OPERATIONS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        reset_cancelled();
        OperationGuard { _lock: guard }
    }

    fn fixture() -> (TempDir, PathBuf) {
        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().join("project");
        fs::create_dir(&project).unwrap();
        fs::write(project.join("hello.txt"), b"hello from the project\n").unwrap();
        (temp, project)
    }

    fn options(project: &Path, output: &Path) -> PackOptions {
        PackOptions {
            project: project.to_path_buf(),
            output: output.to_path_buf(),
            part_bytes: 4096,
            excludes: Vec::new(),
            compression: 6,
        }
    }

    fn write_manifest(path: &Path, value: &Value) {
        fs::write(path, serde_json::to_vec(value).unwrap()).unwrap();
    }

    #[test]
    fn roundtrip_streams_multiple_parts_and_preserves_zip_contents() {
        let _operation = operation();
        let (temp, project) = fixture();
        fs::create_dir(project.join("nested")).unwrap();
        let content: Vec<u8> = (0..BUFFER + 321).map(|index| (index % 251) as u8).collect();
        fs::write(project.join("nested/data.bin"), &content).unwrap();
        let destination = temp.path().join("parts");
        let mut settings = options(&project, &destination);
        settings.compression = 0;
        settings.part_bytes = 500_000;
        let report = pack(&settings).unwrap();
        assert_eq!(report.manifest.files, 2);
        assert!(report.manifest.parts.len() > 1);
        assert!(
            report
                .manifest
                .parts
                .iter()
                .all(|part| part.size <= settings.part_bytes)
        );
        let manifest = destination.join("manifest.json");
        let verified = verify(&manifest).unwrap();
        assert_eq!(verified.parts, report.manifest.parts.len());
        assert_eq!(
            verified.bytes,
            report
                .manifest
                .parts
                .iter()
                .map(|part| part.size)
                .sum::<u64>()
        );
        let rebuilt = temp.path().join("rebuilt.zip");
        join(&manifest, &rebuilt).unwrap();
        let mut archive = ZipArchive::new(File::open(rebuilt).unwrap()).unwrap();
        let mut restored = Vec::new();
        archive
            .by_name("nested/data.bin")
            .unwrap()
            .read_to_end(&mut restored)
            .unwrap();
        assert_eq!(restored, content);
        assert_eq!(archive.len(), 2);
        assert!(fs::read_dir(&destination).unwrap().all(|entry| {
            !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".packing-")
        }));
    }

    #[test]
    fn exact_part_boundary_does_not_create_an_empty_part() {
        let _operation = operation();
        let (temp, project) = fixture();
        let mut first = options(&project, &temp.path().join("first"));
        first.compression = 0;
        first.part_bytes = u64::MAX;
        let size = pack(&first).unwrap().manifest.parts[0].size;
        let mut exact = options(&project, &temp.path().join("exact"));
        exact.compression = 0;
        exact.part_bytes = size;
        let report = pack(&exact).unwrap();
        assert_eq!(report.manifest.parts.len(), 1);
        assert_eq!(report.manifest.parts[0].size, size);
        exact.output = temp.path().join("one-byte-tail");
        exact.part_bytes = size - 1;
        let report = pack(&exact).unwrap();
        assert_eq!(report.manifest.parts.len(), 2);
        assert_eq!(report.manifest.parts[1].size, 1);
    }

    #[test]
    fn tiny_parts_preserve_backpatched_zip_headers_without_staging() {
        let _operation = operation();
        let (temp, project) = fixture();
        for part_bytes in [1, 7, 31, 64] {
            let destination = temp.path().join(format!("tiny-{part_bytes}"));
            let mut settings = options(&project, &destination);
            settings.part_bytes = part_bytes;
            settings.compression = 0;
            let report = pack(&settings).unwrap();
            assert!(
                report
                    .manifest
                    .parts
                    .iter()
                    .all(|part| part.size <= part_bytes)
            );
            assert!(
                report.manifest.parts[..report.manifest.parts.len() - 1]
                    .iter()
                    .all(|part| part.size == part_bytes)
            );
            let output = temp.path().join(format!("tiny-{part_bytes}.zip"));
            join(&destination.join("manifest.json"), &output).unwrap();
            let mut zip = ZipArchive::new(File::open(output).unwrap()).unwrap();
            let mut restored = String::new();
            zip.by_name("hello.txt")
                .unwrap()
                .read_to_string(&mut restored)
                .unwrap();
            assert_eq!(restored, "hello from the project\n");
        }
    }

    #[test]
    fn split_writer_backpatches_parts_without_duplicate_archive_storage() {
        let _operation = operation();
        let temp = tempfile::tempdir().unwrap();
        let mut created = CreatedOutput::default();
        {
            let mut writer = SplitWriter::new(temp.path(), &mut created, 4);
            writer.write_all(b"abcdefgh").unwrap();
            writer.seek(SeekFrom::Start(3)).unwrap();
            writer.write_all(b"XYZ").unwrap();
            writer.seek(SeekFrom::End(-1)).unwrap();
            writer.write_all(b"!").unwrap();
            writer.seek(SeekFrom::End(0)).unwrap();
            writer.write_all(b"ij").unwrap();
            writer.flush().unwrap();
        }
        let mut entries: Vec<_> = fs::read_dir(temp.path())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        entries.sort_unstable();
        let contents: Vec<_> = entries.iter().map(|path| fs::read(path).unwrap()).collect();
        assert_eq!(
            contents,
            [b"abcX".to_vec(), b"YZg!".to_vec(), b"ij".to_vec()]
        );
        assert!(entries.iter().all(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("project.zip.part")
        }));
        assert_eq!(contents.iter().map(Vec::len).sum::<usize>(), 10);
    }

    #[test]
    fn compression_levels_zero_one_and_nine_are_readable() {
        let _operation = operation();
        let (temp, project) = fixture();
        let content = vec![b'x'; 32 * 1024];
        fs::write(project.join("repetition.txt"), &content).unwrap();
        let mut sizes = Vec::new();
        for level in [0, 1, 9] {
            let output = temp.path().join(format!("parts-{level}"));
            let mut settings = options(&project, &output);
            settings.compression = level;
            let report = pack(&settings).unwrap();
            sizes.push(
                report
                    .manifest
                    .parts
                    .iter()
                    .map(|part| part.size)
                    .sum::<u64>(),
            );
            let rebuilt = temp.path().join(format!("level-{level}.zip"));
            join(&output.join("manifest.json"), &rebuilt).unwrap();
            let mut archive = ZipArchive::new(File::open(rebuilt).unwrap()).unwrap();
            let mut entry = archive.by_name("repetition.txt").unwrap();
            assert_eq!(
                entry.compression(),
                if level == 0 {
                    CompressionMethod::Stored
                } else {
                    CompressionMethod::Deflated
                }
            );
            let mut restored = Vec::new();
            entry.read_to_end(&mut restored).unwrap();
            assert_eq!(restored, content);
        }
        assert!(sizes[1] < sizes[0]);
        assert!(sizes[2] < sizes[0]);
    }

    #[test]
    fn filters_secrets_system_files_and_runtime_directories_but_keeps_templates() {
        let _operation = operation();
        let (temp, project) = fixture();
        for name in [
            ".env",
            ".ENV.production",
            "server.PEM",
            "server.key",
            "id_rsa.pub",
            "id_ed25519",
            "credentials.json",
            ".npmrc",
            ".pypirc",
            "cert.p12",
            "cert.pfx",
            ".DS_Store",
            "Thumbs.db",
            "desktop.ini",
        ] {
            fs::write(project.join(name), b"private").unwrap();
        }
        for directory in SKIP_DIRS.iter().filter(|&&directory| directory != ".git") {
            fs::create_dir(project.join(directory)).unwrap();
            fs::write(project.join(directory).join("hidden.txt"), b"runtime").unwrap();
        }
        for name in ENV_TEMPLATES {
            fs::write(project.join(name), b"template").unwrap();
        }
        let result = inspect(&project, &[]).unwrap();
        let mut expected = vec![PathBuf::from("hello.txt")];
        expected.extend(ENV_TEMPLATES.iter().map(PathBuf::from));
        expected.sort_unstable();
        assert_eq!(result.files, expected);
        // The inspect operation itself must not create anything in its output area.
        assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 1);
    }

    #[test]
    fn custom_exclusions_match_python_case_and_path_rules() {
        let _operation = operation();
        let exclusions = Exclusions::new(&[
            "src/*.tmp".into(),
            "build".into(),
            "file[!0-3]?.txt".into(),
            "{literal}.txt".into(),
        ]);
        assert!(exclusions.excludes(Path::new("src/deep/result.tmp")));
        assert!(!exclusions.excludes(Path::new("SRC/deep/result.tmp")));
        assert!(exclusions.excludes(Path::new("build")));
        assert!(exclusions.excludes(Path::new("build/nested/file.txt")));
        assert!(exclusions.excludes(Path::new("src/generated.tmp/keep.txt")));
        assert!(!exclusions.excludes(Path::new("rebuild/file.txt")));
        assert!(exclusions.excludes(Path::new("file9x.txt")));
        assert!(!exclusions.excludes(Path::new("file2x.txt")));
        assert!(exclusions.excludes(Path::new("{literal}.txt")));
        assert!(!exclusions.excludes(Path::new("literal.txt")));
        assert!(Pattern::new("a[*]b").matches("a*b"));
        assert!(Pattern::new("unclosed[").matches("unclosed["));
        assert!(Pattern::new("*é?.rs").matches("nested/é中.rs"));
        let (temp, project) = fixture();
        fs::create_dir(project.join("build")).unwrap();
        fs::write(project.join("build/artifact.txt"), b"artifact").unwrap();
        assert_eq!(
            inspect(&project, &["build".into()]).unwrap().files,
            vec![PathBuf::from("hello.txt")]
        );
        drop(temp);
    }

    fn git_available() -> bool {
        Command::new("git")
            .arg("--version")
            .output()
            .is_ok_and(|output| output.status.success())
    }

    fn git(root: &Path, arguments: &[&str]) {
        let result = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(arguments)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    }

    #[test]
    fn git_includes_tracked_ignored_files_and_untracked_files_but_not_secrets() {
        let _operation = operation();
        if !git_available() {
            return;
        }
        let (_temp, project) = fixture();
        git(&project, &["init", "--quiet"]);
        fs::write(project.join(".gitignore"), b"*.log\nignored/\n").unwrap();
        fs::write(project.join("tracked.log"), b"tracked").unwrap();
        fs::write(project.join("ignored.log"), b"ignored").unwrap();
        fs::write(project.join(".env"), b"tracked secret").unwrap();
        fs::write(project.join("deleted.txt"), b"removed").unwrap();
        fs::create_dir(project.join("ignored")).unwrap();
        fs::write(project.join("ignored/file.txt"), b"ignored").unwrap();
        git(
            &project,
            &["add", "-f", "--", "tracked.log", ".env", "deleted.txt"],
        );
        fs::remove_file(project.join("deleted.txt")).unwrap();
        let result = inspect(&project, &[]).unwrap();
        assert_eq!(
            result.mode,
            "Git tracked + untracked, respecting ignore rules"
        );
        assert_eq!(
            result.files,
            [".gitignore", "hello.txt", "tracked.log"].map(PathBuf::from)
        );
        fs::create_dir(project.join("sub")).unwrap();
        fs::write(project.join("sub/only.txt"), b"subproject").unwrap();
        assert_eq!(
            inspect(&project.join("sub"), &[]).unwrap().files,
            vec![PathBuf::from("only.txt")]
        );
    }

    #[test]
    fn empty_projects_and_invalid_settings_create_no_output() {
        let _operation = operation();
        let (temp, project) = fixture();
        let destination = temp.path().join("parts");
        let mut settings = options(&project, &destination);
        settings.part_bytes = 0;
        assert!(pack(&settings).is_err());
        settings.part_bytes = 100;
        settings.compression = 10;
        assert!(pack(&settings).is_err());
        assert!(!destination.exists());
        fs::remove_file(project.join("hello.txt")).unwrap();
        assert!(inspect(&project, &[]).is_err());
        settings.compression = 6;
        assert!(pack(&settings).is_err());
        assert!(!destination.exists());
        fs::write(project.join(".env"), b"secret only").unwrap();
        assert!(inspect(&project, &[]).is_err());
    }

    #[test]
    fn existing_outputs_are_never_overwritten() {
        let _operation = operation();
        let (temp, project) = fixture();
        let destination = temp.path().join("parts");
        pack(&options(&project, &destination)).unwrap();
        fs::write(destination.join("unrelated.txt"), b"preserve").unwrap();
        assert!(pack(&options(&project, &destination)).is_err());
        assert_eq!(
            fs::read(destination.join("unrelated.txt")).unwrap(),
            b"preserve"
        );
        let existing = temp.path().join("existing.zip");
        fs::write(&existing, b"do not overwrite").unwrap();
        assert!(join(&destination.join("manifest.json"), &existing).is_err());
        assert!(pack(&options(&project, &existing)).is_err());
        assert_eq!(fs::read(existing).unwrap(), b"do not overwrite");
    }

    #[test]
    fn output_inside_project_and_parent_aliases_are_rejected() {
        let _operation = operation();
        let (temp, project) = fixture();
        fs::create_dir(project.join("sub")).unwrap();
        for destination in [
            project.join("parts"),
            project.join("sub/../parts"),
            project.join("sub/new/../../parts"),
        ] {
            assert!(pack(&options(&project, &destination)).is_err());
            assert!(!project.join("parts").exists());
        }
        let external = temp.path().join("new/parents/parts");
        pack(&options(&project, &external)).unwrap();
        assert!(external.join("manifest.json").is_file());
    }

    #[test]
    fn malformed_manifests_fail_before_creating_a_join_output() {
        let _operation = operation();
        let (temp, project) = fixture();
        let destination = temp.path().join("parts");
        pack(&options(&project, &destination)).unwrap();
        let path = destination.join("manifest.json");
        let original: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let mut invalid = Vec::new();
        for (field, value) in [
            ("version", json!(2)),
            ("version", json!(true)),
            ("files", json!(0)),
            ("files", json!(-1)),
            ("files", json!(1.0)),
            ("sha256", json!("a".repeat(63))),
            ("sha256", json!("A".repeat(64))),
            ("parts", json!([])),
        ] {
            let mut manifest = original.clone();
            manifest[field] = value;
            invalid.push(manifest);
        }
        for (field, value) in [
            ("name", json!("../project.zip.part000001")),
            ("name", json!("/project.zip.part000001")),
            ("name", json!("C:\\project.zip.part000001")),
            ("name", json!("project.zip.part000002")),
            ("name", json!("project.zip.part1")),
            ("size", json!(0)),
            ("size", json!(-1)),
            ("size", json!(1.0)),
            ("size", json!(true)),
            ("sha256", json!("g".repeat(64))),
        ] {
            let mut manifest = original.clone();
            manifest["parts"][0][field] = value;
            invalid.push(manifest);
        }
        let mut duplicate = original.clone();
        duplicate["parts"]
            .as_array_mut()
            .unwrap()
            .push(original["parts"][0].clone());
        invalid.push(duplicate);
        let mut overflow = original.clone();
        overflow["parts"][0]["size"] = json!(u64::MAX);
        let mut second = original["parts"][0].clone();
        second["name"] = json!("project.zip.part000002");
        overflow["parts"].as_array_mut().unwrap().push(second);
        invalid.push(overflow);
        for manifest in invalid {
            write_manifest(&path, &manifest);
            let rebuilt = temp.path().join("invalid.zip");
            assert!(join(&path, &rebuilt).is_err(), "Accepted {manifest}");
            assert!(!rebuilt.exists());
            assert!(verify(&path).is_err());
        }
        fs::write(&path, b"{broken JSON").unwrap();
        assert!(join(&path, &temp.path().join("invalid.zip")).is_err());
        assert!(!temp.path().join("invalid.zip").exists());
    }

    #[test]
    fn corrupt_missing_and_truncated_parts_leave_no_joined_archive() {
        let _operation = operation();
        let (temp, project) = fixture();
        let destination = temp.path().join("parts");
        let report = pack(&options(&project, &destination)).unwrap();
        let manifest = destination.join("manifest.json");
        let part = destination.join(&report.manifest.parts[0].name);
        let original = fs::read(&part).unwrap();
        let rebuilt = temp.path().join("rebuilt.zip");
        let mut corrupt = original.clone();
        corrupt[0] ^= 1;
        for replacement in [
            Some(corrupt),
            Some(original[..original.len() - 1].to_vec()),
            None,
        ] {
            if let Some(content) = replacement {
                fs::write(&part, content).unwrap();
            } else {
                fs::remove_file(&part).unwrap();
            }
            assert!(verify(&manifest).is_err());
            assert!(join(&manifest, &rebuilt).is_err());
            assert!(!rebuilt.exists());
        }
        fs::write(&part, original).unwrap();
        let mut value: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
        value["sha256"] = json!("0".repeat(64));
        write_manifest(&manifest, &value);
        assert!(join(&manifest, &rebuilt).is_err());
        assert!(!rebuilt.exists());
    }

    #[test]
    fn cancelled_operations_write_nothing_and_cleanup_preserves_unrelated_files() {
        let _operation = operation();
        let (temp, project) = fixture();
        let destination = temp.path().join("parts");
        pack(&options(&project, &destination)).unwrap();
        cancel();
        let cancelled_output = temp.path().join("cancelled");
        assert!(pack(&options(&project, &cancelled_output)).is_err());
        assert!(!cancelled_output.exists());
        let rebuilt = temp.path().join("cancelled.zip");
        assert!(join(&destination.join("manifest.json"), &rebuilt).is_err());
        assert!(!rebuilt.exists());
        assert!(verify(&destination.join("manifest.json")).is_err());
        reset_cancelled();
        // Exercise the same unwind ownership as a cancellation after output
        // creation, including a Windows file handle and a concurrent user's file.
        let partial = temp.path().join("partial");
        let result: Result<()> = (|| {
            let mut created = CreatedOutput::default();
            fs::create_dir(&partial)?;
            created.directories.push(partial.clone());
            let mut target = created.create_file(&partial.join("ours.zip"))?;
            target.write_all(b"partial archive")?;
            fs::write(partial.join("unrelated.txt"), b"keep this")?;
            cancel();
            check_cancelled()?;
            Ok(())
        })();
        assert!(result.is_err());
        assert!(!partial.join("ours.zip").exists());
        assert_eq!(
            fs::read(partial.join("unrelated.txt")).unwrap(),
            b"keep this"
        );
    }

    #[cfg(unix)]
    fn symlink(source: &Path, destination: &Path, _directory: bool) -> std::io::Result<()> {
        std::os::unix::fs::symlink(source, destination)
    }

    #[cfg(windows)]
    fn symlink(source: &Path, destination: &Path, directory: bool) -> std::io::Result<()> {
        if directory {
            std::os::windows::fs::symlink_dir(source, destination)
        } else {
            std::os::windows::fs::symlink_file(source, destination)
        }
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn symlink_aliases_and_dangling_outputs_are_not_followed_or_overwritten() {
        let _operation = operation();
        let (temp, project) = fixture();
        fs::create_dir(project.join("sub")).unwrap();
        let alias = temp.path().join("alias");
        // Windows may require Developer Mode or an elevated symlink privilege.
        if let Err(error) = symlink(&project.join("sub"), &alias, true) {
            #[cfg(windows)]
            if error.kind() == std::io::ErrorKind::PermissionDenied
                || error.raw_os_error() == Some(1314)
            {
                return;
            }
            panic!("Cannot create test symlink: {error}");
        }
        assert!(pack(&options(&project, &alias.join("parts"))).is_err());
        assert!(pack(&options(&project, &alias.join("../parts"))).is_err());
        assert!(!project.join("parts").exists());
        let outside = temp.path().join("outside.txt");
        fs::write(&outside, b"not part of the project").unwrap();
        symlink(&outside, &project.join("linked.txt"), false).unwrap();
        symlink(temp.path(), &project.join("linked-directory"), true).unwrap();
        assert_eq!(
            inspect(&project, &[]).unwrap().files,
            vec![PathBuf::from("hello.txt")]
        );
        let output = temp.path().join("parts");
        let report = pack(&options(&project, &output)).unwrap();
        let dangling = temp.path().join("dangling");
        symlink(&temp.path().join("missing"), &dangling, false).unwrap();
        assert!(pack(&options(&project, &dangling)).is_err());
        assert!(join(&output.join("manifest.json"), &dangling).is_err());
        assert!(
            fs::symlink_metadata(&dangling)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        let part = output.join(&report.manifest.parts[0].name);
        let moved = temp.path().join("moved-part");
        fs::rename(&part, &moved).unwrap();
        symlink(&moved, &part, false).unwrap();
        assert!(join(&output.join("manifest.json"), &temp.path().join("bad.zip")).is_err());
        assert!(!temp.path().join("bad.zip").exists());
    }

    #[cfg(unix)]
    #[test]
    fn unix_executable_permissions_survive_the_zip() {
        use std::os::unix::fs::PermissionsExt;
        let _operation = operation();
        let (temp, project) = fixture();
        fs::set_permissions(project.join("hello.txt"), fs::Permissions::from_mode(0o755)).unwrap();
        let destination = temp.path().join("parts");
        pack(&options(&project, &destination)).unwrap();
        let rebuilt = temp.path().join("permissions.zip");
        join(&destination.join("manifest.json"), &rebuilt).unwrap();
        let mut archive = ZipArchive::new(File::open(rebuilt).unwrap()).unwrap();
        assert_eq!(
            archive.by_name("hello.txt").unwrap().unix_mode().unwrap() & 0o777,
            0o755
        );
    }

    #[cfg(unix)]
    #[test]
    fn failed_pack_removes_its_new_output_and_new_parent_directories() {
        use std::os::unix::ffi::OsStringExt;
        let _operation = operation();
        let (temp, project) = fixture();
        fs::write(
            project.join(OsString::from_vec(vec![b'n', 0xff])),
            b"invalid ZIP name",
        )
        .unwrap();
        let destination = temp.path().join("new/parents/parts");
        assert!(pack(&options(&project, &destination)).is_err());
        assert!(!temp.path().join("new").exists());
        assert!(project.join("hello.txt").exists());
    }

    #[test]
    fn home_expansion_and_sizes_are_portable() {
        let _operation = operation();
        if let Some(home) = dirs::home_dir() {
            assert_eq!(expand_path(Path::new("~")).unwrap(), home);
            assert_eq!(
                expand_path(Path::new("~/project")).unwrap(),
                home.join("project")
            );
        }
        assert_eq!(
            expand_path(Path::new("~someone/project")).unwrap(),
            PathBuf::from("~someone/project")
        );
        assert_eq!(human_size(0), "0.0 B");
        assert_eq!(human_size(1024), "1.0 KiB");
        assert_eq!(human_size(1536), "1.5 KiB");
        assert_eq!(human_size(1024_u64.pow(4)), "1.0 TiB");
    }
}
