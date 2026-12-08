"""Assemble and verify portable Classroom release archives from native binaries."""

import argparse
import platform
import plistlib
import re
import shutil
import struct
import subprocess
import tempfile
import tomllib
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZipFile

ROOT = Path(__file__).resolve().parents[1]
PE_MACHINES = {"x64": 0x8664, "arm64": 0xAA64}
WINDOWS_DLLS = frozenset("""
advapi32 bcrypt bcryptprimitives cabinet cfgmgr32 comctl32 comdlg32 crypt32
dbghelp dwmapi gdi32 imm32 iphlpapi kernel32 kernelbase msimg32 msvcrt
ncrypt netapi32 ntdll ole32 oleaut32 powrprof psapi rpcrt4 secur32 setupapi
shell32 shlwapi ucrtbase user32 userenv version windowscodecs winhttp winmm
winnsi winscard wintrust ws2_32
""".split())
API_SET = re.compile(r"(?:api|ext)-ms-win-[a-z0-9-]+-l[0-9]+-[0-9]+-[0-9]+\.dll")
APP = Path("TTA Classroom.app")
MAC_BINARY = APP / "Contents/MacOS/tta-classroom"
WINDOWS_BINARY = "TTA Classroom.exe"


def run(*args, **kwargs):
    return subprocess.run(args, check=True, cwd=ROOT, timeout=60, **kwargs)


def output(*args):
    return run(*args, stdout=subprocess.PIPE, text=True).stdout


def version_of(manifest):
    version = tomllib.loads(manifest)["package"]["version"]
    if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", version):
        raise ValueError(f"Unsupported release version: {version}")
    return version


def archive_name(out, label, version):
    path = out / f"TTA-Classroom-{version}-{label}.zip"
    if path.exists():
        raise FileExistsError(path)
    return path


