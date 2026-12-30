"""Packs and verifies ck-occipital's release files on the release runners.

Each target's file is a ZIP holding only the binary and the license texts of
everything in it (`THIRD-PARTY-NOTICES.md`), with a `.zip.sha256` sidecar. The
macOS one holds them inside an app, which commons' shared `macos-module-app`
step makes, signs and checks.
`ck setup` installs from them and reads `release-manifest.json` for the core
floor, the databases and the revision each binary reports. The release also
carries the module's documentation page, `module-occipital.md`, with its own
`.sha256` sidecar: the documentation site takes each module's page from its
newest release.
"""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import stat
import subprocess
import tempfile
from zipfile import ZIP_DEFLATED, BadZipFile, ZipFile


BINARY = "ck-occipital"
# The license texts of everything in the binary, written by the shared
# third-party-notices step of the release workflow before packing.
NOTICES = "THIRD-PARTY-NOTICES.md"
MODULE_ID = "occipital"
# The app in the macOS ZIP. macOS shows its name when it asks the person
# something; several modules share it.
APP = "CortexKit.app"
APP_BINARY = f"{APP}/Contents/MacOS/{BINARY}"
APP_NOTICES = f"{APP}/Contents/Resources/{NOTICES}"
TARGETS = ("darwin-arm64", "darwin-x64", "linux-x64", "linux-arm64", "windows-x64", "windows-arm64")
TRIPLET = r"(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)"
# Each database and its format number, which a module test ties to the migrations.
STORES = Path(__file__).resolve().parents[2] / "crates/occipital-module/release-stores.json"
FLOOR_VARIABLE = "OCCIPITAL_REQUIRES_CORE"
PAGE = f"module-{MODULE_ID}.md"
MANIFEST = "release-manifest.json"
# What a release holds beside the ZIPs and their sidecars.
CAUSES = f"causes-{MODULE_ID}.json"
CAUSE_LIST = STORES.with_name(CAUSES)
BESIDE = {PAGE, f"{PAGE}.sha256", MANIFEST, CAUSES, f"{CAUSES}.sha256"}
# The workflow whose runs make the packages.
WORKFLOW = ".github/workflows/release.yml"
# The oldest glibc a Linux binary may need: core's floor, so CortexKit runs on
# the same older distributions everywhere.
GLIBC_FLOOR = (2, 28)
# The shared libraries a Linux binary may load. The video decoder is C++, and
# its runtime must be linked in, never loaded: a `libstdc++` or `libc++` here
# would tie the binary to the build machine's C++ library.
LINUX_LIBRARIES = frozenset({
    "libc.so.6", "libm.so.6", "libpthread.so.0", "libdl.so.2", "librt.so.1", "libgcc_s.so.1",
    "ld-linux-x86-64.so.2", "ld-linux-aarch64.so.1",
})
# The Visual C++ runtime DLLs a Windows binary must not load, directly or
# delay-loaded: a clean Windows install lacks them, and the binary would stop
# before `main`. The C runtime is linked in statically instead (see
# `.cargo/config.toml`). The Universal CRT (`api-ms-win-crt-*`, `ucrtbase.dll`)
# ships with Windows 10 and later and stays allowed; its debug build doesn't.
WINDOWS_RUNTIME = re.compile(
    r"(?:vcruntime|msvcp|msvcr|concrt|vcomp|vccorlib)[0-9][^.]*\.dll|ucrtbased\.dll", re.I
)


def archive_path(directory, target):
    return directory / f"{BINARY}-{target}.zip"


def member_name(target):
    return f"{BINARY}.exe" if target.startswith("windows-") else BINARY


def pack(args):
    name = member_name(args.target)
    args.directory.mkdir(parents=True, exist_ok=True)
    with ZipFile(archive_path(args.directory, args.target), "x", ZIP_DEFLATED) as archive:
        archive.write(args.source / name, arcname=name)
        archive.write(args.source / NOTICES, arcname=NOTICES)


