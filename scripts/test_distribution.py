"""Distribution architecture guards, without downloads or release builds.

Run: uv run --no-project python -m unittest discover -s scripts -p test_distribution.py
"""

import hashlib
import json
import os
import re
import shutil
import tarfile
from pathlib import Path
import subprocess
import tempfile
import unittest


ROOT = Path(__file__).resolve().parent.parent


class DistributionTests(unittest.TestCase):
    def setUp(self):
        self.work = tempfile.TemporaryDirectory(prefix="herdr-distribution-")
        self.addCleanup(self.work.cleanup)
        self.bin = Path(self.work.name)
        self.stub("uname", 'case "$1" in -s) echo "$TEST_OS";; -m) echo "$TEST_ARCH";; esac')
        self.stub("curl", 'echo "unexpected download" >&2; exit 97')
        self.stub("cargo", 'echo "unexpected build" >&2; exit 97')
        self.stub("sysctl", 'exit 1')

    def stub(self, name, body):
        path = self.bin / name
        path.write_text("#!/bin/sh\n" + body + "\n")
        path.chmod(0o755)

    def run_script(self, script, os_name, arch, *args):
        env = dict(os.environ, PATH=f"{self.bin}:{os.environ['PATH']}", TEST_OS=os_name, TEST_ARCH=arch)
        return subprocess.run(
            [str(ROOT / script), *args], cwd=ROOT, env=env,
            capture_output=True, text=True, check=False,
        )

    def test_intel_mac_installer_selects_macos_x86_64(self):
        for arch in ("x86_64", "amd64"):
            with self.subTest(arch=arch):
                self.stub("sysctl", "echo 0")
                self.stub("curl", '''while [ "$#" -gt 0 ]; do
  if [ "$1" = -o ]; then
    printf '%s' '{"version":"test","macos-x86_64":{"url":"test","sha256":"test"}}' > "$2"
    exit 0
  fi
  shift
done
exit 97''')
                result = self.run_script("distribution/install.sh", "Darwin", arch)
                self.assertEqual(result.returncode, 1)
                self.assertIn("Installing Torcho test for macos-x86_64", result.stdout)
                self.assertIn("download is damaged", result.stderr)

    def test_windows_shells_are_pointed_at_the_powershell_installer(self):
        for os_name in ("MINGW64_NT-10.0-26300", "MSYS_NT-10.0-26300", "CYGWIN_NT-10.0-26300"):
            with self.subTest(os_name=os_name):
                result = self.run_script("distribution/install.sh", os_name, "x86_64")
                self.assertEqual(result.returncode, 1)
                self.assertIn("/app/install.ps1 | iex", result.stderr)
                self.assertNotIn("unexpected download", result.stderr)

    def test_core_installers_use_torcho_core_latest_only_when_no_core_exists(self):
        shell = (ROOT / "distribution/install.sh").read_text()
        self.assertIn('if [ ! -e "$bin/herdr-core" ] && [ ! -e "$HOME/.local/share/torcho-core/current/Contents/MacOS/herdr-core" ] && ! command -v herdr-core >/dev/null 2>&1; then', shell)
        self.assertIn('"$core_releases/latest/download/install.sh"', shell)
        self.assertNotIn("/core/install.sh", shell)
        powershell = (ROOT / "distribution/install.ps1").read_text()
        self.assertIn('if (-not (Test-Path $core) -and -not (Get-Command herdr-core -ErrorAction SilentlyContinue)) {', powershell)
        self.assertIn('"$coreReleases/latest/download/install.ps1"', powershell)
        self.assertIn('Remove-Item Env:TORCHO_RELEASES_URL', powershell)
        self.assertNotIn("/core/install.ps1", powershell)

    def test_windows_installer_and_uninstaller_use_no_rollback_or_legacy_staging(self):
        powershell = (ROOT / "distribution/install.ps1").read_text()
        uninstaller = (ROOT / "distribution/uninstall.ps1").read_text()

        self.assertIn("$tar -tzf", powershell)
        self.assertIn("unsafe archive path", powershell)
        self.assertLess(powershell.index("$tar -tzf"), powershell.index("$tar -xzf"))
        self.assertIn("manifest is missing version", powershell)
        self.assertIn("manifest checksum is invalid", powershell)
        self.assertIn('Test-Path -LiteralPath $dir', powershell)
        self.assertIn("cannot unpack the download", powershell)
        self.assertIn('Test-Path -LiteralPath "$staged\\torcho-app.exe" -PathType Leaf', powershell)
        self.assertIn('Test-Path -LiteralPath "$staged\\uninstall.ps1" -PathType Leaf', powershell)
        self.assertIn('(Get-Item -LiteralPath $staged -Force).Attributes -band [IO.FileAttributes]::ReparsePoint', powershell)
        self.assertIn("ReparsePoint", powershell)
        self.assertIn("$registerExit = $LASTEXITCODE", powershell)
        self.assertIn("exit $registerExit", powershell)
        self.assertIn("TrimEnd('\\', '/') -ieq $dir.TrimEnd('\\', '/')", powershell)
        self.assertIn("DoNotExpandEnvironmentNames", powershell)
        self.assertIn('function Fail($why) { throw "torcho: $why" }', powershell)
        self.assertIn("cannot prepare registration", powershell)
        self.assertIn("cannot prepare replacement", powershell)
        self.assertIn("invalid install destination", powershell)
        self.assertIn("invalid install destination parent", powershell)
        self.assertIn("Start menu folder is unavailable", powershell)
        self.assertIn("USERPROFILE is unavailable", powershell)
        self.assertIn("LOCALAPPDATA is unavailable", powershell)
        self.assertIn("SystemRoot is unavailable", powershell)
        self.assertIn("$relative.Contains(':')", powershell)
        self.assertIn("New-Object Text.UTF8Encoding($false)", powershell)
        self.assertNotIn("-Encoding ASCII", powershell)
        self.assertIn("New-Item -ItemType Directory -Path $installParent -Force", powershell)
        self.assertLess(
            powershell.index("if (-not (Test-Path -LiteralPath $staged -PathType Container))"),
            powershell.index('Test-Path -LiteralPath "$staged\\torcho-app.exe" -PathType Leaf'),
        )
        self.assertLess(
            powershell.index('(Get-Item -LiteralPath $staged -Force).Attributes -band [IO.FileAttributes]::ReparsePoint'),
            powershell.index('Test-Path -LiteralPath "$staged\\torcho-app.exe" -PathType Leaf'),
        )
        self.assertLess(
            powershell.index("$cleanupFirstInstall = {"),
            powershell.index("Move-Item -LiteralPath $staged -Destination $dir"),
        )
        self.assertIn("cleanup failed (exit $cleanupExit)", powershell)
        self.assertLess(
            powershell.index("if ($LASTEXITCODE) {\n                    return $LASTEXITCODE"),
            powershell.index("Remove-Item -LiteralPath $dir -Recurse -Force -ErrorAction SilentlyContinue"),
        )
        self.assertIn("residual files remain at $dir", powershell)
        self.assertIn("could not finish registration", powershell)
        self.assertIn("Windows PowerShell is unavailable", powershell)
        self.assertLess(
            powershell.index("Windows PowerShell is unavailable"),
            powershell.index("Rename-Item -LiteralPath $dir"),
        )
        self.assertLess(
            powershell.index("cannot prepare registration"),
            powershell.index("Rename-Item -LiteralPath $dir"),
        )
        self.assertIn("previous files remain at ${replaced}: $moveErr", powershell)
        self.assertIn("previous files remain at ${replaced}: $finishErr", powershell)
        self.assertIn("-File $uninstaller -Quiet | Out-Null", powershell)
        self.assertNotIn("$replaced: $_", powershell)
        self.assertIn(".torcho-owned-staging", powershell)
        self.assertIn("$dir.replaced-", powershell)
        self.assertIn("cannot replace installation", powershell)
        self.assertIn("previous files remain at $replaced", powershell)
        self.assertIn("could not register the installation", powershell)
        self.assertIn("-File $uninstaller -Quiet", powershell)
        self.assertIn("Remove-Item -LiteralPath $dir", powershell)
        self.assertNotIn("$dir.old", powershell)
        self.assertNotIn("RollingBack", powershell)
        self.assertNotIn("restore the previous", powershell.lower())

        self.assertIn("function Test-TorchoOwnedStaging", uninstaller)
        self.assertIn(".torcho-owned-staging", uninstaller)
        self.assertIn("Get-Content -LiteralPath $marker -Encoding UTF8", uninstaller)
        self.assertIn("torcho-app.replaced-", uninstaller)
        self.assertIn("IsNullOrWhiteSpace($Destination)", uninstaller)
        self.assertIn("[IO.Path]::GetPathRoot($destinationPath)", uninstaller)
        self.assertIn("$_.FullName.TrimEnd('\\', '/') -ne $destinationPath", uninstaller)
        self.assertIn("$processDir.TrimEnd('\\', '/') -notin $dirs", uninstaller)
        self.assertNotIn("Where-Object FullName -ne $Destination", uninstaller)
        self.assertNotIn("$name.old", uninstaller)
        self.assertNotIn("$name.new", uninstaller)
        self.assertNotIn("$name.install-", uninstaller)
        self.assertNotIn("$name.download", uninstaller)
        self.assertNotIn(".old*", uninstaller)
        self.assertNotIn(".new*", uninstaller)

    def test_powershell_scripts_have_balanced_delimiters_and_valid_var_colons(self):
        valid_scopes = {
            "alias", "cert", "env", "function", "global", "hkcu", "hklm",
            "local", "private", "script", "using", "variable", "wsman",
        }
        var_colon = re.compile(r"\$([A-Za-z_][A-Za-z0-9_]*):")
        double_quoted = re.compile(r'"(?:`.|[^"`])*"')
        pairs = {")": "(", "]": "[", "}": "{"}
        for path in sorted((ROOT / "distribution").glob("*.ps1")) + sorted((ROOT / "scripts").glob("*.ps1")):
            text = path.read_text(encoding="utf-8")
            with self.subTest(path=str(path.relative_to(ROOT))):
                for literal in double_quoted.findall(text):
                    for match in var_colon.finditer(literal):
                        name = match.group(1)
                        if name.lower() not in valid_scopes:
                            self.fail(f"{path.relative_to(ROOT)} has bare PowerShell variable-colon '${name}:' inside {literal}")
                stack = []
                i = 0
                in_sq = in_dq = False
                line = 1
                while i < len(text):
                    ch = text[i]
                    if ch == "\n":
                        line += 1
                        i += 1
                        continue
                    if in_sq:
                        if ch == "'":
                            if i + 1 < len(text) and text[i + 1] == "'":
                                i += 2
                                continue
                            in_sq = False
                        i += 1
                        continue
                    if in_dq:
                        if ch == "`":
                            i += 2
                            continue
                        if ch == '"':
                            in_dq = False
                        i += 1
                        continue
                    if ch == "#":
                        while i < len(text) and text[i] != "\n":
                            i += 1
                        continue
                    if ch == "'":
                        in_sq = True
                    elif ch == '"':
                        in_dq = True
                    elif ch in "([{":
                        stack.append((ch, line))
                    elif ch in pairs:
                        if not stack or stack[-1][0] != pairs[ch]:
                            self.fail(f"{path.relative_to(ROOT)} has unmatched '{ch}' at line {line}")
                        stack.pop()
                    i += 1
                self.assertEqual(stack, [], f"{path.relative_to(ROOT)} has unclosed delimiters: {stack}")

    def test_unknown_os_installer_names_it(self):
        result = self.run_script("distribution/install.sh", "FreeBSD", "x86_64")
        self.assertEqual(result.returncode, 1)
        self.assertIn("no build for FreeBSD", result.stderr)
        self.assertNotIn("unexpected download", result.stderr)

    def test_rosetta_mac_installer_uses_arm64(self):
        for key in ("hw.optional.arm64", "sysctl.proc_translated"):
            with self.subTest(key=key):
                self.stub("sysctl", f'[ "$2" = "{key}" ] && echo 1')
                self.stub("curl", '''while [ "$#" -gt 0 ]; do
  if [ "$1" = -o ]; then
    printf '%s' '{"version":"test","macos-aarch64":{"url":"test","sha256":"test"}}' > "$2"
    exit 0
  fi
  shift
done
exit 97''')
                result = self.run_script("distribution/install.sh", "Darwin", "x86_64")
                self.assertEqual(result.returncode, 1)
                self.assertIn("Installing Torcho test for macos-aarch64", result.stdout)
                self.assertIn("download is damaged", result.stderr)
                self.assertNotIn("Intel Macs", result.stderr)

    def download_url(self, url, releases="https://releases.example", installed=False):
        """The URL install.sh downloads the app from, for a manifest giving `url`."""
        home = Path(self.work.name) / "home"
        data = home / ".local/share"
        shutil.rmtree(data / "torcho-app", ignore_errors=True)
        (data / "torcho-app" if installed else data).mkdir(parents=True, exist_ok=True)
        log = Path(self.work.name) / "urls"
        log.unlink(missing_ok=True)
        manifest = Path(self.work.name) / "latest.json"
        manifest.write_text('{"version":"1.0.0","targets":{"linux-x86_64":{"url":"%s","sha256":"x"}}}' % url)
        self.stub("curl", f'''out=; url=; prev=
for a; do
  if [ "$prev" = -o ]; then out=$a; else case $a in -*) ;; *) url=$a ;; esac; fi
  prev=$a
done
echo "$url" >> "{log}"
case $url in */latest.json) cp "{manifest}" "$out"; exit 0 ;; esac
exit 22''')
        env = dict(os.environ, PATH=f"{self.bin}:{os.environ['PATH']}", TEST_OS="Linux", TEST_ARCH="x86_64",
                   HOME=str(home), XDG_DATA_HOME=str(data), HERDR_RELEASES_URL=releases)
        result = subprocess.run([str(ROOT / "distribution/install.sh")], cwd=ROOT, env=env,
                                capture_output=True, text=True, check=False)
        self.assertIn("download failed", result.stderr)
        return log.read_text().splitlines()[-1]

    def test_installer_marks_plain_release_downloads_for_the_counter(self):
        r = "https://releases.example"
        tarball = f"{r}/app/1.0.0/torcho-app-linux-x86_64.tar.gz"
        self.assertEqual(self.download_url(tarball), f"{tarball}?src=install")
        self.assertEqual(self.download_url(tarball, installed=True), f"{tarball}?src=reinstall")
        # A mirror's query (a signed URL) or fragment, or another host: exactly as given.
        for url in (f"{tarball}?sig=a%2Fb&exp=1", f"{tarball}?src=update", f"{tarball}#x",
                    "https://mirror.example/app/1.0.0/torcho-app-linux-x86_64.tar.gz",
                    "https://releases.example.evil/app/1.0.0/torcho-app-linux-x86_64.tar.gz"):
            with self.subTest(url=url):
                self.assertEqual(self.download_url(url), url)
        # A test server elsewhere marks its own URLs.
        local = "http://127.0.0.1:8000/e2e"
        self.assertEqual(self.download_url(f"{local}/app/1.0.0/a.tar.gz", releases=local), f"{local}/app/1.0.0/a.tar.gz?src=install")

    def mac_installer(self, signature, status, verify_status=0):
        home = self.bin / "home"
        (home / ".local/bin").mkdir(parents=True)
        (home / ".local/bin/herdr-core").touch()
        source = self.bin / "source/Torcho.app/Contents"
        source.mkdir(parents=True)
        plist = b"signed release plist must stay unchanged"
        (source / "Info.plist").write_bytes(plist)
        archive = self.bin / "release.tar.gz"
        with tarfile.open(archive, "w:gz") as tar:
            tar.add(source.parent, arcname="Torcho.app")
        sha = hashlib.sha256(archive.read_bytes()).hexdigest()
        manifest = self.bin / "manifest.json"
        manifest.write_text('{"version":"1.0.0","targets":{"macos-aarch64":{"url":"release","sha256":"%s"}}}' % sha)
        self.stub("curl", f'''url=; out=; prev=
for a; do
  if [ "$prev" = -o ]; then out=$a; else case $a in -*) ;; *) url=$a ;; esac; fi
  prev=$a
done
case $url in */latest.json) cp "{manifest}" "$out" ;; release) cp "{archive}" "$out" ;; *) exit 97 ;; esac''')
        installed = home / "Applications/Torcho.app/Contents/Info.plist"
        installed.parent.mkdir(parents=True)
        installed.write_bytes(b"previous installed app")
        fixture = self.bin / "signature.txt"
        fixture.write_text(signature)
        log = self.bin / "codesign.log"
        self.stub("codesign", f'''echo "$*" >> "{log}"
case "$1" in
  -dvv) cat "{fixture}" >&2; exit {status} ;;
  --verify) exit {verify_status} ;;
  --force) exit 0 ;;
  *) exit 97 ;;
esac''')
        plist_log = self.bin / "plist.log"
        self.stub("PlistBuddy", f'''echo "$*" >> "{plist_log}"
printf 'dev PATH added' >> "$3"''')
        # Remap only the system tools in a scratch copy; production uses absolute paths.
        script = (ROOT / "distribution/install.sh").read_text()
        self.assertNotIn("\n    codesign ", script)
        script = script.replace("/usr/bin/codesign", str(self.bin / "codesign"))
        script = script.replace("/usr/libexec/PlistBuddy", str(self.bin / "PlistBuddy"))
        installer = self.bin / "install.sh"
        installer.write_text(script)
        env = dict(os.environ, PATH=f"{self.bin}:{os.environ['PATH']}", TEST_OS="Darwin",
                   TEST_ARCH="arm64", HOME=str(home))
        result = subprocess.run(["sh", str(installer)], cwd=ROOT, env=env,
                                capture_output=True, text=True, check=False)
        return result, installed.read_bytes(), log.read_text().splitlines(), plist_log.exists(), plist

    def test_mac_installer_preserves_certificate_signed_bundle(self):
        fixture = (ROOT / "scripts/fixtures/codesign/developer-id.txt").read_text()
        result, installed, calls, edited, plist = self.mac_installer(fixture, 0)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(installed, plist)
        self.assertFalse(edited)
        self.assertEqual(len(calls), 2)
        self.assertTrue(calls[0].startswith("-dvv "))
        self.assertTrue(calls[1].startswith("--verify --deep --strict "))

    def test_mac_installer_prepares_adhoc_bundle(self):
        self.check_dev_installer("adhoc", 0)

    def test_mac_installer_prepares_unsigned_bundle(self):
        self.check_dev_installer("unsigned", 1)

    def check_dev_installer(self, fixture_name, status):
        fixture = (ROOT / f"scripts/fixtures/codesign/{fixture_name}.txt").read_text()
        result, installed, calls, edited, plist = self.mac_installer(fixture, status)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(installed, plist + b"dev PATH added")
        self.assertTrue(edited)
        self.assertEqual(len(calls), 2)
        self.assertTrue(calls[1].startswith("--force --sign - "))

    def test_mac_installer_unknown_signature_leaves_installed_app_untouched(self):
        result, installed, calls, edited, _ = self.mac_installer("codesign: internal error", 1)
        self.assertEqual(result.returncode, 1)
        self.assertIn("cannot determine app signature: codesign: internal error", result.stderr)
        self.assertEqual(installed, b"previous installed app")
        self.assertFalse(edited)
        self.assertEqual(len(calls), 1)
        self.assertTrue(calls[0].startswith("-dvv "))

    def test_mac_installer_invalid_release_leaves_installed_app_untouched(self):
        fixture = (ROOT / "scripts/fixtures/codesign/developer-id.txt").read_text()
        result, installed, calls, edited, _ = self.mac_installer(fixture, 0, verify_status=1)
        self.assertEqual(result.returncode, 1)
        self.assertIn("invalid app signature", result.stderr)
        self.assertEqual(installed, b"previous installed app")
        self.assertFalse(edited)
        self.assertEqual(len(calls), 2)
        self.assertTrue(calls[1].startswith("--verify --deep --strict "))

    def test_intel_mac_package_builds_x86_64(self):
        for args in ((), ("x86_64-apple-darwin",)):
            with self.subTest(args=args):
                result = self.run_script("scripts/package", "Darwin", "x86_64", *args)
                self.assertEqual(result.returncode, 97)
                self.assertIn("unexpected build", result.stderr)

    def test_macos_dev_installer_stamps_the_cargo_version(self):
        checkout = self.bin / "checkout"
        for path in ("Cargo.toml", "assets/icons/torcho-app.icns"):
            destination = checkout / path
            destination.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(ROOT / path, destination)
        script = (ROOT / "scripts/install-macos").read_text()
        for absolute in (
            "/usr/libexec/PlistBuddy",
            "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister",
        ):
            self.assertIn(absolute, script)
        plist_buddy = self.bin / "PlistBuddy"
        lsregister = self.bin / "lsregister"
        self.stub(plist_buddy.name, "exit 0")
        self.stub(lsregister.name, "exit 0")
        script = script.replace("/usr/libexec/PlistBuddy", str(plist_buddy))
        script = script.replace(
            "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister",
            str(lsregister),
        )
        destination = checkout / "scripts/install-macos"
        destination.parent.mkdir(parents=True, exist_ok=True)
        destination.write_text(script)
        destination.chmod(0o755)
        target = checkout / "target/release"
        target.mkdir(parents=True)
        (target / "torcho-app").write_bytes(b"test binary")
        self.stub("cargo", '''if [ "$1" = metadata ]; then
  printf '{"target_directory":"%s"}' "$TORCHO_TEST_TARGET"
  exit 0
fi
exit 0''')
        self.stub("jq", 'printf "%s" "$TORCHO_TEST_TARGET"')
        self.stub("codesign", "exit 0")
        home = self.bin / "home"
        env = dict(
            os.environ,
            PATH=f"{self.bin}:{os.environ['PATH']}",
            TEST_OS="Darwin",
            TEST_ARCH="arm64",
            HOME=str(home),
            TORCHO_TEST_TARGET=str(checkout / "target"),
        )
        result = subprocess.run(
            [str(destination)],
            cwd=checkout,
            env=env,
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        version = re.search(r'^version = "([^"]+)"', (ROOT / "Cargo.toml").read_text(), re.M).group(1)
        plist = (home / "Applications/Torcho.app/Contents/Info.plist").read_text()
        self.assertIn(f"<key>CFBundleShortVersionString</key><string>{version}</string>", plist)
        self.assertIn(f"<key>CFBundleVersion</key><string>{version}</string>", plist)
        self.assertNotIn("<string>0.0.1</string>", plist)
        for line in (
            "<key>CFBundleExecutable</key><string>torcho-app</string>",
            "<key>CFBundleIdentifier</key><string>dev.torcho.app</string>",
            "<key>CFBundleName</key><string>Torcho</string>",
            "<key>CFBundleDisplayName</key><string>Torcho</string>",
        ):
            self.assertIn(line, plist)
        for key in ("NSMicrophoneUsageDescription", "NSCameraUsageDescription", "NSAppleEventsUsageDescription"):
            line = next(line for line in plist.splitlines() if key in line)
            self.assertIn("<string>Terminal programs running in Torcho", line)

    def test_linux_desktop_metadata_uses_torcho_brand(self):
        shell = (ROOT / "distribution/install.sh").read_text()
        for line in (
            "Name=Torcho",
            "Exec=$bin/torcho-app",
            "Icon=torcho-app",
            "StartupWMClass=torcho-app",
        ):
            self.assertIn(line, shell)
        self.assertIn('fail() { say "torcho: $*" >&2; exit 1; }', shell)

    def test_supported_installers_still_try_download(self):
        for os_name, arch in (("Darwin", "arm64"), ("Darwin", "x86_64"), ("Linux", "x86_64"), ("Linux", "aarch64")):
            with self.subTest(os=os_name, arch=arch):
                result = self.run_script("distribution/install.sh", os_name, arch)
                self.assertEqual(result.returncode, 1)
                self.assertIn("unexpected download", result.stderr)
                self.assertNotIn("Intel Macs", result.stderr)

    def test_packages_keep_full_notices_on_every_platform(self):
        checkout = self.bin / "checkout"
        for path in [
            "Cargo.toml", "LICENSE", "THIRD-PARTY-NOTICES", "bun.lock", "scripts/package",
            "scripts/task-graph-assets.mjs", "defaults/mods/task-graph/contract.js",
            "assets/task-graph/index.html", "assets/task-graph/viewer.css",
            "assets/task-graph/viewer.js", "assets/task-graph/provenance.json",
            "assets/task-graph/SPEC-VIZ-NOTICE.txt",
            "assets/icons/torcho-app.svg", "assets/icons/torcho-app.icns",
            "distribution/uninstall.ps1",
        ]:
            destination = checkout / path
            destination.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(ROOT / path, destination)
        sign = checkout / "scripts/mac-sign"
        sign.write_text("#!/bin/sh\nexit 0\n")
        sign.chmod(0o755)
        release = checkout / "target/release"
        release.mkdir(parents=True)
        for name in ("torcho-app", "torcho-app.exe"):
            (release / name).write_bytes(b"test binary")
        self.stub("cargo", "exit 0")
        for os_name, arch, target, prefix in (
            ("Linux", "x86_64", "linux-x86_64", "torcho-app"),
            ("Darwin", "arm64", "macos-aarch64", "Torcho.app/Contents/Resources"),
            ("MINGW64_NT", "x86_64", "windows-x86_64", "torcho-app"),
        ):
            with self.subTest(target=target):
                result = self.run_script(checkout / "scripts/package", os_name, arch)
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                with tarfile.open(checkout / f"dist/torcho-app-{target}.tar.gz") as archive:
                    for name in ("LICENSE", "THIRD-PARTY-NOTICES"):
                        self.assertEqual(
                            archive.extractfile(f"{prefix}/{name}").read(),
                            (ROOT / name).read_bytes(),
                        )
                    manifest = json.loads(
                        archive.extractfile(f"{prefix}/task-graph/manifest.json").read()
                    )
                    self.assertEqual(manifest["formatVersion"], 1)
                    self.assertEqual(manifest["entry"], "index.html")
                    self.assertEqual(
                        sorted(asset["path"] for asset in manifest["assets"]),
                        [
                            "LICENSE",
                            "THIRD-PARTY-NOTICES-task-graph.txt",
                            "compute.js",
                            "index.html",
                            "viewer.css",
                            "viewer.js",
                        ],
                    )
                    if target == "windows-x86_64":
                        archive.getmember(f"{prefix}/torcho-app.exe")
                        archive.getmember(f"{prefix}/torcho-app.svg")
                        self.assertEqual(
                            archive.extractfile(f"{prefix}/uninstall.ps1").read(),
                            (ROOT / "distribution/uninstall.ps1").read_bytes(),
                        )
                    if target == "macos-aarch64":
                        plist = archive.extractfile("Torcho.app/Contents/Info.plist").read().decode()
                        for line in (
                            "<key>CFBundleExecutable</key><string>torcho-app</string>",
                            "<key>CFBundleIdentifier</key><string>dev.torcho.app</string>",
                            "<key>CFBundleName</key><string>Torcho</string>",
                            "<key>CFBundleDisplayName</key><string>Torcho</string>",
                        ):
                            self.assertIn(line, plist)
                        for key in ("NSMicrophoneUsageDescription", "NSCameraUsageDescription", "NSAppleEventsUsageDescription"):
                            line = next(line for line in plist.splitlines() if key in line)
                            self.assertIn("<string>Terminal programs running in Torcho", line)
        self.stub("cargo", 'echo "unexpected build" >&2; exit 97')
        for name in ("LICENSE", "THIRD-PARTY-NOTICES"):
            notice = checkout / name
            original = notice.read_bytes()
            for state in ("empty", "missing"):
                with self.subTest(notice=name, state=state):
                    if state == "empty":
                        notice.write_bytes(b"")
                    else:
                        notice.unlink()
                    result = self.run_script(checkout / "scripts/package", "Linux", "x86_64")
                    self.assertEqual(result.returncode, 1)
                    self.assertIn(f"{name} is missing or empty", result.stderr)
                    self.assertNotIn("unexpected build", result.stderr)
            notice.write_bytes(original)

    def test_supported_packages_still_try_build(self):
        for os_name, arch in (("Darwin", "arm64"), ("Darwin", "x86_64"), ("Linux", "x86_64"), ("Linux", "aarch64")):
            with self.subTest(os=os_name, arch=arch):
                result = self.run_script("scripts/package", os_name, arch)
                self.assertEqual(result.returncode, 97)
                self.assertIn("unexpected build", result.stderr)
                self.assertNotIn("Intel Macs", result.stderr)


if __name__ == "__main__":
    unittest.main()
