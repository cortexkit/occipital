"""Exercises the release file format and checks in scripts/release/assets.py
without building Rust: a small Python stand-in plays ck-occipital."""

import argparse
import contextlib
import hashlib
import io
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
from zipfile import ZipFile

from scripts.release import assets, build_paths


REVISION = "a" * 40
VERSION = "0.1.0"
TARGETS = ("darwin-arm64", "darwin-x64", "linux-x64", "linux-arm64", "windows-x64", "windows-arm64")


class ReleaseAssets(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name)
        self.source = self.root / "source"
        self.source.mkdir()
        (self.source / "THIRD-PARTY-NOTICES.md").write_text("# Third-party notices\n", encoding="utf-8")
        self.built = self.root / "built"
        self.page = self.root / "occipital.md"
        self.page.write_text("# Chat Views\n", encoding="utf-8")

    def pack(self, target):
        if target.startswith("darwin-"):
            return self.pack_app(target=target)
        assets.pack(argparse.Namespace(source=self.source, directory=self.built, target=target))

    def pack_app(self, *extra, target="darwin-arm64"):
        """The app as commons' shared step packs it, but for its signature."""
        self.built.mkdir(parents=True, exist_ok=True)
        contents = "CortexKit.app/Contents"
        with ZipFile(self.built / f"ck-occipital-{target}.zip", "x") as archive:
            archive.writestr("CortexKit.app/", "")
            archive.writestr(f"{contents}/Info.plist", "<plist/>")
            archive.write(self.source / "ck-occipital", f"{contents}/MacOS/ck-occipital")
            archive.write(self.source / "THIRD-PARTY-NOTICES.md", f"{contents}/Resources/THIRD-PARTY-NOTICES.md")
            for name in extra:
                archive.writestr(name, "extra")

    def verify(self, target):
        assets.verify_target(argparse.Namespace(directory=self.built, target=target, revision=REVISION,
                                                version=VERSION))

    def build(self, target, *, version=VERSION, revision=REVISION, manifest_revision=REVISION):
        """A stand-in ck-occipital that answers --version and --manifest as the
        real one does, and checks it runs under its `ckdev-` name."""
        manifest = {"module_id": "occipital", "module_version": version,
                    "provenance": {"build_git_sha": manifest_revision}}
        binary = self.source / "ck-occipital"
        binary.write_text(f'''#!/usr/bin/env python3
import pathlib, sys
path = pathlib.Path(sys.argv[0])
assert path.name == "ckdev-occipital" or path.parts[-4:] == ("CortexKit.app", "Contents", "MacOS", "ck-occipital")
if sys.argv[1] == "--version":
    print("ck-occipital {version} {revision}")
elif sys.argv[1] == "--manifest":
    print({json.dumps(manifest)!r})
elif sys.argv[1] == "--causes":
    sys.stdout.buffer.write({assets.CAUSE_LIST.read_bytes()!r})
else:
    sys.exit(2)
''')
        binary.chmod(0o755)
        self.pack(target)

    def test_a_verified_archive_gets_its_checksum(self):
        self.build("linux-x64")
        self.verify("linux-x64")
        archive = self.built / "ck-occipital-linux-x64.zip"
        digest = hashlib.sha256(archive.read_bytes()).hexdigest()
        self.assertEqual(archive.with_suffix(".zip.sha256").read_text(), f"{digest}  {archive.name}\n")

    def test_the_macos_program_runs_inside_its_app(self):
        for target in ("darwin-arm64", "darwin-x64"):
            with self.subTest(target=target):
                self.build(target)
                self.verify(target)
                archive = self.built / f"ck-occipital-{target}.zip"
                self.assertTrue(archive.with_suffix(".zip.sha256").exists())

    def test_the_macos_archive_holds_the_app_alone_with_its_notices(self):
        self.build("darwin-arm64")
        archive = self.built / "ck-occipital-darwin-arm64.zip"
        archive.unlink()
        self.pack_app("ck-occipital")
        with self.assertRaisesRegex(ValueError, "expected only CortexKit.app"):
            self.verify("darwin-arm64")
        archive.unlink()
        (self.source / "THIRD-PARTY-NOTICES.md").write_text("", encoding="utf-8")
        self.pack_app()
        with self.assertRaisesRegex(ValueError, "with a nonempty ck-occipital and THIRD-PARTY-NOTICES.md"):
            self.verify("darwin-arm64")

    def test_a_binary_reporting_another_release_gets_no_checksum(self):
        cases = {
            "another version": {"version": "0.2.0"},
            "another revision": {"revision": "b" * 40},
            "another manifest revision": {"manifest_revision": "b" * 40},
        }
        for index, (case, wrong) in enumerate(cases.items()):
            with self.subTest(case):
                self.built = self.root / f"built-{index}"
                self.build("linux-x64", **wrong)
                with self.assertRaisesRegex(ValueError, "ck-occipital-linux-x64.zip"):
                    self.verify("linux-x64")
                self.assertEqual(list(self.built.glob("*.sha256")), [])

    def make_inventory(self):
        for target in TARGETS:
            name = "ck-occipital" + (".exe" if target.startswith("windows-") else "")
            path = self.source / name
            path.write_text(f"stand-in for {target}\n")
            path.chmod(0o755)
            self.pack(target)
            archive = self.built / f"ck-occipital-{target}.zip"
            if not target.startswith("darwin-"):
                with ZipFile(archive) as zipped:
                    self.assertEqual(zipped.namelist(), [name, "THIRD-PARTY-NOTICES.md"])
            digest = hashlib.sha256(archive.read_bytes()).hexdigest()
            archive.with_suffix(".zip.sha256").write_text(f"{digest}  {archive.name}\n")

    def assemble(self, output):
        assets.assemble(argparse.Namespace(directory=self.built, output=output, revision=REVISION, page=self.page))

    def test_a_release_holds_every_target_the_page_and_the_manifest(self):
        self.make_inventory()
        release = self.root / "release"
        with patch.dict(os.environ, {"OCCIPITAL_REQUIRES_CORE": ""}):
            with self.assertRaisesRegex(ValueError, "OCCIPITAL_REQUIRES_CORE must be set"):
                self.assemble(release)
        with patch.dict(os.environ, {"OCCIPITAL_REQUIRES_CORE": "1.2.3"}):
            self.assemble(release)
        stores = json.loads(assets.STORES.read_text())
        self.assertEqual(sorted(stores), ["details.db", "display-details.db", "display.db", "notices.db", "store.db"])
        self.assertTrue(all(type(number) is int and number > 0 for number in stores.values()), stores)
        self.assertEqual(json.loads((release / "release-manifest.json").read_text()),
                         {"binaries": {"ck-occipital": {"reports": REVISION}}, "stores": stores,
                         "restore": {"how": "copy", "after": ["prefrontal"]},
                          "requires_core": "1.2.3"})
        # Every target ships, Windows included: six ZIPs and six sidecars.
        self.assertEqual(sorted(p.name for p in release.glob("*.zip")),
                         sorted(f"ck-occipital-{target}.zip" for target in TARGETS))
        self.assertEqual(len(list(release.glob("*.zip.sha256"))), len(TARGETS))
        self.assertEqual((release / assets.CAUSES).read_bytes(), assets.CAUSE_LIST.read_bytes())
        self.assertEqual((release / f"{assets.CAUSES}.sha256").read_bytes(), assets.checksum(assets.CAUSE_LIST))
        # The documentation page, under its release name, with a sidecar that
        # names it so.
        page = release / "module-occipital.md"
        self.assertEqual(page.read_bytes(), self.page.read_bytes())
        digest = hashlib.sha256(page.read_bytes()).hexdigest()
        self.assertEqual((release / "module-occipital.md.sha256").read_text(), f"{digest}  module-occipital.md\n")

    def test_a_finished_release_is_published_only_as_it_was_made(self):
        self.make_inventory()
        release = self.root / "release"

        def check(revision=REVISION, floor="1.2.3"):
            with patch.dict(os.environ, {"OCCIPITAL_REQUIRES_CORE": floor}):
                assets.check_release(argparse.Namespace(directory=release, revision=revision, page=self.page))

        with patch.dict(os.environ, {"OCCIPITAL_REQUIRES_CORE": "1.2.3"}):
            self.assemble(release)
        check()
        for wrong in ({"revision": "b" * 40}, {"floor": "1.2.4"}):
            with self.subTest(wrong), self.assertRaisesRegex(ValueError, "isn't the manifest"):
                check(**wrong)
        text = self.page.read_bytes()
        self.page.write_text("# Another page\n", encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "module-occipital.md: differs"):
            check()
        self.page.write_bytes(text)
        for name in (assets.CAUSES, f"{assets.CAUSES}.sha256"):
            path = release / name
            original = path.read_bytes()
            path.write_bytes(original + b" ")
            with self.subTest(name), self.assertRaisesRegex(ValueError, "causes-occipital.json"):
                check()
            path.write_bytes(original)
        archive = release / "ck-occipital-linux-x64.zip"
        packed = archive.read_bytes()
        archive.write_bytes(packed + b"more")
        with self.assertRaisesRegex(ValueError, "checksum does not match the ZIP"):
            check()
        archive.write_bytes(packed)
        (release / "extra.txt").write_text("extra")
        with self.assertRaisesRegex(ValueError, "unexpected .*extra.txt"):
            check()

    def test_a_tag_takes_the_packages_of_the_one_run_that_made_them(self):
        made = {"event": "workflow_dispatch", "conclusion": "success", "path": ".github/workflows/release.yml@main"}
        runs = {
            1: made,
            2: made | {"conclusion": "failure"},
            3: made | {"event": "push"},
            4: made | {"path": ".github/workflows/other.yml"},
            5: made,
            6: made,
        }

        def found(*artifacts):
            """The run that is named when these runs have packages."""
            listed = [{"expired": expired, "workflow_run": {"id": run, "head_sha": revision}}
                      for run, revision, expired in artifacts]

            def answer(path):
                if "/artifacts?" in path:
                    return {"artifacts": listed}
                return runs[int(path.rpartition("/")[2])]

            printed = io.StringIO()
            with patch.object(assets, "github", answer), patch.dict(os.environ, {"GITHUB_REPOSITORY": "o/r"}):
                with contextlib.redirect_stdout(printed):
                    assets.tested_run(argparse.Namespace(revision=REVISION))
            return printed.getvalue().strip()

        others = [(2, REVISION, False), (3, REVISION, False), (4, REVISION, False), (5, "b" * 40, False),
                  (6, REVISION, True)]
        self.assertEqual(found((1, REVISION, False), *others), "1")
        with self.assertRaisesRegex(ValueError, "no finished run made packages"):
            found(*others)
        with self.assertRaisesRegex(ValueError, r"runs \[1, 5\] all made packages"):
            found((1, REVISION, False), (5, REVISION, False))

    def test_assembly_refuses_an_empty_page(self):
        self.make_inventory()
        self.page.write_text("\n", encoding="utf-8")
        with patch.dict(os.environ, {"OCCIPITAL_REQUIRES_CORE": "1.2.3"}):
            with self.assertRaisesRegex(ValueError, "documentation page is empty"):
                self.assemble(self.root / "release")

    def test_assembly_refuses_a_corrupt_or_missing_file(self):
        self.make_inventory()
        (self.built / "ck-occipital-windows-arm64.zip").write_bytes(b"not the archived binary")
        with patch.dict(os.environ, {"OCCIPITAL_REQUIRES_CORE": "1.2.3"}):
            with self.assertRaisesRegex(ValueError, "ck-occipital-windows-arm64.zip.sha256: checksum does not match"):
                self.assemble(self.root / "release")
        self.built = self.root / "built-missing"
        self.make_inventory()
        (self.built / "ck-occipital-linux-arm64.zip.sha256").unlink()
        with patch.dict(os.environ, {"OCCIPITAL_REQUIRES_CORE": "1.2.3"}):
            with self.assertRaisesRegex(ValueError, "wrong asset inventory: missing .*linux-arm64"):
                self.assemble(self.root / "release-missing")

    # `readelf --wide` output for a binary built against glibc 2.28, as the
    # release builds ck-occipital: its needs, and a version it defines itself.
    DYNAMIC = """
 Tag        Type                         Name/Value
 0x0000000000000001 (NEEDED)             Shared library: [libm.so.6]
 0x0000000000000001 (NEEDED)             Shared library: [libpthread.so.0]
 0x0000000000000001 (NEEDED)             Shared library: [libc.so.6]
 0x0000000000000001 (NEEDED)             Shared library: [libdl.so.2]
 0x0000000000000001 (NEEDED)             Shared library: [ld-linux-x86-64.so.2]
"""
    VERSION_INFO = """
Version definition section '.gnu.version_d' contains 1 entry:
  000000: Rev: 1  Flags: BASE  Index: 1  Cnt: 1  Name: ck-occipital
Version needs section '.gnu.version_r' contains 2 entries:
 0x0000: Version: 1  File: libc.so.6  Cnt: 3
  0x0010:   Name: GLIBC_2.17  Flags: none  Version: 4
  0x0020:   Name: GLIBC_2.28  Flags: none  Version: 3
  0x0030:   Name: GLIBC_2.2.5  Flags: none  Version: 2
 0x0040: Version: 1  File: ld-linux-x86-64.so.2  Cnt: 1
  0x0050:   Name: GLIBC_2.3  Flags: none  Version: 5
"""

    def test_a_linux_binary_built_for_the_floor_passes(self):
        libraries, needs = assets.linux_requirements(self.DYNAMIC, self.VERSION_INFO)
        self.assertEqual(libraries, ["libm.so.6", "libpthread.so.0", "libc.so.6", "libdl.so.2",
                                     "ld-linux-x86-64.so.2"])
        self.assertEqual(max(version for _, version in needs), (2, 28))
        self.assertEqual(assets.linux_problems(libraries, needs), [])

    def test_a_linux_binary_above_the_floor_or_loading_a_cpp_library_is_refused(self):
        cases = {
            # The runner's own glibc, as a plain `cargo build` on it links.
            "newer glibc": ("", "GLIBC_2.28", "GLIBC_2.29", "needs GLIBC_2.29, above GLIBC_2.28"),
            # The video decoder's C++ runtime loaded rather than linked in.
            "libstdc++": ("libstdc++.so.6", "GLIBC_2.28", "GLIBCXX_3.4.21", "loads libstdc++.so.6"),
        }
        for case, (library, before, after, problem) in cases.items():
            with self.subTest(case):
                dynamic = self.DYNAMIC
                if library:
                    dynamic += f" 0x0000000000000001 (NEEDED)             Shared library: [{library}]\n"
                version_info = self.VERSION_INFO.replace(before, after)
                libraries, needs = assets.linux_requirements(dynamic, version_info)
                self.assertIn(problem, assets.linux_problems(libraries, needs))

    @staticmethod
    def windows_binary(imports):
        """A minimal 64-bit PE file importing `imports`, each `(name, delayed)`
        or `(name, delayed, relative)`: one section at address 0x1000 holding
        the import descriptors at its start, the delay-load descriptors at
        0x200 and the names from 0x400. A delay-load descriptor that isn't
        relative names its DLL by virtual address, as old linkers wrote it, so
        the image base is one a 32-bit address can hold."""
        image_base, section_rva, raw = 0x40_0000, 0x1000, 0x200
        section = bytearray(0x1000)
        normal = [entry for entry in imports if not entry[1]]
        delayed = [entry for entry in imports if entry[1]]
        name_at = 0x400

        def name(text):
            nonlocal name_at
            start = name_at
            section[start:start + len(text) + 1] = text.encode("ascii") + b"\0"
            name_at += len(text) + 1
            return section_rva + start

        for index, (dll, *_rest) in enumerate(normal):
            section[20 * index + 12:20 * index + 16] = name(dll).to_bytes(4, "little")
            section[20 * index + 16:20 * index + 20] = (section_rva + 0x800).to_bytes(4, "little")
        for index, (dll, _, *relative) in enumerate(delayed):
            entry = 0x200 + 32 * index
            relative = relative[0] if relative else True
            address = name(dll) + (0 if relative else image_base)
            section[entry:entry + 4] = (1 if relative else 0).to_bytes(4, "little")
            section[entry + 4:entry + 8] = address.to_bytes(4, "little")
        header = bytearray(raw)
        header[0:2] = b"MZ"
        header[0x3C:0x40] = (0x40).to_bytes(4, "little")
        header[0x40:0x44] = b"PE\0\0"
        header[0x44:0x46] = (0x8664).to_bytes(2, "little")
        header[0x46:0x48] = (1).to_bytes(2, "little")
        header[0x54:0x56] = (240).to_bytes(2, "little")
        optional = 0x58
        header[optional:optional + 2] = (0x20B).to_bytes(2, "little")
        header[optional + 24:optional + 32] = image_base.to_bytes(8, "little")
        header[optional + 108:optional + 112] = (16).to_bytes(4, "little")
        if normal:
            header[optional + 120:optional + 124] = section_rva.to_bytes(4, "little")
        if delayed:
            header[optional + 216:optional + 220] = (section_rva + 0x200).to_bytes(4, "little")
        table = optional + 240
        header[table:table + 6] = b".idata"
        header[table + 8:table + 12] = len(section).to_bytes(4, "little")
        header[table + 12:table + 16] = section_rva.to_bytes(4, "little")
        header[table + 16:table + 20] = len(section).to_bytes(4, "little")
        header[table + 20:table + 24] = raw.to_bytes(4, "little")
        return bytes(header + section)

    def test_a_windows_binary_with_a_static_runtime_passes(self):
        imports = [("KERNEL32.dll", False), ("api-ms-win-crt-runtime-l1-1-0.dll", False),
                   ("ucrtbase.dll", False), ("bcrypt.dll", True), ("msvcrt.dll", True, False)]
        found = assets.pe_imports(self.windows_binary(imports))
        self.assertEqual(found, [("KERNEL32.dll", False), ("api-ms-win-crt-runtime-l1-1-0.dll", False),
                                 ("ucrtbase.dll", False), ("bcrypt.dll", True), ("msvcrt.dll", True)])
        self.assertEqual(assets.windows_problems(found), [])

    def test_a_windows_binary_loading_the_visual_cpp_runtime_is_refused(self):
        cases = {
            # A plain MSVC build, which links the runtime dynamically.
            "imported": (("VCRUNTIME140.dll", False), "loads VCRUNTIME140.dll"),
            # The video decoder's C++ runtime, delay-loaded.
            "delay-loaded": (("MSVCP140.dll", True), "delay-loads MSVCP140.dll"),
            # The same, as an old linker wrote it, by virtual address.
            "by address": (("vcruntime140_1.dll", True, False), "delay-loads vcruntime140_1.dll"),
            "debug runtime": (("ucrtbased.dll", False), "loads ucrtbased.dll"),
        }
        for case, (dll, problem) in cases.items():
            with self.subTest(case):
                binary = self.windows_binary([("KERNEL32.dll", False), dll])
                self.assertEqual(assets.windows_problems(assets.pe_imports(binary)), [problem])
                path = self.root / f"{case}.exe"
                path.write_bytes(binary)
                with self.assertRaisesRegex(ValueError, problem):
                    assets.check_windows(argparse.Namespace(binary=path))

    def test_a_file_that_is_not_a_windows_binary_is_refused(self):
        with self.assertRaisesRegex(ValueError, "not a PE file"):
            assets.pe_imports(b"\x7fELF" + bytes(60))

    def test_a_non_windows_archive_must_hold_an_executable(self):
        binary = self.source / "ck-occipital"
        binary.write_text("not executable\n")
        binary.chmod(0o644)
        self.pack("linux-x64")
        with self.assertRaisesRegex(ValueError, "must be a regular executable"):
            self.verify("linux-x64")

    def test_an_archive_must_hold_its_notices_and_nothing_else(self):
        archive = self.built / "ck-occipital-linux-x64.zip"
        notices = self.source / "THIRD-PARTY-NOTICES.md"
        notices.write_text("", encoding="utf-8")
        self.build("linux-x64")
        with self.assertRaisesRegex(ValueError, "expected only a nonempty ck-occipital and THIRD-PARTY-NOTICES.md"):
            self.verify("linux-x64")
        archive.unlink()
        notices.write_text("# Third-party notices\n", encoding="utf-8")
        self.pack("linux-x64")
        with ZipFile(archive, "a") as zipped:
            zipped.writestr("extra.txt", "extra")
        with self.assertRaisesRegex(ValueError, "expected only"):
            self.verify("linux-x64")
        archive.unlink()
        notices.unlink()
        with self.assertRaises(FileNotFoundError):
            self.pack("linux-x64")