def checksum(path, name=None):
    """The sidecar line for `path`, naming it `name` (its own name by default)."""
    digest = hashlib.sha256()
    with path.open("rb") as source:
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(chunk)
    return f"{digest.hexdigest()}  {name or path.name}\n".encode("ascii")


def archive_member(archive, target):
    entries = archive.infolist()
    if target.startswith("darwin-"):
        # The shared step has checked every other file of the app on the Mac.
        expected = APP_BINARY
        needed = [entry for entry in entries if entry.filename in (APP_BINARY, APP_NOTICES)]
        beside = [entry.filename for entry in entries if not entry.filename.startswith(f"{APP}/")]
        if beside or len(needed) != 2 or not all(entry.file_size for entry in needed):
            raise ValueError(f"{archive.filename}: expected only {APP}, with a nonempty {BINARY} and {NOTICES}")
        entries = sorted(needed, key=lambda entry: entry.filename != APP_BINARY)
    else:
        expected = member_name(target)
        if [entry.filename for entry in entries] != [expected, NOTICES] or not all(entry.file_size for entry in entries):
            raise ValueError(f"{archive.filename}: expected only a nonempty {expected} and {NOTICES} at the ZIP root")
    if not target.startswith("windows-"):
        mode = entries[0].external_attr >> 16
        if not stat.S_ISREG(mode) or not mode & stat.S_IXUSR:
            raise ValueError(f"{archive.filename}: {expected} must be a regular executable")
    return entries[0]


def probe(path, flag):
    return subprocess.check_output([str(path), flag], text=True, timeout=15).strip()


def verify_target(args):
    """Runs the archived bytes and checks they report this release, then writes
    the ZIP's checksum. Only a verified ZIP gets a sidecar."""
    validate_revision(args.revision)
    path = archive_path(args.directory, args.target)
    with tempfile.TemporaryDirectory() as scratch, ZipFile(path) as archive:
        member = archive_member(archive, args.target)
        if args.target.startswith("darwin-"):
            # Its signature covers the whole app, so macOS ends the program at
            # once when it runs from anywhere else or under another name.
            archive.extractall(scratch)
            executable = Path(scratch) / APP_BINARY
        else:
            # The `ck-` names are kept for installed programs, so the archived
            # bytes run under a `ckdev-` name.
            executable = Path(scratch) / f"ckdev-{member.filename.removeprefix('ck-')}"
            with archive.open(member) as source, executable.open("xb") as destination:
                shutil.copyfileobj(source, destination)
        executable.chmod(0o755)
        version = probe(executable, "--version")
        if version != f"{BINARY} {args.version} {args.revision}":
            raise ValueError(f"{path}: unexpected --version for {args.version} at {args.revision}: {version!r}")
        manifest = json.loads(probe(executable, "--manifest"))
        if manifest.get("module_id") != MODULE_ID or manifest.get("module_version") != args.version:
            raise ValueError(f"{path}: --manifest must declare {MODULE_ID} {args.version}")
        revision = manifest.get("provenance", {}).get("build_git_sha")
        if revision != args.revision:
            raise ValueError(f"{path}: --manifest reports {revision!r}, expected {args.revision}")
        if subprocess.check_output([str(executable), "--causes"], timeout=15) != CAUSE_LIST.read_bytes():
            raise ValueError(f"{path}: --causes differs from {CAUSES}")
        print(f"{path.name}: {version}")
    path.with_suffix(".zip.sha256").write_bytes(checksum(path))


def linux_requirements(dynamic, version_info):
    """What a Linux binary needs at run time, from `readelf --wide --dynamic`
    and `readelf --wide --version-info`: the libraries it loads, and each
    symbol version it needs from them as `(library prefix, version tuple)`.
    Version definitions describe what the binary exports and are skipped:
    their lines put `Flags:` before `Name:`."""
    libraries = re.findall(r"\(NEEDED\)\s+Shared library: \[([^\]]+)\]", dynamic)
    needs = [
        (prefix, tuple(int(part) for part in version.split(".")))
        for prefix, version in re.findall(
            r"^\s*0x[0-9a-f]+:\s+Name: ([A-Z]+)_([0-9]+(?:\.[0-9]+)+)\s+Flags:", version_info, re.M
        )
    ]
    return libraries, needs


