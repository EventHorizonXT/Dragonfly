"""Generate and audit Dragonfly release metadata without executing any package."""

import argparse
import hashlib
import io
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
from datetime import date
from pathlib import Path
from urllib.parse import quote

if sys.version_info < (3, 11):
    sys.exit("ERROR: Python 3.11+ is required to read Cargo.lock.")
import tomllib


VERSION = re.compile(r"v([0-9]{2})\.([0-9]{2})\.([0-9]{2})(?:_fix[1-9][0-9]*)?")
SUMS = "SHA256SUMS.txt"
MANIFEST = "RELEASE-MANIFEST.json"
SBOM = "SBOM.cdx.json"


def names(version):
    return {
        "mobile": f"Dragonfly-Mobile-{version}-android.apk",
        "tv": f"Dragonfly-TV-{version}-android-universal.apk",
        "portable": f"Dragonfly-Portable-{version}-windows-x64.zip",
        "setup": f"Dragonfly-Setup-{version}-windows-x64.exe",
        "ios": f"Dragonfly-{version}-ios-universal.ipa",
        "macos": f"Dragonfly-{version}-macos-arm64.dmg",
    }


def packages(directory, version, complete):
    if directory.is_symlink() or not directory.is_dir():
        raise ValueError(f"expected a release directory, got {directory}")
    files = set()
    for path in directory.iterdir():
        if path.is_symlink() or not path.is_file():
            raise ValueError(f"expected a regular file: {path}")
        if path.name not in {SUMS, MANIFEST, SBOM}:
            files.add(path.name)
    if not files:
        raise ValueError(f"no packages found in {directory}")
    if not version:
        match = VERSION.search(min(files))
        version = match.group() if match else ""
    match = VERSION.fullmatch(version)
    if not match:
        raise ValueError(f"invalid release version: {version!r}")
    yy, mm, dd = map(int, match.groups())
    date(2000 + yy, mm, dd)
    expected = set(names(version).values())
    if files - expected or (complete and files != expected):
        raise ValueError(
            f"{directory}: missing={sorted(expected - files)!r}, "
            f"unexpected={sorted(files - expected)!r}"
        )
    return version, [directory / name for name in sorted(files)]


def record(name, stream):
    size = stream.seek(0, io.SEEK_END)
    if not size:
        raise ValueError(f"empty artifact: {name}")
    stream.seek(0)
    digest = hashlib.file_digest(stream, "sha256").hexdigest()
    return {"name": name, "size_bytes": size, "sha256": digest}


def canonical(value):
    return (json.dumps(value, indent=2, sort_keys=True) + "\n").encode()


def rust_sbom(lockfile, version):
    """Inventory all locked crates, including target-specific and dev dependencies."""
    lock = lockfile.read_bytes()
    components = []
    for package in tomllib.loads(lock.decode())["package"]:
        name, ver = package["name"], package["version"]
        item = {"type": "library", "name": name, "version": ver}
        if "source" in package:
            if package["source"] != "registry+https://github.com/rust-lang/crates.io-index":
                raise ValueError(f"unsupported Cargo source for {name}, update the SBOM generator")
            digest = package.get("checksum", "")
            if not re.fullmatch("[0-9a-f]{64}", digest):
                raise ValueError(f"missing or invalid Cargo checksum for {name}")
            item["purl"] = f"pkg:cargo/{quote(name, safe='')}@{quote(ver, safe='')}"
            item["hashes"] = [{"alg": "SHA-256", "content": digest}]
        components.append(item)
    if not components:
        raise ValueError("empty Cargo.lock inventory")
    return canonical({
        "bomFormat": "CycloneDX",
        "specVersion": "1.5",
        "version": 1,
        "metadata": {
            "component": {"type": "application", "name": "Dragonfly", "version": version},
            "properties": [
                {"name": "dragonfly:scope", "value": "Rust Cargo.lock only (all targets and dev)"},
                {"name": "dragonfly:Cargo.lock:sha256", "value": hashlib.sha256(lock).hexdigest()},
            ],
        },
        "components": sorted(components, key=lambda item: (item["name"], item["version"])),
    })


def check_metadata(path, expected, write):
    if write:
        with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as temp:
            try:
                temp.write(expected)
                temp.close()
                os.chmod(temp.name, 0o644)
                os.replace(temp.name, path)
            finally:
                Path(temp.name).unlink(missing_ok=True)
    if not path.is_file() or path.stat().st_size != len(expected) or path.read_bytes() != expected:
        raise ValueError(f"missing or inconsistent {path}")


