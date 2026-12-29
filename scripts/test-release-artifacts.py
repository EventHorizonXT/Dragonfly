#!/usr/bin/env python3
"""Offline end-to-end tests. Only temporary fixtures are written."""

import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import tomllib
import unittest

ROOT = Path(__file__).resolve().parents[1]
VERIFY = ROOT / "scripts/verify-release-artifacts.sh"
VERSION = "v26.12.28_fix1"
NAMES = [
    f"Dragonfly-Mobile-{VERSION}-android.apk",
    f"Dragonfly-Portable-{VERSION}-windows-x64.zip",
    f"Dragonfly-Setup-{VERSION}-windows-x64.exe",
    f"Dragonfly-TV-{VERSION}-android-universal.apk",
    f"Dragonfly-{VERSION}-ios-universal.ipa",
    f"Dragonfly-{VERSION}-macos-arm64.dmg",
]
SUMS, MANIFEST, SBOM = "SHA256SUMS.txt", "RELEASE-MANIFEST.json", "SBOM.cdx.json"


class ReleaseTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.first = self.fixture("build one")
        self.bin = self.root / "tools"
        self.bin.mkdir()
        (self.bin / "python3").symlink_to(sys.executable)
        # Use only the test binaries for Android, never an installed SDK.
        self.env = {"PATH": f"{self.bin}:/usr/bin:/bin", "LC_ALL": "C"}

    def fixture(self, name):
        directory = self.root / name
        directory.mkdir()
        for filename in reversed(NAMES):
            (directory / filename).write_bytes(filename.encode())
        return directory

    def verify(self, *flags, directory=None, version=VERSION, error=None):
        command = [VERIFY, *flags, directory or self.first]
        if version:
            command.append(version)
        result = subprocess.run(command, capture_output=True, text=True, env=self.env)
        if error:
            self.assertNotEqual(result.returncode, 0, command)
            self.assertIn(error, result.stderr)
        else:
            self.assertEqual(result.returncode, 0, result.stderr)
        return result.stdout

    def test_deterministic_metadata_and_legacy(self):
        self.verify("--write", "--require-complete", version=None)
        files = {p.name: p.read_bytes() for p in self.first.iterdir()}
        expected = "".join(f"{hashlib.sha256(n.encode()).hexdigest()}  {n}\n" for n in NAMES)
        self.assertEqual(files[SUMS].decode(), expected)
        manifest = json.loads(files[MANIFEST])
        self.assertEqual(manifest["release"], VERSION)
        self.assertEqual([a["name"] for a in manifest["artifacts"]], NAMES)
        self.assertEqual(manifest["sbom"]["sha256"], hashlib.sha256(files[SBOM]).hexdigest())
        bom = json.loads(files[SBOM])
        self.assertEqual(bom["bomFormat"], "CycloneDX")
        packages = tomllib.loads((ROOT / "Cargo.lock").read_text())["package"]
        self.assertEqual(len(bom["components"]), len(packages))
        self.verify("--write")
        self.assertEqual(files, {p.name: p.read_bytes() for p in self.first.iterdir()})
        for name in [MANIFEST, SBOM]:
            (self.first / name).unlink()
        self.verify("--checksums-only", "--require-complete")
        self.assertFalse((self.first / SBOM).exists())
        self.verify("--require-complete", error=SBOM)
        self.verify("--checksums-only", "--write", error="read-only")

    def test_integrity_and_strict_package_set(self):
        self.verify("--write")
        for name in [SUMS, MANIFEST, SBOM, NAMES[0]]:
            path = self.first / name
            original = path.read_bytes()
            path.write_bytes(original + b"!")
            self.verify("--require-complete", error=SUMS if name == NAMES[0] else name)
            path.write_bytes(original)
        self.verify("--write", version="v26.12.28", error="unexpected")
        (self.first / NAMES[0]).unlink()
        self.verify("--write", "--require-complete", error="missing")
        self.verify("--write")  # Isolated platform builds may be partial.
        self.verify("--require-complete", error="missing")
        (self.first / "stray.bin").write_bytes(b"other")
        self.verify("--write", error="unexpected")
        (self.first / "stray.bin").unlink()
        (self.first / NAMES[0]).touch()
        self.verify("--write", error="empty artifact")

    def test_symlinks_are_never_followed(self):
        outside = self.root / "outside"
        outside.write_text("unchanged")
        for name in [SUMS, MANIFEST, SBOM, NAMES[0]]:
            path = self.first / name
            path.unlink(missing_ok=True)
            path.symlink_to(outside)
            self.verify("--write", error="regular file")
            self.assertEqual(outside.read_text(), "unchanged")
            path.unlink()

    def test_message_if_lock_changed(self):
        self.verify("--write")
        lock = self.root / "Cargo.lock"
        lock.write_bytes((ROOT / "Cargo.lock").read_bytes() + b"\n")
        self.verify("--lockfile", lock, error=SBOM)

    def test_comparison_rehashes_both_builds(self):
        other = self.fixture("build two")
        self.verify("--write")
        self.verify("--write", directory=other)
        self.verify("--compare", other)
        self.verify("--compare", self.first, error="separate builds")
        (other / NAMES[3]).write_bytes(b"changed build")
        self.verify("--compare", other, error=SUMS)
        self.verify("--write", directory=other)
        self.verify("--compare", other, error=NAMES[3])
        self.verify("--compare", other, "--write", error="read-only")

    def tool(self, name, script):
        path = self.bin / name
        path.write_text("#!/bin/sh\nset -eu\n" + script)
        path.chmod(0o755)

    def test_android_signatures(self):
        self.verify("--write")
        flags = ("--require-signatures", "android")
        self.verify(*flags, error="apksigner")
        self.tool("apksigner", "exit 1")
        self.verify(*flags, error="verification failed")
        report = """test "$1" = verify
echo "Verified using v1 scheme (JAR signing): true"
echo "Verified using v2 scheme (APK Signature Scheme v2): true"
echo "Signer #1 certificate SHA-256 digest: %s"
""" % ("a" * 64)
        self.tool("apksigner", report)
        self.verify(*flags, error="ANDROID_CERT_SHA256")
        self.env["ANDROID_CERT_SHA256"] = "b" * 64
        self.verify(*flags, error="ANDROID_CERT_SHA256")
        self.env["ANDROID_CERT_SHA256"] = "a" * 64
        self.verify(*flags)
        self.tool("apksigner", report + 'case "$6" in *-TV-*) exit 1;; esac')
        self.verify(*flags, error=NAMES[3])
        self.tool("apksigner", report + 'echo "Signer #1 certificate DN: CN=Android Debug"')
        self.verify(*flags, error="debug certificate")
        self.tool("apksigner", report.replace("v2 scheme", "v3 scheme"))
        self.verify(*flags, error="v2 signature")

    def test_macos_signatures(self):
        self.verify("--write")
        flags = ("--require-signatures", "macos")
        if sys.platform != "darwin":
            self.verify(*flags, error="requires a macOS host")
            return
        self.verify(*flags, error="MACOS_TEAM_ID")
        self.env["MACOS_TEAM_ID"] = "01234ABCDE"
        self.tool("codesign", "exit 1")
        self.verify(*flags, error="verification failed")
        self.tool("codesign", """test "$1" = --verify
test "$2" = --strict
case "$3" in *"anchor apple generic"*01234ABCDE*) ;; *) exit 1;; esac
case "$4" in *-macos-arm64.dmg) ;; *) exit 1;; esac""")
        self.verify(*flags)


if __name__ == "__main__":
    unittest.main(verbosity=2)
