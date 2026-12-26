# Android upgrade fixture

The fixture exercises the upgrade from Android `0.2.0-m1` (version code 2)
to `1.0.0-rc.5` (4). Both debug builds and their instrumentation runners use
the same build machine's debug signature. The application id is
`io.github.proxyboy228.shellpp.run21migration`. The current build enables
the suffix only for debug with `-PshellppMigrationTest=true`. No release
signing configuration or data from a real installation is needed.

## Preparation

Use the [Android build prerequisites](README.md), Git for Windows, Docker
and a dedicated API 37 x86_64 emulator. Start the AVD in English. Its name
must start with `ShellppRun21`. Run 21 used `ShellppRun21Temp`, serial
`emulator-5678`, 4 virtual CPUs, 720 × 1600 pixels and 280 dpi. Disable
animations on the test AVD. Close other builds of the current Android
project first because the two debug variants write to the same output paths.

Prepare the M1 source once in a **new** directory. Run from the repository
root in a child PowerShell session with the Android JDK and SDK configured.
The only source change to M1 is the test package id. Keep the Kotlin
namespace unchanged for JNI.

```powershell
$ErrorActionPreference = 'Stop'
$old = Join-Path $PWD 'target\run21\migration-old'
if (Test-Path -LiteralPath $old) { throw 'Choose an empty M1 destination' }
New-Item -ItemType Directory -Path $old -Force | Out-Null
$zip = "$old.zip"
git archive --format=zip -o $zip 3e13babe75a41cc96d995a08b3a3d06cb213cd3a
if ($LASTEXITCODE) { throw 'M1 archive failed' }
Expand-Archive -LiteralPath $zip -DestinationPath $old
$gradle = Join-Path $old 'apps\android\app\build.gradle.kts'
$text = [IO.File]::ReadAllText($gradle)
$text = $text.Replace('applicationId = "io.github.proxyboy228.shellpp"',
                      'applicationId = "io.github.proxyboy228.shellpp.run21migration"')
[IO.File]::WriteAllText($gradle, $text, [Text.UTF8Encoding]::new($false))
Push-Location (Join-Path $old 'apps\android')
try {
    $env:CARGO_BUILD_JOBS = '2'
    .\gradlew.bat assembleDebug assembleDebugAndroidTest --max-workers=2
    if ($LASTEXITCODE) { throw 'M1 build failed' }
} finally {
    Pop-Location
}
```

## Run

With the M1 debug pair ready and the current project's Gradle dependencies
cached, run the following command from the current repository root.

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File apps\android\verify-mobile-interactions.ps1 -OldRepo "$PWD\target\run21\migration-old" -Serial emulator-5678 -Avd ShellppRun21Temp
```

This builds the current debug pair offline, runs `verify-migration.ps1`
with `-DisplayChecks`, then restores the standard debug APK outputs. For
a prebuilt migration pair, run `verify-migration.ps1` directly with the
same three parameters. Its default run skips the fifth class.

The script checks the AVD name, API level, package ids, application version
codes and absence of an existing test sandbox. Every adb command specifies
the emulator serial. One temporary OpenSSH server and a random vault
password are used throughout. Each instrumentation class starts a new
process.

1. `VaultFirstRunTest` on M1 creates the vault, group and host with inherited
   SSH settings, saves the server key and runs a command. The new APK pair
   is installed with replacement enabled, retaining the app data.
2. `VaultAfterRestartTest` checks the locked vault, rejection of a wrong
   password, correct unlock, group and host, then locks and unlocks again.
3. `MigrationTest` checks the known host entry, generates an Ed25519 key in
   the upgraded vault, and reconnects using the saved credentials without
   auto-accepting new host keys. It verifies a unique command's output.
4. `MobileFlowsTest` reads back the new key, opens SSH with two key rows,
   stops the activity while output arrives, checks for zero background
   snapshots, resumes and recreates the activity, searches both matches
   in scrollback, then jumps to the latest output. It fills the history,
   verifies that the highlight still points to the same absolute line after
   more output, stops and resumes twice more, and checks that a background
   lock routes the activity to password unlock without taking a snapshot.
5. `MobileDisplayTest` selects Russian for this test package, checks the
   navigation and host filters, rotates the terminal activity, checks
   the compact row and native grid, changes the terminal font from 11 to
   18 sp and swipes through scrollback. The app locale is restored at exit.

The fixture removes the instrumentation package and the migration package,
stops its OpenSSH container and removes the generated credential files.
The emulator stays running for further tests.

## Search and profiling

The native snapshot appends an unsigned 64-bit little-endian count of
evicted rows after the Rust timing field. Search returns that count, the
screen height and the alternate-screen flag along with its match. The
view clears a stale highlight on a frame with a changed buffer origin,
history depth, screen type or dimensions. After 180 ms without such a
change the bar searches again. Only coordinates, counts and flags return
from the search call. The text stays in the terminal model.

In `SnapshotTimingTest`, `snapshotsOver2ms` and `drawsOver8ms` count individual
frames that exceeded their budgets. The assertions still apply the original
limits to the averages. These extra counters exclude the stopped activity
checks, which assert an exact snapshot count of zero.

## Limits

M1 exposed `keys_list` but no SSH key generation, key import or sync setup
in its Android core dispatcher. The personal key in this test is created
**after** the upgrade. The persisted M1 key is the server's known host
key. Current-version sync, fingerprint and SFTP are covered separately by
`scripts\verify-android.ps1 -Emulator`. An activity restart and a fresh
instrumentation process do not simulate a one-hour network outage or a
real radio handoff. Physical battery, heat and Bluetooth keyboard behavior
require separate device testing.