class BuildPaths(unittest.TestCase):
    def test_the_checkout_and_cargos_folder_are_renamed(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = Path(scratch).resolve() / "checkout"
            # Cargo's folder can lie inside the checkout and may not exist yet.
            home = root / "cargo-home"
            renames = build_paths.folders(root, "/toolchain", {"CARGO_HOME": str(home)})
        header, value = build_paths.config("some-target", renames).splitlines()
        self.assertEqual(header, "[target.some-target]")
        flags = json.loads(value.removeprefix("rustflags = "))
        self.assertIn(f"--remap-path-prefix={root}=/occipital", flags)
        self.assertTrue(any(flag.endswith("toolchain=/rust") for flag in flags), flags)
        self.assertEqual(flags[-1], f"--remap-path-prefix={home}=/cargo".replace("\\", "/"))

    def test_a_windows_folder_is_found_with_either_separator(self):
        renames = {r"C:\Users\builder\.cargo": "/cargo", "C:/Users/builder/.cargo": "/cargo"}
        for text in (rb"x C:\Users\builder\.cargo\registry", b"x c:/users/builder/.cargo/registry"):
            with self.subTest(text=text):
                self.assertEqual(len(build_paths.remaining(text, renames)), 1)
        self.assertEqual(build_paths.remaining(b"/cargo/registry /occipital/crates", renames), [])


if __name__ == "__main__":
    unittest.main()