def linux_problems(libraries, needs):
    """Why a Linux binary with these needs breaks the release's rules, if it does."""
    problems = [f"loads {library}" for library in libraries if library not in LINUX_LIBRARIES]
    floor = ".".join(map(str, GLIBC_FLOOR))
    for prefix, version in needs:
        name = f"{prefix}_{'.'.join(map(str, version))}"
        if prefix != "GLIBC":
            problems.append(f"needs {name}")
        elif version > GLIBC_FLOOR:
            problems.append(f"needs {name}, above GLIBC_{floor}")
    return sorted(set(problems))


def check_linux(args):
    """Refuses a Linux binary that needs a newer glibc than the floor or loads
    a library outside the list, and prints what it needs."""
    readelf = lambda flag: subprocess.check_output(
        ["readelf", "--wide", flag, "--", str(args.binary)], env=dict(os.environ, LC_ALL="C"), text=True
    )
    libraries, needs = linux_requirements(readelf("--dynamic"), readelf("--version-info"))
    glibc = max((version for prefix, version in needs if prefix == "GLIBC"), default=None)
    print(f"{args.binary}: loads {', '.join(libraries) or 'nothing'}; "
          f"needs GLIBC_{'.'.join(map(str, glibc)) if glibc else 'none'}")
    problems = linux_problems(libraries, needs)
    if problems:
        raise ValueError(f"{args.binary}: {'; '.join(problems)}")


def pe_imports(data):
    """The DLLs a PE file imports, as `(name, delayed)` pairs in file order:
    its import directory, then its delay-load import directory."""
    u16 = lambda offset: int.from_bytes(data[offset:offset + 2], "little")
    u32 = lambda offset: int.from_bytes(data[offset:offset + 4], "little")
    u64 = lambda offset: int.from_bytes(data[offset:offset + 8], "little")
    if data[:2] != b"MZ":
        raise ValueError("not a PE file: no MZ header")
    header = u32(0x3C)
    if data[header:header + 4] != b"PE\0\0":
        raise ValueError("not a PE file: no PE signature")
    sections = u16(header + 6)
    optional = header + 24
    magic = u16(optional)
    if magic == 0x20B:
        image_base, count, directories = u64(optional + 24), u32(optional + 108), optional + 112
    elif magic == 0x10B:
        image_base, count, directories = u32(optional + 28), u32(optional + 92), optional + 96
    else:
        raise ValueError(f"not a PE file: optional header magic {magic:#x}")
    table = optional + u16(header + 20)
    spans = [
        (u32(entry + 12), max(u32(entry + 8), u32(entry + 16)), u32(entry + 20))
        for entry in (table + 40 * index for index in range(sections))
    ]

    def offset_of(rva):
        for address, size, raw in spans:
            if address <= rva < address + size:
                return raw + rva - address
        raise ValueError(f"address {rva:#x} is outside every section")

    def name_at(rva):
        start = offset_of(rva)
        end = data.index(b"\0", start)
        return data[start:end].decode("ascii")

    def directory(index):
        return u32(directories + 8 * index) if index < count else 0

    imports = []
    # Each import descriptor is 20 bytes, its DLL name's address at 12; a
    # zeroed descriptor ends the list.
    if rva := directory(1):
        entry = offset_of(rva)
        while any(data[entry:entry + 20]):
            imports.append((name_at(u32(entry + 12)), False))
            entry += 20
    # Each delay-load descriptor is 32 bytes, its DLL name's address at 4. Its
    # attributes' low bit says addresses are relative; an old linker wrote
    # virtual addresses instead, which count from the image base.
    if rva := directory(13):
        entry = offset_of(rva)
        while name := u32(entry + 4):
            relative = u32(entry) & 1
            imports.append((name_at(name if relative else name - image_base), True))
            entry += 32
    return imports


