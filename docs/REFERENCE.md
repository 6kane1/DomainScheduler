# Domain OS Toolbox: reference

**English** | [Русский](REFERENCE.ru.md) | [README](../README.md) | [History](HISTORY.md)

How every tool works, its limits, the build, where the data is stored and how the update keys are rotated.

## What it does

The window: the list of tools at the left (all, favourites or recent), the open tool at the right, the sections as
tabs in the header, search with Ctrl+K. The start page shows the state of Game threads with **Turn on** and
**Undo everything**. Settings and updates are in **Parameters** (the button next to the search). The tray icon opens a
small panel with the session, the Game threads switch and Open / Undo everything / Exit.

The graphics card draws the window (the processor does when there is no graphics driver). The background is a slow
light (`app/src/light.h`: two passes at a third of the window's size), and the colour lines run by its clock. It stands
still while a game runs, when another window is in front, on battery, with the animation effects of Windows off and with
**Parameters > Moving background** off; with the window in the tray nothing is drawn. Measured on a 7800X3D and an
RTX 5060 at 60 frames a second: 36 ms of one thread per second and 0.6 % of the card. The open window takes about 70 MB
of memory.

23 tools:

**Optimization**
- **Game threads**: the switch of the thread optimizer. While a game of the list runs, its threads get the
  priorities of its profile's rules; the rules are applied again every 2 seconds in the first two minutes, then every 10 seconds.
  Turned off, the game's threads get their own values back.
- **Game profile**: the list of games and the process part of each profile (process class, disk priority, memory
  priority, power saving, priority boost). `cs2.exe` is on the list by default; games found through the records of
  Steam, Epic, GOG, EA, Ubisoft, Battle.net, Riot and Xbox can be ticked, and any program can be added. The factory
  profile of `cs2.exe` keeps the class, disk and memory priority at the Windows defaults, switches the game's power
  saving (EcoQoS) off and leaves the priority boost as Windows has it.
- **Thread rules**: the rules of the game's profile, top-down; the first rule that fits a thread wins. A rule finds
  threads by thread name or by module with a pattern, and can be edited, switched off, deleted or added. The factory
  rules of CS2: `MainThrd` Highest, `D3D11RenderThread` and `GlobPool` Above normal, the threads of `embree3.dll` and
  `phonon.dll` Lowest, of `video64.dll` Below normal; no preferred core. A game without a factory profile starts with
  no rules: its threads are not changed until you add some.

**Cores** (everything here is off by default)
- **Game mask**: processor sets (soft): Windows prefers these cores for the game; the game and its anti-cheat can
  still use others.
- **Process affinity**: hard affinity: the game cannot run on other cores.
- **Programs**: own cores for single programs, only while a game runs.
- **Interrupts**: which core a device is served on. A 5-second check that only measures; writing saves the current
  values first and restarts the device; put all back. Never while a game runs.
- **Core reserve**: Windows keeps ordinary programs off the reserved cores. Only the non-game cores of a processor
  with a checked split (two-die X3D, Intel hybrid); needs a restart of Windows.
- **CPU topology**: cores, threads and caches of this processor (display only).

**Graphics**
- **Graphics card**: a careful overclock with profiles (see [GPU overclock](#gpu-overclock)).
- **NVIDIA driver**: the driver's 3D settings with a backup, Restore backup and .nip import and export (see
  [NVIDIA driver settings](#nvidia-driver-settings-since-210)).

**Cleanup**: update cache, temporary files, error reports older than 7 days, program caches (Discord, Steam,
browsers), shader caches, recycle bin. Only by a button and never while a game runs; files a running program holds
are left.

**System**
- **Power plan**: the Windows power scheme.
- **System changes**: Windows settings, each with a way back.
- **Autostart**: programs Windows starts at logon. Switch an entry off like Task Manager does or delete it with a
  kept copy; entries of Windows, security software, anti-cheats and of Toolbox itself are locked.

**Profiles**: snapshots of the Toolbox settings (the games with their profiles and rules, the game mask and
affinity, the programs with their cores, the favourites), to a file in Downloads and back. Nothing of Windows is in
a profile.

**Journal**: the action journal (what the program did, line by line) and **Put everything back**.

![Domain OS Toolbox: the lower part of the list: cleanup, power plan, graphics card, NVIDIA driver, system changes, autostart](media/toolbox-list-en.png)

System-critical processes, anti-cheat processes and games under a kernel anti-cheat are never opened or changed
(for the exceptions see [Honest limits](#honest-limits)).

No kernel driver, no DLL injection, no hooks, no memory patching — only documented Windows APIs
(thread and process priority, priority boost, I/O and memory priority, power throttling, CPU Sets, affinity,
interrupt affinity policy, NVAPI and the AMD driver interface for the graphics tools). Nothing leaves the machine.

## Requirements

- Domain OS: the playbook installs Toolbox; it needs Windows 11 Pro 25H2 or 26H2 (builds 26200, 26300), x64
- Administrator rights (the program asks for them at start, unless the playbook option that removes the UAC prompt
  was ticked)
- No runtime to install: one static exe (about 7 MB) in `C:\Program Files\Domain OS`

## Quick start

1. Open **Domain OS Toolbox** (desktop or Start menu shortcut; with the playbook's autostart it is already in the
   tray).
2. Open **Game threads** and press **Turn on**, then start the game. CS2 works with its factory profile; for another
   game tick it in **Game profile** and add its rules in **Thread rules**.
3. To undo everything: **Turn off**, **Undo everything** (start page and tray; **Put everything back** in the Journal section does the same), or Exit from the tray.

## How to check the effect

1. Pick a repeatable scene (the same map, the same demo or benchmark run).
2. Record 1% low, 0.1% low and p99 frame time with CapFrameX or PresentMon — three runs with
   Game threads off, three with it on, the same number of runs each.
3. Compare the *typical* values. A difference of a few percent is noise.
4. If the lows did not improve on your system, the program has nothing to give you there — turn it
   off; nothing stays changed.

## Honest limits

- Only CS2 has a factory profile. Other games need rules you write and measure yourself.
- Measured on one PC (Ryzen 7 7800X3D, RTX 5060, CS2). Other machines will differ.
- If the GPU is the bottleneck, CPU scheduling has little to change.
- The Cores tools, the overclock on AMD cards and the NVIDIA driver tool on cards other than the author's were
  checked by tests and screenshots, not on many real PCs.
- CS2 under FACEIT is found and handled, but FACEIT AC refuses access to its threads: the thread rules do not apply
  there, and the journal names what was refused. This is no promise of compatibility. Games under other kernel anti-cheats (Vanguard, EasyAntiCheat, BattlEye and others) are not opened. Since
  2.0.2 the user can allow six Easy Anti-Cheat games and VALORANT (the game mask only) with two switches in Game
  profile, off by default and each with its own warning. Neither Epic nor Riot approved that: the account can be
  banned, with Vanguard also the PC. Check the rules of your league or platform before using any third-party tool.
- The program runs with administrator rights (without a UAC prompt only if that playbook option was ticked; off by
  default since playbook 2.1.9). Everything it
  restores or acts on by itself is kept where only administrators can write (see below), and every restored value is
  checked against what the program itself writes. Since 1.17.0 the program is one static exe with no runtime host:
  nothing is unpacked into `%TEMP%` at start (the C# Toolbox 1.16.x and older had its .NET host unpack native
  libraries there on the first start of a run). With UAC prompts switched off, any program of an administrator account
  can get administrator rights anyway; these protections matter most when UAC prompts are on.

## GPU overclock

The **Graphics card** tool (Graphics section; its feature flag `gpu-oc` is open by default since 1.16.0, and nothing is written until you apply a profile)
offers a small, careful overclock with named profiles, one of which can be applied at every start.

- **NVIDIA** (through the NVIDIA driver): core and memory clock offsets and the voltage boost (0–100 % of what the
  maker allows). Since 2.1.1-test2 also an **undervolt mode**: the core offset plus a graphics clock limit (NVML),
  with a pending marker, a 2-minute confirmation and a revert on a driver reset (see Project status); since
  2.1.1-test6 the memory clock offset too, in the same confirmation.
- **AMD Radeon** (through the AMD driver's own interface, `atiadlxx.dll`, installed with every Radeon driver):
  - RX 5000/6000/7000/9000 (Overdrive8): the maximum GPU clock, the maximum memory clock, the power limit (percent)
    and, where the driver offers it, a voltage offset — lowering only (undervolt), never raising;
  - Polaris RX 470/480/570/580/590 and Vega 56/64 (OverdriveN): the clock of the top performance state of the GPU and
    of the memory, and the power limit. The lower states and every voltage are written back exactly as the driver
    reports them.
  - Only active adapters of a physical card are used (one per card; integrated Radeon graphics are left out).
- Clocks are stored as **offsets from the card's stock values** for both makers (on AMD: from the stock maximum clock
  the driver reports, read again at every apply), so a profile never holds an absolute clock. Every value is cut to
  the range the driver reports, to its step and to the program's own caps (+300 MHz core, +1500 MHz memory, never
  below −300 MHz), and is read back after writing.
- **Reset to stock** writes the driver's own stock values (AMD Overdrive8: the driver's reset flag with its defaults;
  OverdriveN: the driver's stock state table, power limit back to automatic). It reads everything fresh, so it also
  works after a failed apply or in a new session.
- **Apply at start** re-applies the marked profile only on a card of the maker it was saved for, and never after
  Windows went down unexpectedly since the last apply (blue screen, freeze with a power-off): the crash guard is the
  same for both makers. Values that crashed Windows are remembered (since 1.16.0 Test 1): marking the same values or
  higher for the start again asks first, with "No" as the default, and the profile shows the date of the crash.
- No fan control, no memory timings, no process is closed. If the driver or its overclocking interface is missing,
  the page says so and nothing is written. AMD support is new in 1.15.0 Test 1.5 and has not yet been run on real
  Radeon cards: please report your card, driver version and what the page showed.

## NVIDIA driver settings (since 2.1.0)

The **NVIDIA driver** tool (Graphics section) reads and writes the driver's 3D settings the way NVIDIA Profile
Inspector does (NVAPI DRS in `nvapi64.dll`; `core/src/gpu/nv_drs.rs`, the window in `app/src/shell_tools.cpp`).

- **Profiles**: the base profile (all games) or the profile of a game from the Toolbox game list; a missing program
  profile is created on the first write ("Domain OS game.exe").
- **117 settings in 10 sections** (frames and latency, G-SYNC, antialiasing, textures, DLSS, frame generation, image,
  power/memory/shaders, compatibility, indicators), each with a short plain description in English and Russian and
  a level (basic, advanced, service). Settings of the profile outside the catalog are listed as they are.
- **Safe writes**: nothing is written until Apply, which lists every change first. Before the first change of a
  setting its original state (absent, NVIDIA's value or a user value) goes to `nvidia-backup.json` in the state
  folder; **Restore backup** returns all of them. Every write is read back; a value the driver did not keep is put back.
- **.nip import/export** in NVIDIA Profile Inspector's format (UTF-16 XML): Import opens the Windows Open dialog,
  Export writes to Downloads; the import shows a preview of every change and writes DWORD, binary and string values.
- Driver settings only: no game process is opened, so it is the same for games under an anti-cheat.
- The catalog `core/res/nvidia/settings.json`: sections, names and descriptions are ours; the setting ids and value
  lists come from NVIDIA Profile Inspector (MIT License, Copyright (c) Orbmu2k).
- Run on the author's PC (RTX 5060) since 2.1.0-test8; other cards and drivers are not checked yet. The automated
  tests use a driver in memory.

## Build from source

The source of the native Toolbox (1.17.0 and newer). It is published in `toolbox/` of
[6kane1/DomainOS](https://github.com/6kane1/DomainOS) and at the root of
[6kane1/DomainScheduler](https://github.com/6kane1/DomainScheduler); the C# source of 1.16.x and older stays on branch
`csharp` of 6kane1/DomainScheduler.

### Layout

```
core/                Rust crate dos_core: all the logic; a static library for the exe (libdos_core.a), an rlib for the tests
  src/base           shared types, settings, translations, log, feature flags, the state folder, the version
  src/native         Windows calls behind a trait, and the fake Windows the tests run against
  src/topo           processor topology, core masks, core split, interrupt layout, core reservation
  src/engine         priorities, background layer, guard (denylist, anti-cheats), session, built-in tables
  src/auto           Auto, Dynamic Top-5, burst guard, tuner, HUD, the Check page's statistics
  src/etw            kernel traces: DPC/ISR, frames, wait probe, Check trace, Thread map trace
  src/system         store, updater, autostart, boot guard, legacy import, system changes, devices, maintenance
  src/gpu            GPU overclock (NVIDIA, AMD) and its profiles; NVIDIA driver settings (nv_drs.rs)
  src/ffi            the C ABI for the app (header app/src/dos_core.h): the long-lived objects, start-up, command line,
                     single instance, update hand-over
  res/               embedded into the exe: lang/ (en.json, ru.json, tables.json, threads.ini), ru.native.json,
                     nvidia/settings.json (the NVIDIA driver catalog)
  tests/             integration tests (parity_gaps.rs), signature test samples (data/sigsample)
threadmap/           Rust crate threadmap: the Thread map logic (graph, history, layout), linked into dos_core (threadmap.h);
                     the Thread map page is not in the window since 2.0.0
app/                 the window: C++20, Dear ImGui + DirectX 11 + Win32; no logic, everything that decides or changes
                     something is a call into the core
  src/               shell (main, window chrome, sidebar, theme, widgets, tray, error popup, charts, bridge to the core)
  src/pages/         one file per page
  src/app.rc         icon, manifest, embedded fonts
  third_party/imgui  Dear ImGui 1.92.9b (vendored, with its LICENSE.txt)
  res/               app.ico, app.manifest (administrator, per-monitor DPI v2), Fonts/ (Golos Text, Inter, JetBrains Mono)
tools/sync-lang.sh   refreshes core/res/lang from the C# source
build.sh             the whole build
LICENSE
```

### Toolchain and build

The Windows exe is cross-built on Linux:

- Rust **1.100.0** with the target `x86_64-pc-windows-gnullvm`;
- **llvm-mingw 20260922** (`llvm-mingw-20260922-ucrt-ubuntu-22.04-x86_64`): `x86_64-w64-mingw32-clang++`, `windres`,
  `llvm-strip`.

`./build.sh` runs, in this order: `cargo test` (core with `--features testsupport`, threadmap), `cargo build --locked
--release --target x86_64-pc-windows-gnullvm` (the static library `libdos_core.a`), then `x86_64-w64-mingw32-clang++`
compiles Dear ImGui and `app/src`, `windres` compiles `app/src/app.rc`, everything is linked into one static exe and
`llvm-strip` strips it. The result is `out/DomainScheduler.exe` (about 7 MB).

| Option | What it does |
|---|---|
| `./build.sh --no-test` | skips `cargo test` |
| `OUT=path/DomainScheduler.exe` | where the exe is written (default `out/DomainScheduler.exe`) |
| `OBJ=folder` | the folder for the C++ object files (default `obj`, deleted after the build) |
| `CARGO_TARGET_DIR=folder` | Cargo's own build folder (with `OBJ`: several builds side by side) |
| `MINGW=path` | the `bin` folder of llvm-mingw (default `~/sdk/llvm-mingw-20260922-ucrt-ubuntu-22.04-x86_64/bin`) |
| `NO_CORE=1` | the app alone on `app/src/core_stub.cpp`, no Rust build (for work on the window only) |

`RUSTUP_HOME` and `CARGO_HOME` default to `~/sdk/rust/rustup` and `~/sdk/rust/cargo`.

**The version has one source:** `version` in `core/Cargo.toml`. The program reads it at build time
(`env!("CARGO_PKG_VERSION")`), and the build writes it into the exe's file properties (VERSIONINFO).

**Shared resource files:** `core/res/lang/{en.json,ru.json,tables.json,threads.ini}` are the same translations, built-in
tables and thread names as in the C# Toolbox, vendored here; `tools/sync-lang.sh` refreshes them from the C# source.
Texts that only the native Toolbox has are translated in `core/res/ru.native.json`, which is merged over `ru.json` at
start.

Third-party code: the Rust crates serde, serde_json, sha2, p256, aes-gcm, base64, indexmap and windows-sys (exact
versions in `Cargo.lock`), Dear ImGui 1.92.9b (MIT), the Inter and JetBrains Mono fonts (SIL Open Font License 1.1,
embedded into the exe).

### Tests

```
cd core && cargo test --locked --features testsupport   # unit tests and tests/parity_gaps.rs
cd threadmap && cargo test --locked
```

A Windows build of the tests runs the core tests too (a few exist only on Windows). The logic runs
against a fake Windows, so nothing on the PC is changed. On GitHub, `tests.yml` runs these tests on Ubuntu (area G of
`tests/run-all.py`) and on windows-latest.

### Proof that an exe is built from this source

`.github/workflows/toolbox-build.yml` of 6kane1/DomainOS builds Toolbox on GitHub's machines (ubuntu-latest): the
pinned toolchain (`.github/actions/native-toolchain`, llvm-mingw checked by SHA-256), the tests first, the crates exactly
as in `Cargo.lock` (`--locked`), build paths taken out of the exe (`--remap-path-prefix`). Every exe gets a signed
build-provenance attestation and an attested SPDX SBOM (`tools/make-sbom-native.py`: the crates, Dear ImGui, the fonts,
the build tools). Check any copy with the GitHub CLI:

```
gh attestation verify DomainOS-Toolbox-<version>.exe -R 6kane1/DomainOS
```

## Compatibility with the C# Toolbox

The native Toolbox replaces the C# one (WPF, .NET 8, up to 1.16.x) and keeps everything other parts of Domain OS rely
on: the exe name `DomainScheduler.exe`, the install folder `C:\Program Files\Domain OS`, the scheduled task
`DomainScheduler`, the settings in `HKCU\Software\DomainScheduler` and `HKLM\SOFTWARE\Domain OS\Toolbox`, the state
folder `%ProgramData%\Domain OS Toolbox` with the same files, the same command-line switches (`--auto on|off|status`,
`--auto-mask`, `--after-update` and the others) and the same update signature keys. The playbook and Undo work with both.

**Update feeds:** the native Toolbox reads `update/stable-native.json` and the sealed test feed `update/test-native.bin`.
The C# Toolbox 1.16.x keeps reading `update/stable.json` and `update/test.bin`; a C# Toolbox
is **not** updated to the native one by itself: the native one comes with Domain OS Setup.

**Domain OS updates (native Toolbox):** a newer Domain OS in the feed shows as a card. "Download" fetches
`DomainOS-Setup.exe` from the signed list, checks its size and SHA-256 and starts it; Setup installs the update with the
options of last time.

## Where things are stored

- **State folder** `%ProgramData%\Domain OS Toolbox` — presets, profiles, GPU profiles, the backups of device,
  registry, power and core-reservation changes, the crash-safe session file, the device boot guard, the log and update
  downloads (`Updates`); `native` holds the native libraries the C# Toolbox 1.16.x and older unpacked (the native
  Toolbox has none to unpack). Only SYSTEM and Administrators can change anything in it; other accounts can read it. Its owner and permissions are checked at every start: a folder
  someone else could have written to is renamed `…untrusted-<time>`, never read, and a fresh one is made.
- **Settings that make the program act by itself** (feature flags, the GPU overclock at start, one-shot clean-ups):
  `HKLM\SOFTWARE\Domain OS\Toolbox` (administrators only).
- **Window preferences** (language, position, charts, watchlist, mask choices): `HKCU\Software\DomainScheduler`.
- Autostart: Task Scheduler task `DomainScheduler`.
- **Parameters → Factory reset** removes all of the above.

Versions before 1.15.0 Test 1.3 kept their data in `%LOCALAPPDATA%\DomainScheduler`, which any program of your
account can change. At start the program takes those files over once — only entries it could have written itself (a
planted entry is dropped and named in the log) — and renames the old files `*.migrated`. The feature flags and the
one-shot markers are copied from HKCU to HKLM once the same way. A GPU profile that was marked "apply at start" is
not applied from the old file as it is: at the first start the program asks once, in its own window and with the
profile's values shown, whether to keep applying it at start (Yes keeps the mark, No drops it; the profile stays).

Every backup is checked again when it is restored: only the keys, value names, types and ranges the program writes
are put back; anything else is refused and logged. Child processes (PowerShell, schtasks, bcdedit, wevtutil…) are
started from System32 by their full path; PowerShell runs without a profile and sees only Windows' own modules, and
no value is ever put into a command line as text.

## Update keys and key rotation

Update feeds (`update/stable-native.json`, the sealed test feed `update/test-native.bin`; the C# Toolbox 1.16.x reads
`update/stable.json` and `update/test.bin`) are signed with ECDSA P-256; the `.sig` next to each is the base64 DER
signature over SHA-256, made by `DomainOS/tools/sign-feed.sh`. Toolbox trusts a short list of public keys
(`Updater::trusted_keys()` in `core/src/system/updater.rs`): a feed is accepted when its signature checks with **any**
of them. The `.sig` format has not changed and carries no key id, so feeds signed with the main key keep working for every Toolbox
version in the field; the new code simply tries each trusted key.

| Key | Id (SHA-256 of the public key, first 16 hex) | Where the private half lives |
|---|---|---|
| main | `824da223f01c0905` | the author's PC (plus an offline backup copy) |
| backup | `a807a74083942dde` | offline only (USB stick / paper) |

`Updater::REVOKED_KEY_IDS` lists keys that must never be trusted again. It is checked against the fingerprint computed
from the key itself, so a revoked key is refused even if it is still listed as trusted.

**If the main key leaks or is lost:**

1. Stop signing with it. Make a new key pair: `openssl ecparam -name prime256v1 -genkey -noout | openssl pkcs8 -topk8
   -nocrypt -out NEW.pem` (`chmod 600 NEW.pem`); its public key: `openssl pkey -in NEW.pem -pubout -outform DER | base64 -w0`.
2. In `core/src/system/updater.rs` the old backup becomes `PUBLIC_KEY` (main), the new key becomes
   `BACKUP_PUBLIC_KEY`, the ids in `trusted_keys()` are updated (the test `built_in_key_list_is_consistent` checks
   them), and a leaked key's id goes into `REVOKED_KEY_IDS`. Build and test that Toolbox. The C# Toolbox 1.16.x still
   reads `update/stable.json` and trusts the same two keys: make the same change in its `Updater.cs` (branch `csharp`
   of 6kane1/DomainScheduler) and ship that build in `stable.json`.
3. Sign the feeds that ship them with the backup key:
   `DOMAINOS_SIGNING_KEY_BACKUP=/path/on/usb.pem sign-feed.sh --backup update/stable-native.json` (also
   `test-native.bin`, `stable.json`, `test.bin`). Installed versions already trust the backup key, so they accept the
   feed and update to the version that no longer trusts the compromised key.
4. The old backup is now the main signing key; keep `NEW.pem` offline as the next backup; delete every copy of the
   compromised key.

If only the backup key is lost or leaked, ship a Toolbox with a new `BACKUP_PUBLIC_KEY` (and the old backup id in
`REVOKED_KEY_IDS` if it leaked), signed with the main key as usual.

**Telling users (the same day a key leak is known):** a revocation reaches a PC only with the Toolbox update that
carries it, so until then a leaked key could sign a fake feed. To shorten that window:

1. Pin a short notice in the Discord channel **announcements**, open a GitHub security advisory in
   6kane1/DomainOS and put a banner on the website: which key id leaked, since when, and what to do.
2. What users do: update Toolbox at once (Update in Parameters), or, until the fixed version is out, turn off
   *Check for updates* in Parameters and install nothing offered by Toolbox; the website and GitHub Releases (verify
   with `gh attestation verify`) stay the trusted source.
3. Publish the fixed Toolbox (signed with the backup key) as soon as it is built, and say so in the same places.
4. Afterwards: in the changelog, name the revoked key id and the new key ids, and what happened.
