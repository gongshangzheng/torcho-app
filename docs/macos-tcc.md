# macOS permissions (TCC)

Torcho hosts terminals, so programs running inside it ask macOS for access to
the microphone, the camera and other apps. macOS attributes those requests to
Torcho and stores the grant in System Settings → Privacy & Security.

## Usage descriptions in the bundle

`scripts/package` writes three usage descriptions into the bundle's `Info.plist`:
`NSMicrophoneUsageDescription` for voice input in terminal programs, `NSCameraUsageDescription` for
camera use, and `NSAppleEventsUsageDescription` for AppleScript control of other apps.
A prompt triggered by a terminal program names Torcho, because macOS charges the
request to the app that owns the process.

## Identifier and signing identity

macOS records a grant against the bundle identifier and the code requirement of
the signed app. `torcho-app.app` uses the identifier `dev.torcho.app` on every
release, so the identifier stays the same across updates.

With a Developer ID signature, the code requirement names the signing team and
the identifier. Grants for Microphone, Camera and Automation therefore survive an
update, and macOS does not ask again.

An ad hoc signature has no identity beyond the bundle's own hash. Each build and
each ad hoc signature produces a new hash, and the installed copy is signed again
by `distribution/install.sh` after the installer adds the PATH entry to its
`Info.plist`. After such an update macOS may ask for Microphone, Camera or
Automation access again; grant it in the prompt.

## Switching from herdr-app

`herdr-app` used the bundle identifier `dev.herdr.app`. macOS treats `torcho-app`
as a different app, so grants recorded for `herdr-app` do not apply to it. After
the first launch of `torcho-app`, open System Settings → Privacy & Security and
grant Microphone, Camera and Automation access to Torcho again. Full Disk Access
or Screen Recording, if `herdr-app` had them, need the same grant for
`torcho-app`.

Settings and mods stay behind for the same reason: the fork reads its own app home,
`~/.config/torcho-app`, as [README](../README.md) describes.

## Clearing a grant

`tccutil` drops the recorded grants for the bundle, and the next request prompts
again:

```sh
tccutil reset Microphone dev.torcho.app
tccutil reset Camera dev.torcho.app
tccutil reset AppleEvents dev.torcho.app
tccutil reset All dev.torcho.app
```

`tccutil` changes only the user's own database; an app launched through a remote
session prompts on the machine where it runs.

## First launch after a download

A build that arrives through a browser download carries the quarantine flag, and
macOS refuses to launch a bundle that carries it. Clear the flag before the first
launch:

```sh
xattr -dr com.apple.quarantine ~/Applications/torcho-app.app
```

`distribution/install.sh` clears the flag on the bundle it installs, so an
install through the script needs no extra step. Torcho releases are not notarized;
[Signing and release archives](signing.md) covers what the signature contains.

[Back to Torcho](../README.md)
