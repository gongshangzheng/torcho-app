# Signing and release archives

The release workflow in `.github/workflows/release.yml` builds every target,
packs one archive per target with `scripts/package`, and publishes the archives
with a `latest.json` manifest once `ci.yml` has passed for the tagged commit.

## What an archive holds

- Linux: the `torcho-app` executable, `torcho-app.svg`, `LICENSE` and `THIRD-PARTY-NOTICES` in a `torcho-app` folder.
- Windows: `torcho-app.exe`, `uninstall.ps1`, `torcho-app.svg` and the two notice files in a `torcho-app` folder.
- macOS: `torcho-app.app` with bundle identifier `dev.torcho.app`, holding the executable, its icon and the two notice files.

An archive carries the app alone. The "Verify release archive" step of the build
job lists the archive and fails when an entry names a sidebar installer, when the
app binary is missing, or on macOS when the bundle identifier or the signature
does not match the rules below.

## macOS signing

`scripts/package` signs `torcho-app.app` through `scripts/mac-sign`.

With `APPLE_CERTIFICATE_P12` and `APPLE_CERTIFICATE_PASSWORD` set, `scripts/mac-sign`
imports the Developer ID Application certificate into a temporary keychain and
signs the bundle with the hardened runtime, a secure timestamp and the
entitlements in `scripts/macos-entitlements.plist`: JIT, audio input, camera and
Apple events.

Without those secrets, `scripts/mac-sign` signs the bundle ad hoc with
`codesign --force --sign -`. The result is a valid ad hoc archive with no
hardened runtime and no entitlements, so a tag pushed from a repository without
Apple credentials still produces an installable app.

The `sign-macos` job runs `scripts/mac-sign` again on the downloaded artifact and
repacks it. Publishing runs when `sign-macos` is skipped, and stops when it fails;
a skipped job leaves the archive with the signature that `scripts/package` gave it.

## Notarization

Torcho releases are not notarized. The workflow has no `notarytool` step and no
App Store Connect API key secrets. macOS Gatekeeper therefore reports a
downloaded build as coming from an unidentified developer for an ad hoc
signature, and warns that Apple cannot check it for malicious software for a
Developer ID signature. The app still launches once the quarantine flag is
cleared.

Inspect an installed bundle with:

```sh
codesign -dvv ~/Applications/torcho-app.app
codesign --verify --deep --strict ~/Applications/torcho-app.app
/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' ~/Applications/torcho-app.app/Contents/Info.plist
```

The identifier must print `dev.torcho.app`. The signature block prints
`Signature=adhoc` for an ad hoc build and `Authority=Developer ID Application: ...`
for a signed one.

## Quarantine after a browser download

Files fetched by `curl` do not carry the quarantine flag, so
`distribution/install.sh` installs a launchable app. A bundle that arrives through
a browser download or a chat client does carry the flag, and macOS blocks its
first launch. Clear it with:

```sh
xattr -dr com.apple.quarantine ~/Applications/torcho-app.app
```

`distribution/install.sh` also clears the flag on the bundle it unpacks, before it
signs the bundle. The permissions macOS records for each signature kind are
covered in [macOS permissions](macos-tcc.md).

## Installer behavior

On macOS, `distribution/install.sh` inspects the bundle with `codesign -dvv`. A
bundle with a Developer ID signature is verified with `codesign --verify --deep
--strict` and installed unchanged. An ad hoc or unsigned bundle gets the install
folder and Homebrew paths added to `LSEnvironment:PATH` in its `Info.plist` and
is signed ad hoc again, so Finder launches find `herdr-core`. An unknown
signature stops the installer before the installed app is touched.

## Windows signing

The `sign-windows` job signs `torcho-app.exe` with Azure Artifact Signing when the
repository variable `AZURE_SIGNING_PROFILE` is set, and repacks the archive. While
the variable is unset the job is skipped and the archive ships unsigned.

## Update checksums

`latest.json` carries a SHA-256 checksum per archive, and the installer and the
in-app updater compare the download against it. That checksum detects a damaged
download from the same release service; the app does not verify a separate
signature on the manifest. See [Security and privacy](security.md).

[Back to Torcho](../README.md)