def windows_problems(imports):
    """Why a Windows binary with these imports breaks the release's rules."""
    return sorted({
        f"{'delay-loads' if delayed else 'loads'} {name}"
        for name, delayed in imports
        if WINDOWS_RUNTIME.fullmatch(name)
    })


def check_windows(args):
    """Refuses a Windows binary that loads the Visual C++ runtime, directly or
    delay-loaded, and prints what it loads."""
    imports = pe_imports(args.binary.read_bytes())
    listed = ", ".join(f"{name}{' (delayed)' if delayed else ''}" for name, delayed in imports)
    print(f"{args.binary}: loads {listed or 'nothing'}")
    problems = windows_problems(imports)
    if problems:
        raise ValueError(f"{args.binary}: {'; '.join(problems)}")


def validate_revision(revision):
    if not re.fullmatch(r"[0-9a-f]{40}", revision):
        raise ValueError("expected a full 40-character Git commit SHA")


def core_floor():
    floor = os.environ.get(FLOOR_VARIABLE, "")
    if not re.fullmatch(TRIPLET, floor):
        raise ValueError(f"{FLOOR_VARIABLE} must be set to the confirmed MAJOR.MINOR.PATCH floor before publishing")
    return floor


def release_manifest(revision):
    """What `ck` reads before it installs this release. `ck upgrade` copies a
    database before an update that moves its number, so undoing the update puts
    back data the older program can open."""
    manifest = {
        "binaries": {BINARY: {"reports": revision}},
        "stores": json.loads(STORES.read_text(encoding="utf-8")),
        "restore": {"how": "copy", "after": ["prefrontal"]},
        "requires_core": core_floor(),
    }
    return json.dumps(manifest, indent=2) + "\n"


def archive_files():
    names = {archive_path(Path(), target).name for target in TARGETS}
    return names | {f"{name}.sha256" for name in names}


def check_inventory(directory, expected):
    actual = {path.name for path in directory.iterdir()}
    if actual != expected:
        raise ValueError(f"wrong asset inventory: missing {sorted(expected - actual)}; unexpected {sorted(actual - expected)}")


def check_archives(directory):
    """Each target's ZIP and sidecar, once both are checked."""
    checked = []
    for target in TARGETS:
        path = archive_path(directory, target)
        sidecar = path.with_suffix(".zip.sha256")
        if sidecar.read_bytes() != checksum(path):
            raise ValueError(f"{sidecar}: checksum does not match the ZIP")
        with ZipFile(path) as archive:
            archive_member(archive, target)
            if archive.testzip() is not None:
                raise ValueError(f"{path}: ZIP integrity check failed")
        checked += [path, sidecar]
    return checked


def assemble(args):
    """Checks that every target's ZIP and sidecar is present and matches, then
    copies them beside a release manifest and the documentation page."""
    validate_revision(args.revision)
    manifest = release_manifest(args.revision)
    if not args.page.read_text(encoding="utf-8").strip():
        raise ValueError(f"{args.page}: the documentation page is empty")
    check_inventory(args.directory, archive_files())
    checked = check_archives(args.directory)
    args.output.mkdir(parents=True)
    for path in checked:
        shutil.copyfile(path, args.output / path.name)
    shutil.copyfile(args.page, args.output / PAGE)
    shutil.copyfile(CAUSE_LIST, args.output / CAUSES)
    (args.output / f"{CAUSES}.sha256").write_bytes(checksum(CAUSE_LIST))
    (args.output / f"{PAGE}.sha256").write_bytes(checksum(args.page, PAGE))
    (args.output / MANIFEST).write_text(manifest, encoding="utf-8")
    check_inventory(args.output, archive_files() | BESIDE)
    print(f"Verified {len(TARGETS)} ZIPs and sidecars; prepared the release in {args.output}")