def audit(directory, paths, version, sbom, write=False):
    artifacts = []
    for path in paths:
        with path.open("rb") as stream:
            artifacts.append(record(path.name, stream))
    lines = "".join(f"{a['sha256']}  {a['name']}\n" for a in artifacts)
    check_metadata(directory / SUMS, lines.encode(), write)
    if sbom is not None:
        check_metadata(directory / SBOM, sbom, write)
        manifest = {
            "schema_version": 2,
            "release": version,
            "artifacts": artifacts,
            "sbom": record(SBOM, io.BytesIO(sbom)),
        }
        check_metadata(directory / MANIFEST, canonical(manifest), write)
    return artifacts


def verify_command(tool, path, *args):
    executable = shutil.which(tool)
    if not executable:
        raise ValueError(f"required signing tool unavailable on PATH: {tool}")
    # Tool diagnostics can contain attacker-controlled certificate/entry names.
    result = subprocess.run(
        [executable, *args, str(path.resolve())], capture_output=True, timeout=120,
    )
    if result.returncode:
        raise ValueError(f"{tool} verification failed for {path.name} (exit {result.returncode})")
    return result.stdout.decode(errors="replace")


def check_signatures(directory, version, platforms):
    files = names(version)
    if platforms in ("android", "all"):
        pin = os.environ.get("ANDROID_CERT_SHA256", "").replace(":", "").lower()
        for target, sdk in [("mobile", "21"), ("tv", "19")]:
            apk = directory / files[target]
            report = verify_command(
                "apksigner", apk, "verify", "--verbose", "--print-certs", "--min-sdk-version", sdk,
            )
            if "android debug" in report.lower():
                raise ValueError(f"Android debug certificate rejected for {apk.name}")
            for scheme in (1, 2):
                if not re.search(rf"^Verified using v{scheme} scheme .*: true$", report, re.M):
                    raise ValueError(f"APK v{scheme} signature missing for {apk.name}")
            signers = re.findall(r"^signer #\d+ certificate sha-256 digest: (\w+)$", report.lower(), re.M)
            if not re.fullmatch("[a-f0-9]{64}", pin) or signers != [pin]:
                raise ValueError(f"missing or mismatched ANDROID_CERT_SHA256 for {apk.name}")
    if platforms in ("macos", "all"):
        if sys.platform != "darwin":
            raise ValueError("macOS signature verification requires a macOS host")
        team = os.environ.get("MACOS_TEAM_ID", "")
        if not re.fullmatch("[A-Z0-9]{10}", team):
            raise ValueError("set the expected public MACOS_TEAM_ID (10 characters)")
        # Verify the outer signature without mounting untrusted release contents.
        requirement = (
            f'anchor apple generic and certificate leaf[subject.OU] = "{team}" '
            'and certificate leaf[field.1.2.840.113635.100.6.1.13] exists'
        )
        verify_command("codesign", directory / files["macos"], "--verify", "--strict",
                       "-R=" + requirement)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--write", action="store_true", help="generate metadata before verification")
    parser.add_argument("--require-complete", action="store_true", help="require exactly six packages")
    parser.add_argument("--checksums-only", action="store_true", help="read-only legacy SHA256SUMS audit")
    parser.add_argument("--compare", type=Path, metavar="DIR", help="verify and compare two complete builds")
    parser.add_argument("--require-signatures", choices=["android", "macos", "all"],
                        help="verify final APK and/or DMG signatures against public signer pins")
    parser.add_argument("--lockfile", type=Path, default=Path(__file__).resolve().parents[1] / "Cargo.lock")
    parser.add_argument("directory", type=Path)
    parser.add_argument("version", nargs="?")
    args = parser.parse_args()
    if args.write and (args.checksums_only or args.compare or args.require_signatures):
        parser.error("--write cannot be combined with read-only release gates")
    if args.checksums_only and (args.compare or args.require_signatures):
        parser.error("--checksums-only is only for legacy checksum audits")

    complete = args.require_complete or args.compare or args.require_signatures
    version, paths = packages(args.directory, args.version, complete)
    sbom = None if args.checksums_only else rust_sbom(args.lockfile, version)
    artifacts = audit(args.directory, paths, version, sbom, args.write)
    if args.compare:
        _, second = packages(args.compare, version, True)
        if any(a.samefile(b) for a, b in zip(paths, second)):
            raise ValueError("comparison requires separate builds, not shared files")
        rebuilt = audit(args.compare, second, version, sbom)
        different = [a["name"] for a, b in zip(artifacts, rebuilt) if a != b]
        if different:
            raise ValueError(f"builds differ: {different}")
        print("Reproducibility comparison PASS: six matching package digests and sizes.")
    if args.require_signatures:
        check_signatures(args.directory, version, args.require_signatures)
        print(f"Signature checks PASS: {args.require_signatures} (APK/DMG targets only).")
    scope = SUMS if args.checksums_only else f"{SUMS}, {MANIFEST}, {SBOM}"
    print(f"Release audit PASS: {version}, {len(paths)} package(s), {scope} verified.")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, KeyError, subprocess.TimeoutExpired) as exc:
        sys.exit(f"ERROR: {exc}")