def verify_pe(path, arch):
    """Read both regular and delay imports from an x64 or ARM64 GUI PE."""
    data = path.read_bytes()

    def word(fmt, offset):
        return struct.unpack_from("<" + fmt, data, offset)[0]

    if data[:2] != b"MZ":
        raise ValueError("Missing DOS executable header")
    header = word("I", 0x3C)
    if data[header:header + 4] != b"PE\0\0" or word("H", header + 4) != PE_MACHINES[arch]:
        raise ValueError(f"Not a {arch} Windows executable")
    optional = header + 24
    optional_size = word("H", header + 20)
    characteristics = word("H", header + 22)
    if (optional_size < 112 or word("H", optional) != 0x20B or word("H", optional + 68) != 2
            or not characteristics & 2 or characteristics & 0x2000):
        raise ValueError("Expected a native 64-bit Windows GUI executable")
    directories = min(word("I", optional + 108), (optional_size - 112) // 8)
    if directories < 2:
        raise ValueError("PE is missing its import directory")
    section_table = optional + optional_size
    sections = [struct.unpack_from("<IIII", data, section_table + n * 40 + 8)
                for n in range(word("H", header + 6))]

    def map_rva(rva, size):
        for _, address, length, start in sections:
            delta = rva - address
            if 0 <= delta and delta + size <= length and start + length <= len(data):
                return start + delta, start + length
        raise ValueError(f"Unbacked PE address: {rva:#x}")

    names = set()
    for directory, descriptor_size, name_offset in [(1, 20, 12), (13, 32, 4)]:
        if directory >= directories:
            continue
        rva, size = struct.unpack_from("<II", data, optional + 112 + directory * 8)
        if not (rva or size):
            continue
        start, _ = map_rva(rva, size)
        for descriptor in range(start, start + size - descriptor_size + 1, descriptor_size):
            if not any(data[descriptor:descriptor + descriptor_size]):
                break
            if directory == 13 and word("I", descriptor) != 1:
                raise ValueError("Invalid PE delay import address mode")
            name, end = map_rva(word("I", descriptor + name_offset), 1)
            stop = data.index(0, name, min(end, name + 256))
            names.add(data[name:stop].decode("ascii").lower())
        else:
            raise ValueError("Unterminated PE imports")

    if not names or "user32.dll" not in names:
        raise ValueError("Missing Windows native GUI imports")
    unsupported = sorted(name for name in names
                         if not API_SET.fullmatch(name)
                         and not (name.endswith(".dll") and name[:-4] in WINDOWS_DLLS))
    if unsupported:
        raise ValueError(f"Unexpected non-system DLL imports: {', '.join(unsupported)}")
    print(f"Verified {arch} GUI PE imports (including delay imports): {', '.join(sorted(names))}")


def verify_mac(path):
    if set(output("/usr/bin/lipo", "-archs", path).split()) != {"arm64", "x86_64"}:
        raise ValueError("Expected exactly one Intel and one Apple Silicon slice")
    for arch in ("arm64", "x86_64"):
        linked = output("/usr/bin/otool", "-arch", arch, "-L", path).splitlines()[1:]
        if not linked:
            raise ValueError(f"Missing Mach-O dependency information for {arch}")
        unexpected = [dep.strip() for dep in linked
                      if not dep.strip().startswith(("/System/Library/", "/usr/lib/"))]
        if unexpected:
            raise ValueError(f"Unsupported Mach-O dependencies ({arch}): {unexpected}")
    run("/usr/bin/codesign", "--verify", "--strict", path.parents[2])


def copy_notes(folder):
    shutil.copyfile(ROOT / "PRIVATE-TEST.md", folder / "GET-STARTED.txt")
    shutil.copyfile(ROOT / "THIRD-PARTY-NOTICES.txt", folder / "THIRD-PARTY-NOTICES.txt")


def verify_zip(path):
    with ZipFile(path) as archive:
        if not archive.namelist() or archive.testzip() is not None:
            raise ValueError(f"Corrupt archive: {path.name}")


def package_windows(args, version):
    verify_pe(args.binary, args.arch)
    destination = archive_name(args.out, f"windows-{args.arch}", version)
    with tempfile.TemporaryDirectory() as work:
        folder = Path(work) / "payload"
        folder.mkdir()
        shutil.copyfile(args.binary, folder / WINDOWS_BINARY)
        copy_notes(folder)
        for guide in ("Windows-Acceptance.md", "Windows-Smoke.ps1"):
            shutil.copyfile(ROOT / "ci" / guide, folder / guide)
        archive = Path(work) / destination.name
        with ZipFile(archive, "x", compression=ZIP_DEFLATED) as zipped:
            for path in sorted(folder.iterdir()):
                zipped.write(path, path.name)
        verify_zip(archive)
        extracted = Path(work) / "reopen"
        with ZipFile(archive) as zipped:
            zipped.extractall(extracted)
        verify_pe(extracted / WINDOWS_BINARY, args.arch)
        if args.smoke:
            if platform.system() != "Windows":
                raise ValueError("Windows smoke requires Windows")
            host = platform.machine().lower()
            if host not in {"x64": {"amd64", "x86_64"}, "arm64": {"arm64", "aarch64"}}[args.arch]:
                raise ValueError(f"Windows smoke requires a native {args.arch} runner, found {host}")
            run(extracted / WINDOWS_BINARY, "--smoke-hidden")
            print("Extracted Windows native window smoke passed without account or network access")
        shutil.copyfile(archive, destination)


def package_macos(args, version):
    destination = archive_name(args.out, "macos-universal", version)
    with tempfile.TemporaryDirectory() as work:
        payload = Path(work) / "payload"
        folder = payload / "mac"
        binary = folder / MAC_BINARY
        binary.parent.mkdir(parents=True)
        info = {
            "CFBundleName": "TTA Classroom",
            "CFBundleDisplayName": "TTA Classroom",
            "CFBundleIdentifier": "net.thetechacademy.ct183.classroom.native",
            "CFBundleVersion": version,
            "CFBundleShortVersionString": version,
            "CFBundleExecutable": "tta-classroom",
            "CFBundlePackageType": "APPL",
            "LSMinimumSystemVersion": "12.0",
            "NSHighResolutionCapable": True,
        }
        (folder / APP / "Contents/Info.plist").write_bytes(plistlib.dumps(info))
        run("/usr/bin/lipo", "-create", args.x64, args.arm64, "-output", binary)
        binary.chmod(0o755)
        # Ad-hoc integrity signature only. This is not Developer ID or notarization.
        run("/usr/bin/codesign", "--force", "--sign", "-", folder / APP)
        verify_mac(binary)
        copy_notes(folder)
        archive = Path(work) / destination.name
        run("/usr/bin/ditto", "-c", "-k", "--norsrc", payload, archive)
        verify_zip(archive)
        verify_mac_archive(archive, smoke=args.smoke)
        shutil.copyfile(archive, destination)


def verify_mac_archive(archive, *, smoke):
    with tempfile.TemporaryDirectory() as work:
        folder = Path(work)
        extracted = folder / "reopen"
        run("/usr/bin/ditto", "-x", "-k", archive, extracted)
        binary = extracted / "mac" / MAC_BINARY
        verify_mac(binary)
        if smoke:
            run(binary, "--smoke-hidden")


def package_source(args):
    # Resolve once before reading either the manifest or source.
    draft = args.ref == "HEAD" or re.fullmatch(r"[a-f0-9]{40}", args.ref)
    if not (draft or re.fullmatch(r"v[0-9]+\.[0-9]+\.[0-9]+", args.ref)):
        raise ValueError("Expected HEAD, a full commit hash, or a version tag")
    ref = args.ref if draft else f"refs/tags/{args.ref}"
    commit = output("git", "rev-parse", "--verify", f"{ref}^{{commit}}").strip()
    version = version_of(output("git", "show", f"{commit}:Cargo.toml"))
    if not draft and args.ref != f"v{version}":
        raise ValueError("Source archive tag must match its Cargo package version")
    destination = archive_name(args.out, "source", version)
    with tempfile.TemporaryDirectory() as work:
        archive = Path(work) / destination.name
        run("git", "archive", "--format=zip", f"--prefix=tta-classroom-{version}/",
            "--output", archive, commit)
        verify_zip(archive)
        shutil.copyfile(archive, destination)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    windows = commands.add_parser("windows")
    windows.add_argument("--binary", type=Path, required=True)
    windows.add_argument("--arch", choices=PE_MACHINES, required=True)
    macos = commands.add_parser("macos")
    macos.add_argument("--x64", type=Path, required=True)
    macos.add_argument("--arm64", type=Path, required=True)
    source = commands.add_parser("source")
    source.add_argument("--ref", required=True)
    check_mac = commands.add_parser("check-macos")
    check_mac.add_argument("--archive", type=Path, required=True)
    for command in (windows, macos, source):
        command.add_argument("--out", type=Path, required=True)
    for command in (windows, macos, check_mac):
        command.add_argument("--smoke", action="store_true")
    args = parser.parse_args()
    if args.command == "check-macos":
        verify_mac_archive(args.archive.resolve(strict=True), smoke=args.smoke)
        return
    args.out = args.out.resolve()
    args.out.mkdir(parents=True, exist_ok=True)
    for name in ("binary", "x64", "arm64"):
        if hasattr(args, name):
            setattr(args, name, getattr(args, name).resolve(strict=True))
    if args.command == "source":
        package_source(args)
        return
    version = version_of((ROOT / "Cargo.toml").read_text(encoding="utf-8"))
    actions = {"windows": package_windows, "macos": package_macos}
    actions[args.command](args, version)


if __name__ == "__main__":
    main()