def check_release(args):
    """Checks that a finished folder holds this commit's release and nothing else."""
    validate_revision(args.revision)
    check_inventory(args.directory, archive_files() | BESIDE)
    checked = check_archives(args.directory)
    page = args.directory / PAGE
    if page.read_bytes() != args.page.read_bytes():
        raise ValueError(f"{page}: differs from {args.page} at {args.revision}")
    if (args.directory / f"{PAGE}.sha256").read_bytes() != checksum(page):
        raise ValueError(f"{page}.sha256: checksum does not match the page")
    manifest = args.directory / MANIFEST
    if (args.directory / CAUSES).read_bytes() != CAUSE_LIST.read_bytes():
        raise ValueError(f"{CAUSES}: differs from the checked list")
    if (args.directory / f"{CAUSES}.sha256").read_bytes() != checksum(CAUSE_LIST):
        raise ValueError(f"{CAUSES}: wrong checksum")
    if manifest.read_text(encoding="utf-8") != release_manifest(args.revision):
        raise ValueError(f"{manifest}: isn't the manifest of {args.revision}")
    for path in [manifest, *checked[::2]]:
        print(checksum(path).decode("ascii"), end="")


def github(path):
    return json.loads(subprocess.run(["gh", "api", path], check=True, stdout=subprocess.PIPE).stdout)


def tested_run(args):
    """Prints the id of the one run that made this commit's packages.

    The packages of a run that was started by hand are what people install and
    test, and a tag publishes exactly those. With two such runs nobody could tell
    which files were tested, so that stops the release.
    """
    validate_revision(args.revision)
    actions = f"repos/{os.environ['GITHUB_REPOSITORY']}/actions"
    artifacts = github(f"{actions}/artifacts?name=release-assets&per_page=100")["artifacts"]
    ids = {
        artifact["workflow_run"]["id"]
        for artifact in artifacts
        if not artifact["expired"] and artifact["workflow_run"]["head_sha"] == args.revision
    }
    runs = []
    for run_id in sorted(ids):
        run = github(f"{actions}/runs/{run_id}")
        found = (run["event"], run["conclusion"], run["path"].partition("@")[0])
        if found == ("workflow_dispatch", "success", WORKFLOW):
            runs.append(run_id)
    if not runs:
        raise ValueError(f"no finished run made packages from {args.revision}: start this workflow by hand and test its files first")
    if len(runs) > 1:
        raise ValueError(f"runs {runs} all made packages from {args.revision}: delete those whose files weren't tested")
    print(runs[0])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    packing = commands.add_parser("pack")
    packing.add_argument("source", type=Path)
    packing.add_argument("directory", type=Path)
    packing.add_argument("target", choices=TARGETS)
    verification = commands.add_parser("verify-target")
    verification.add_argument("directory", type=Path)
    verification.add_argument("target", choices=TARGETS)
    verification.add_argument("version")
    verification.add_argument("revision")
    assembly = commands.add_parser("assemble")
    assembly.add_argument("directory", type=Path)
    assembly.add_argument("output", type=Path)
    assembly.add_argument("revision")
    assembly.add_argument("--page", type=Path, required=True)
    finished = commands.add_parser("check-release")
    finished.add_argument("directory", type=Path)
    finished.add_argument("revision")
    finished.add_argument("--page", type=Path, required=True)
    commands.add_parser("tested-run").add_argument("revision")
    commands.add_parser("check-floor")
    linux = commands.add_parser("check-linux")
    linux.add_argument("binary", type=Path)
    windows = commands.add_parser("check-windows")
    windows.add_argument("binary", type=Path)
    args = parser.parse_args()
    try:
        if args.command == "pack":
            pack(args)
        elif args.command == "verify-target":
            verify_target(args)
        elif args.command == "assemble":
            assemble(args)
        elif args.command == "check-release":
            check_release(args)
        elif args.command == "tested-run":
            tested_run(args)
        elif args.command == "check-floor":
            print(f"requires_core: {core_floor()}")
        elif args.command == "check-linux":
            check_linux(args)
        elif args.command == "check-windows":
            check_windows(args)
    except (BadZipFile, KeyError, OSError, TypeError, ValueError, subprocess.SubprocessError) as error:
        parser.exit(1, f"release assets: {error}\n")


if __name__ == "__main__":
    main()
