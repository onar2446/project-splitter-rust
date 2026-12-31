"""Cross-language checks. Run after cargo build:
python -B -m unittest discover -s tests -p test_compat.py -v
Set RUST_SPLITTER_EXE or PY_SPLITTER_PATH to override the binaries under test.
"""

import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
import zipfile

ROOT = Path(__file__).resolve().parents[1]
EXE = Path(os.environ.get("RUST_SPLITTER_EXE", ROOT / "target" / "debug" / ("project-splitter.exe" if os.name == "nt" else "project-splitter")))
PYTHON_SCRIPT = Path(os.environ.get("PY_SPLITTER_PATH", Path.home() / "Desktop" / "project_splitter.py"))


class CompatibilityTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory(prefix="splitter-compat-")
        self.addCleanup(temporary.cleanup)
        self.base = Path(temporary.name)
        self.project = self.base / "مشروع بمسافة"
        self.project.mkdir()
        self.contents = {"main.py": b"print('hello')\n", "src/ملف.bin": bytes(range(256)) * 16, ".env.example": b"TOKEN=example\n", "empty.txt": b""}
        for name, data in self.contents.items():
            path = self.project / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)
        for name in (".env", ".env.production", "secret.pem", "node_modules/package.js", ".DS_Store", "Thumbs.db"):
            path = self.project / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(b"excluded")

    def run_cli(self, *args, python=False, ok=True, input=None):
        command = [sys.executable, "-B", str(PYTHON_SCRIPT)] if python else [str(EXE)]
        result = subprocess.run(command + [str(arg) for arg in args], capture_output=True, encoding="utf-8", errors="replace", input=input, timeout=15)
        if ok:
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        else:
            self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertNotIn("\x1b", result.stdout + result.stderr)
        return result

    def assert_zip(self, path, expected=None):
        with zipfile.ZipFile(path) as archive:
            self.assertIsNone(archive.testzip())
            self.assertEqual({name: archive.read(name) for name in archive.namelist()}, self.contents if expected is None else expected)

    def run_git(self, root, *args):
        result = subprocess.run(
            ["git", "-c", "core.autocrlf=false", "-c", "user.name=Splitter Tests",
             "-c", "user.email=splitter-tests@example.invalid", "-c", "commit.gpgsign=false",
             "-C", str(root), *map(str, args)],
            capture_output=True, encoding="utf-8", errors="replace", timeout=15,
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        return result

    def write_files(self, root, contents):
        for name, data in contents.items():
            path = root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)

    def make_git_repository(self, name, contents):
        root = self.base / name
        root.mkdir()
        self.run_git(root, "init")
        self.write_files(root, contents)
        self.run_git(root, "add", "--force", ".")
        self.run_git(root, "commit", "-m", "Local test fixture")
        return root

    def assert_selection_and_archive(self, expected, output_name, *options):
        result = self.run_cli("preview", self.project, "--list", *options)
        listed = [match.group(1).replace("\\", "/") for line in result.stdout.splitlines()
                  if (match := re.fullmatch(r"\s*\d+(?:\.\d+)? (?:B|KiB|MiB|GiB|TiB)  (.+)", line))]
        self.assertCountEqual(listed, expected.keys(), result.stdout)
        self.assertIn(f"Selected {len(expected)} files", result.stdout)
        parts = self.base / f"{output_name}-parts"
        self.run_cli("pack", self.project, "-o", parts, *options)
        output = self.base / f"{output_name}.zip"
        self.run_cli("join", parts / "manifest.json", "-o", output)
        self.assert_zip(output, expected)
        return listed

    def make_uninitialized_submodule(self):
        source = self.make_git_repository("uninitialized-source", {"module.txt": b"module"})
        self.run_git(self.project, "init")
        self.run_git(self.project, "-c", "protocol.file.allow=always", "submodule", "add",
                     source, "vendor/missing")
        self.run_git(self.project, "add", ".")
        self.run_git(self.project, "commit", "-m", "Parent with submodule")
        self.run_git(self.project, "submodule", "deinit", "--force", "--", "vendor/missing")

    @unittest.skipUnless(PYTHON_SCRIPT.is_file(), "Optional external Python implementation not supplied")
    def test_cross_language_archives_both_directions(self):
        for producer_python in (False, True):
            for level in (0, 1, 9):
                with self.subTest(producer_python=producer_python, level=level):
                    parts = self.base / f"parts-{producer_python}-{level}"
                    self.run_cli("pack", self.project, "-o", parts, "--compression", level, "--part-mib", "1", python=producer_python)
                    manifest = parts / "manifest.json"
                    self.run_cli("verify", manifest, python=not producer_python)
                    output = self.base / f"rebuilt-{producer_python}-{level}.zip"
                    self.run_cli("join", manifest, "-o", output, python=not producer_python)
                    self.assert_zip(output)
                    payload = json.loads(manifest.read_text(encoding="utf-8"))
                    self.assertEqual(payload["version"], 1)
                    self.assertTrue(all(part["size"] <= 1024 * 1024 for part in payload["parts"]))

    def test_multipart_damage_missing_order_and_path_validation(self):
        (self.project / "large.bin").write_bytes(bytes(range(256)) * (2 * 1024 * 1024 // 256 + 1))
        parts = self.base / "parts"
        self.run_cli("pack", self.project, "-o", parts, "--compression", "0", "--part-mib", "1")
        manifest = parts / "manifest.json"
        original = json.loads(manifest.read_text(encoding="utf-8"))
        self.assertGreaterEqual(len(original["parts"]), 3)
        if PYTHON_SCRIPT.is_file():
            self.run_cli("verify", manifest, python=True)
        output = self.base / "bad.zip"
        part = parts / original["parts"][0]["name"]
        data = part.read_bytes()
        for altered in (b"X" + data[1:], data[:-1], data + b"X", None):
            with self.subTest(altered_size=None if altered is None else len(altered)):
                if altered is None:
                    part.unlink()
                else:
                    part.write_bytes(altered)
                self.run_cli("verify", manifest, ok=False)
                self.run_cli("join", manifest, "-o", output, ok=False)
                self.assertFalse(output.exists())
        part.write_bytes(data)
        for name in ("../outside", "C:\\outside", "project.zip.part000002"):
            payload = json.loads(json.dumps(original))
            payload["parts"][0]["name"] = name
            manifest.write_text(json.dumps(payload), encoding="utf-8")
            self.run_cli("join", manifest, "-o", output, ok=False)
            self.assertFalse(output.exists())
        original["sha256"] = "0" * 64
        manifest.write_text(json.dumps(original), encoding="utf-8")
        self.run_cli("join", manifest, "-o", output, ok=False)
        self.assertFalse(output.exists())

    def test_preview_exclusion_no_overwrite_and_invalid_options(self):
        before = {p.relative_to(self.project): p.read_bytes() for p in self.project.rglob("*") if p.is_file()}
        result = self.run_cli("preview", self.project, "--list", "--exclude", "src/*")
        self.assertIn("Selected 3 files", result.stdout)
        self.assertNotIn("ملف.bin", result.stdout)
        for flag, value in (("--part-mib", "0"), ("--compression", "10")):
            self.run_cli("pack", self.project, "-o", self.base / "invalid", flag, value, ok=False)
            self.assertFalse((self.base / "invalid").exists())
        self.run_cli("pack", self.project, "-o", self.project / "nested", ok=False)
        self.assertFalse((self.project / "nested").exists())
        parts = self.base / "parts"
        self.run_cli("pack", self.project, "-o", parts)
        manifest = parts / "manifest.json"
        manifest_bytes = manifest.read_bytes()
        self.run_cli("pack", self.project, "-o", parts, ok=False)
        self.assertEqual(manifest.read_bytes(), manifest_bytes)
        output = self.base / "existing.zip"
        output.write_bytes(b"keep")
        self.run_cli("join", manifest, "-o", output, ok=False)
        self.assertEqual(output.read_bytes(), b"keep")
        self.assertEqual(before, {p.relative_to(self.project): p.read_bytes() for p in self.project.rglob("*") if p.is_file()})

    @unittest.skipUnless(shutil.which("git"), "Git not installed")
    def test_git_tracking_and_subdirectory_rules(self):
        def git(*args):
            subprocess.run(["git", "-C", str(self.project), *args], check=True, capture_output=True)
        git("init")
        (self.project / "tracked.log").write_bytes(b"tracked")
        git("add", "tracked.log", ".env")
        (self.project / ".gitignore").write_bytes(b"*.log\n")
        (self.project / "ignored.log").write_bytes(b"ignored")
        result = self.run_cli("preview", self.project, "--list")
        self.assertIn("tracked.log", result.stdout)
        self.assertNotIn("ignored.log", result.stdout)
        self.assertNotIn(".env.production", result.stdout)
        child = self.run_cli("preview", self.project / "src", "--list")
        self.assertIn("ملف.bin", child.stdout)
        self.assertIn("Selected 1 files", child.stdout)

    @unittest.skipUnless(shutil.which("git"), "Git not installed")
    def test_directory_exclude_matches_before_and_after_git_init(self):
        self.write_files(self.project, {
            "build/generated.txt": b"excluded root directory",
            "build/deep/nested.txt": b"excluded descendant",
            "src/build/deep/generated.txt": b"nested build does not match top-level pattern",
            "src/rebuild/keep.txt": b"not the build directory",
        })
        expected = {**self.contents,
                    "src/build/deep/generated.txt": b"nested build does not match top-level pattern",
                    "src/rebuild/keep.txt": b"not the build directory"}
        before = self.assert_selection_and_archive(expected, "filesystem-build", "--exclude", "build")
        self.run_git(self.project, "init")
        self.run_git(self.project, "add", ".")
        after = self.assert_selection_and_archive(expected, "git-build", "--exclude", "build")
        self.assertCountEqual(before, after)

    @unittest.skipUnless(shutil.which("git"), "Git not installed")
    def test_ancestor_excludes_apply_to_tracked_and_untracked_nested_files(self):
        self.run_git(self.project, "init")
        tracked = {
            "artifacts/generated-release/deep/tracked.txt": b"excluded wildcard ancestor",
            "vendor/cache/deep/tracked.txt": b"excluded exact ancestor",
            "artifacts/kept/tracked.txt": b"kept tracked",
        }
        self.write_files(self.project, tracked)
        self.run_git(self.project, "add", ".")
        self.write_files(self.project, {
            "artifacts/generated-release/deep/untracked.txt": b"excluded beside tracked",
            "artifacts/generated-debug/new/deep/untracked.txt": b"excluded untracked tree",
            "vendor/cache/new/deep/untracked.txt": b"excluded exact ancestor",
            "artifacts/kept/untracked.txt": b"kept untracked",
        })
        expected = {**self.contents,
                    "artifacts/kept/tracked.txt": b"kept tracked",
                    "artifacts/kept/untracked.txt": b"kept untracked"}
        self.assert_selection_and_archive(
            expected, "ancestor-excludes", "--exclude", "artifacts/generated-*", "--exclude", "vendor/cache",
        )

    @unittest.skipUnless(shutil.which("git"), "Git not installed")
    def test_initialized_submodules_recurse_with_ignores_excludes_and_secret_filters(self):
        leaf_files = {
            ".gitignore": b"*.log\nignored/\n",
            "leaf.txt": b"nested submodule content",
            "tracked.log": b"tracked despite ignore rule",
            ".env.example": b"LEAF=example\n",
            ".env": b"excluded leaf secret",
            ".env.production": b"excluded leaf production secret",
            "secret.pem": b"excluded leaf key",
            "drop/deep/tracked.txt": b"excluded by top-level leaf path",
        }
        leaf_source = self.make_git_repository("leaf-source", leaf_files)
        module_files = {
            ".gitignore": b"*.log\nignored/\n",
            "module.txt": b"submodule content",
            "tracked.log": b"tracked despite ignore rule",
            ".env.example": b"MODULE=example\n",
            ".env": b"excluded module secret",
            ".env.production": b"excluded module production secret",
            "secret.pem": b"excluded module key",
            "drop/deep/tracked.txt": b"excluded by top-level module path",
        }
        module_source = self.make_git_repository("module-source", module_files)
        self.run_git(module_source, "-c", "protocol.file.allow=always", "submodule", "add",
                     leaf_source, "nested/leaf")
        self.run_git(module_source, "commit", "-am", "Add nested submodule")
        self.run_git(self.project, "init")
        self.run_git(self.project, "-c", "protocol.file.allow=always", "submodule", "add",
                     module_source, "vendor/module")
        self.run_git(self.project, "-c", "protocol.file.allow=always", "submodule", "update", "--init", "--recursive")
        self.run_git(self.project, "add", ".")
        module = self.project / "vendor/module"
        leaf = module / "nested/leaf"
        for root in (module, leaf):
            self.write_files(root, {
                "untracked.txt": b"included untracked content",
                "ignored.log": b"excluded by repository ignore rule",
                "ignored/deep/file.txt": b"excluded ignored directory",
                "drop/deep/untracked.txt": b"excluded by top-level custom rule",
            })
        expected = {**self.contents, ".gitmodules": (self.project / ".gitmodules").read_bytes()}
        for prefix, root, files in (("vendor/module", module, module_files),
                                    ("vendor/module/nested/leaf", leaf, leaf_files)):
            expected.update({f"{prefix}/{name}": files[name]
                             for name in (".gitignore", "tracked.log", ".env.example")})
            expected[f"{prefix}/untracked.txt"] = b"included untracked content"
        expected["vendor/module/module.txt"] = module_files["module.txt"]
        expected["vendor/module/.gitmodules"] = (module / ".gitmodules").read_bytes()
        expected["vendor/module/nested/leaf/leaf.txt"] = leaf_files["leaf.txt"]
        self.assert_selection_and_archive(
            expected, "recursive-submodules", "--exclude", "vendor/module/drop",
            "--exclude", "vendor/module/nested/leaf/drop",
        )

    @unittest.skipUnless(shutil.which("git"), "Git not installed")
    def test_included_uninitialized_submodule_errors_without_pack_output(self):
        self.make_uninitialized_submodule()
        parts = self.base / "uninitialized-parts"
        for command in (("preview", self.project, "--list"), ("pack", self.project, "-o", parts)):
            with self.subTest(command=command[0]):
                result = self.run_cli(*command, ok=False)
                error = (result.stdout + result.stderr).replace("\\", "/")
                self.assertRegex(error, r"(?i)submodule")
                self.assertRegex(error, r"(?i)(uninitiali[sz]ed|not initiali[sz]ed|initiali[sz]e)")
                self.assertIn("vendor/missing", error)
                self.assertFalse(parts.exists())

    @unittest.skipUnless(shutil.which("git"), "Git not installed")
    def test_excluded_uninitialized_submodule_is_skipped(self):
        self.make_uninitialized_submodule()
        expected = {**self.contents, ".gitmodules": (self.project / ".gitmodules").read_bytes()}
        for index, pattern in enumerate(("vendor/missing", "vendor")):
            with self.subTest(pattern=pattern):
                self.assert_selection_and_archive(expected, f"excluded-submodule-{index}", "--exclude", pattern)

    def test_interactive_number_fallback_end_to_end(self):
        output = self.base / "interactive-parts"
        answers = f"2\n{self.project}\n{output}\n\n\n3\n{output / 'manifest.json'}\n4\n{output / 'manifest.json'}\n{self.base / 'interactive.zip'}\n0\n"
        result = self.run_cli(input=answers)
        self.assertIn("All SHA-256 checksums match", result.stdout)
        self.assert_zip(self.base / "interactive.zip")


if __name__ == "__main__":
    unittest.main()
