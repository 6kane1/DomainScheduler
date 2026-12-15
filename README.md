# DomainScheduler

**English** | [Русский](README.ru.md)

![Domain OS Toolbox 2.1.2: the list of tools, with the thread rules of CS2 open in the detail panel](docs/media/toolbox-en.png)

**Website:** [6kane1.github.io/DomainOS](https://6kane1.github.io/DomainOS/) · **Guides:** [CS2 stutters](https://6kane1.github.io/DomainOS/guide-cs2-stutter.html) · [1% low and 0.1% low](https://6kane1.github.io/DomainOS/guide-1-percent-low.html) · [DPC latency](https://6kane1.github.io/DomainOS/guide-dpc-latency.html) · **[Discord](https://discord.gg/wBGsV7WEpm)**

The source of **Domain OS Toolbox** (`DomainScheduler.exe`), the user-mode program of the
[Domain OS](https://github.com/6kane1/DomainOS) playbook. While a game runs it sets the priorities of the game's own
threads by the rules of the game's profile. Everything else in it (cores, cleanup, power plan, graphics card, NVIDIA
driver settings, Windows settings, autostart) is a separate tool that acts only when you use it. Its goal is
**steadier frame times** — better 1% and 0.1% lows and a more even frame pacing — not a higher average FPS.

Current version: **2.1.2** (15.12.2026), shipped with Domain OS 2.5.2 and Domain OS Setup 1.0.0. Toolbox is installed only with
Domain OS Setup and runs only on Domain OS: on any other Windows the window shows a lock screen and changes nothing. The exe
is not offered as a download of its own; the copy attached to the GitHub release is the source of Toolbox's own update.

Since 1.17.0 it is a native program: the logic is a Rust library, the window is C++20 with Dear ImGui and
DirectX 11, and both are linked into one static `DomainScheduler.exe` of about 8 MB. It keeps the storage, the
command-line switches and the scheduled task of the C# Toolbox 1.16.x (see
[Compatibility with the C# Toolbox](#compatibility-with-the-c-toolbox)).

> **Read this first**
> - **Average FPS does not go up.** The program does not make the CPU or GPU faster. It works on
>   the worst frames: 1% low, 0.1% low, p99 frame time.
> - **Not every PC benefits.** On some builds the difference is within measurement noise, and on
>   some it can be negative. Measure on your own system (see [How to check the effect](#how-to-check-the-effect)).
> - **Only the game's own threads are changed.** Since 2.1.0 Toolbox never lowers Windows or background programs:
>   on the author's PC lowering them made the game's frame times worse, so that layer was removed.
> - Steadier frame times also mean a more *consistent* input-to-screen delay. The program does not
>   measure or reduce input latency directly.
> - Everything is reverted when the game closes, when you turn it off, and when you exit. After a
>   crash the next start restores what was changed. **Put everything back** (Journal section) returns it at once.

## What it does

The window is a list of tools: the sections at the left, the tools in the middle, everything about the chosen tool
at the right; search (Ctrl+K), favourites and recent tools at the top. Settings and updates are in **Parameters**
(the button next to the search). The tray icon opens a small panel with the session, the Game threads switch and
Open / Put all back / Exit. 23 tools:

**Optimization**
- **Game threads**: the switch of the thread optimizer. While a game of the list runs, its threads get the
  priorities of its profile's rules; the rules are applied again every 2 seconds, so new threads are picked up.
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

![Domain OS Toolbox 2.1.2: the lower part of the list: cleanup, power plan, graphics card, NVIDIA driver, system changes, autostart](docs/media/toolbox-list-en.png)

System-critical processes, anti-cheat processes and games under a kernel anti-cheat are never opened or changed
(for the exceptions see [Honest limits](#honest-limits)).

No kernel driver, no DLL injection, no hooks, no memory patching — only documented Windows APIs
(thread and process priority, priority boost, I/O and memory priority, power throttling, CPU Sets, affinity,
interrupt affinity policy, NVAPI and the AMD driver interface for the graphics tools). Nothing leaves the machine.

## Requirements

- Domain OS: the playbook installs Toolbox; it needs Windows 11 Pro 25H2 or 26H2 (builds 26200, 26300), x64
- Administrator rights (the program asks for them at start, unless the playbook option that removes the UAC prompt
  was ticked)
- No runtime to install: one static exe (about 8 MB) in `C:\Program Files\Domain OS`

## Quick start

1. Open **Domain OS Toolbox** (desktop or Start menu shortcut; with the playbook's autostart it is already in the
   tray).
2. Open **Game threads** and press **Turn on**, then start the game. CS2 works with its factory profile; for another
   game tick it in **Game profile** and add its rules in **Thread rules**.
3. To undo everything: **Turn off**, **Put everything back** (Journal section), or Put all back / Exit from the tray.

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
- CS2 under FACEIT is handled (FACEIT confirmed in writing on 25.11.2026 that their anti-cheat allows thread
  priorities). Games under other kernel anti-cheats (Vanguard, EasyAntiCheat, BattlEye and others) are not opened. Since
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

## Project status

**Release 2.1.2** (15.12.2026), shipped with Domain OS 2.5.2 in Domain OS Setup 1.0.0. Test builds 2.1.2-test1 to test8, in short:
- **The look:** dark shades with white accents; the rose accent is gone.
- **Domain OS updates come as Domain OS Setup:** the update card downloads DomainOS-Setup.exe from the signed list,
  checks its SHA-256 and starts it; Setup installs the update with the options of last time. An old list without a
  Setup entry still offers the .apbx as before.
- **VALORANT and Fortnite** start with the Above normal class by default: Windows sets it at start (Image File
  Execution Options, PerfOptions CpuPriorityClass = 6); Toolbox never opens these processes. Factory reset and switching
  the profile off remove only the values Toolbox wrote.
- **Thread rules:** up and down arrows move a rule (the first rule that fits wins).
- The core list of a rule opens upward when there is no room below.

**Release 2.1.1** (14.12.2026), shipped with playbook 2.5.1. Everything of the test builds 2.1.1-test1 to test9 below, in short:
- **NVIDIA undervolt mode** in the graphics card tool: core offset with a clock limit, or one flat point of the voltage
  curve, and the memory clock in the same confirmation. A value is applied again at the start only after two minutes
  without a driver reset; a reset or a crash takes it back. Run on an RTX 5060 and an RTX 3050 Laptop; the memory part and
  other cards are not checked. On the RTX 5060 it gave 10% less power and no more frames in CS2.
- **Save all settings to a file** and load them on another PC, with a preview and one-click undo of the import.
- **Game threads is remembered** after a restart of Windows. CS2 is also handled while VALORANT's tray program runs.
- **Less own work in a game:** 2.0 ms of processor time per second in the first two minutes of a game and below 0.5 ms
  after them, measured on one PC; 2.1.0 was not measured the same way, its later test builds used 5 to 7 ms.
- **Repairs after a review of every source file:** backups are written whole and never over an unreadable one, what could
  not be put back is said and kept, an ended game is let go at once.

**Test build 2.1.1-test9** (testers only, 14.12.2026): the **Ideal processor** switch of test8 is removed. It did what it was made
for (the game's threads woke half as often on the main thread's core), but the frames did not change: 6 runs without and 6
with it in two launches of CS2 gave a 1% low of 493 and 491. A saved setting is cleared at start. **Less own work in a game:** the thread rules are checked every 2 s for the
first two minutes of a game (and after any change of the settings), then every 10 s. In traces of 2.1.1-test5 and test6
Toolbox used about 4.9 ms of processor time per second, 95% of it in this pass and in an empty second beside it; the
empty second was removed in test7. Expected now: about 0.5-0.7 ms per second, not measured yet.

**Test build 2.1.1-test7** (testers only, 13.12.2026): **no new tool, repairs after a review of every source file.**
- **Game threads is remembered**: after a restart of Windows or an update the switch is as you left it (a new PC starts
  with it off, Put everything back clears it). Game mask and Process affinity act only while it is on and now say so.
- **Why a game is not handled** is shown in the window: anti-cheat, the process cannot be opened, Windows refused a
  change. One refused access no longer switches Game threads off, it is tried again.
- **"Do not change"** for the class, disk and memory priority of a game; it is the default of a game without a factory
  profile. Values a running program refuses after a crash stay saved and are put back later.
- **CS2 is handled also while VALORANT's tray program runs.** VALORANT and other games under Vanguard stay refused.
- **Factory reset and Undo** put back the NVIDIA settings, Core reserve, System changes and deleted autostart entries. What
  fails keeps its backup, is named, and `--uninstall` / `--factory-reset` return 1. Refused while a game runs.
- **Undervolt**: all events of one driver reset count once; an error of a program no longer ends a confirmed value; "in
  force" is read from the card (the clock lock cannot be read back); written again after Toolbox restarted the card; the
  reason is shown, with a button to apply the confirmed values again.
- **Interrupts**: nothing is placed automatically any more, also not after an update from before 1.12. One failing device
  does not stop the undo, "Put all back" is refused during a game, a lost pin of the graphics card is named.
- **Undo import** puts back only what the import changed; a second import keeps the first backup; an imported graphics
  card profile never becomes the one applied at start.
- **Programs** sets only the affinity (it also wrote class, disk, memory priority and EcoQoS); programs started by a
  listed one get their normal cores back.
- **Window**: a crash in Game profile fixed; deleting and emptying the Recycle Bin ask first, a double click does not
  confirm; fits at 125 % and 150 %; a cancelled shutdown no longer ends Toolbox; the Domain Dock code is gone.
- **Own load**: while waiting, the names of the processes every 2 s instead of all processes and threads every second; no
  frame trace during a game; no reads of Downloads and the registry by the window. Exe 7.1 MB (8.8).
- Cleanup refuses a TEMP that is a drive root or a system folder. The updater writes the new file whole before it swaps.
- Tested on Linux, under Wine and with a graphics driver in memory. Not run on Windows yet.

**Test build 2.1.1-test6** (testers only, 11.12.2026): **memory overclock in undervolt mode** (owner's request).
Do not expect a gain: on the owner's RTX 5060 memory +1500 MHz gave no FPS gain in CS2 (3 runs, within noise). The
window says so too: measure before and after.
- In undervolt mode the **Memory clock offset** slider stays in the Graphics card window, with the same range as the
  normal overclock: the driver's reported range cut by Toolbox's own cap (+1500 MHz, never below -300 MHz), 25 MHz
  steps. Above +1000 MHz a note asks to raise in steps of 250-500 and check FPS at each step (GDDR7 can lose
  performance before it shows artifacts).
- How it is written: the memory domain (4) of the driver's P-state table (`NvAPI_GPU_SetPstates20`, the same call as
  the normal memory offset), read back. Order: the NVML clock lock and the V/F curve (or the core offset) first, the
  memory last. Applying new core/limit values keeps the memory offset in force; changing only the memory writes only
  the memory domain, the curve and the lock are not touched.
- Safety: the memory offset is part of `gpu-undervolt.json` (`PendingMemMhz`, `MemMhz`, `PrevMemMhz`) and of the same
  2-minute confirmation. A driver reset goes back to the last confirmed values including their memory offset (or to
  stock: memory 0); a restart before the confirmation, a crash, Reset to stock and Undo put the memory to 0 with the
  undervolt; switching the mode off puts back the memory offset from before the mode. A refused memory write rolls
  back what this Apply wrote.
- The settings file (`.dostb`) carries the confirmed undervolt with its memory offset (`"mem_mhz"`, shown in the import
  preview, still never written to the card; a test5 file without it reads as 0). GPU profiles already carried the
  memory offset.
- The point deltas of the curve are read before and after a memory write and written again if the driver dropped them. A
  state file of an older build has no memory value: the memory offset on the card is then left alone until the next
  Apply.
- Tests: memory kept when the undervolt is applied, undervolt kept when only the memory changes, memory reset on a
  driver reset / no confirmation / restart / Reset, memory clamped to the reported range, the file's memory value.
- Not run on Windows yet: the memory write in undervolt mode was tested only against a driver in memory.

**Test build 2.1.1-test5** (testers only, 10.12.2026): **save all Toolbox settings and share them** (owner's request).
- **Settings and updates** (the icon next to Search) has a new block **Settings file**:
  - **Export settings** writes one file `DomainOS-Toolbox-settings-<date>.dostb` (UTF-8 JSON,
    `{"format":"domainos-toolbox-settings","version":1,"toolbox","created","cpu","gpu","sections":{...}}`) to Downloads
    (a Downloads folder that is a link is refused, as for the playbook copy) and shows it in Explorer.
  - **Copy as text** puts the same JSON on one line on the clipboard, to paste into Discord (no compressor is in the
    tree, so it is plain JSON).
  - **Import settings** (the Windows Open dialog) or **Paste text** (the clipboard) shows a preview: "was -> will be"
    per section, a tick per section, what was left out. Nothing is written before "Import the ticked sections".
  - **Undo import**: before every import the current settings are saved in the same format to
    `settings-before-import.dostb` in the protected state folder; Undo import puts every section back exactly
    (keys the import added are removed again) and deletes the backup.
- **What is in the file** (an allow-list, `core/src/ffi/pages/transfer.rs`):
  - Program: Language, CheckUpdates, LiveIrq, HomeCharts, Advanced, ToolsFav, ToolsRecent.
  - Auto switches: AutoThreads, Top5Ideal, Top5Prio, Top5Fixed, SysPresets, ReapplyMs.
  - Games: the game list (WatchList) and every edited game profile (games.json), checked with the editor's rules.
  - Machine-specific (start unticked, the preview says why, e.g. "Processor differs: 7800X3D here, 13600KF in the
    file"): Masks and cores (MaskName, MaskNoSmt, MaskNoCore0, MaskAdd, MaskDrop, MaskSig, IrqMode, AutoMask,
    AutoNoMask, GameSetsOn/Mask, GameAffOn/Mask, the programs' cores); Saved profiles (the Profiles tool, they hold
    masks); GPU profiles (gpu-profiles.json: name and values only); Games too when a rule names an ideal processor.
  - The confirmed undervolt (offset, limit) is written to the file but never imported: the preview only shows it.
- **Never in the file**: the tester key and update channel, update/playbook markers, window position, autostart
  (a scheduled task), the HKLM machine values (GPU start values, one-shot markers) and the feature flags, the
  anti-cheat switches and every other confirmation, removed features' leftovers, and from the state folder every
  backup and marker (device and interrupt backups, nvidia-backup.json, gpu-undervolt.json, session, boot guard,
  reserve backup, removed autostart entries), the log and the updates. The interrupt layout itself lives in
  Windows' device keys, not in Toolbox settings, so it is not in the file.
- **Import rules**: wrong format or a newer version refuses the whole file; an unknown section or key is reported and
  left out; a value that fails its check is reported and the current value stays. Sections program, auto, games and
  masks replace the whole section (a key missing in the file goes back to its default); GPU profiles and saved
  profiles are added by name; no GPU profile is marked "apply at start" and nothing is applied to the card. The
  anti-cheat switches are not in the file, so imported games stay behind the same locks. Not while a game runs.
- Tests: round trip export -> import, secrets and backups never exported (and refused when planted), unknown/invalid
  values rejected, machine-specific sections unticked, only ticked sections written, undo restores.
- Not run on Windows yet: the Settings page and the import preview were checked in screenshots under Wine; the Open
  dialog, the clipboard, Explorer and a real export/import were not run.

**Test build 2.1.1-test4** (testers only, 10.12.2026), fixes from the owner's run of test3 on his RTX 5060:
- **The core slider no longer jumps back to 0 in undervolt mode.** With the curve the global core offset is 0, and the
  slider read that back; it now shows the undervolt offset in force (from `gpu-undervolt.json`), also its "applied"
  mark.
- **The crash is fixed**: the owner's crash event (0xc0000005, symbolized on an unstripped build of test3) is in
  the window's JSON reader. Moving the core slider reloads the window's data in the middle of a frame, and the
  undervolt block (and other parts) still read through references into the old, freed data; Apply then crashed. The
  window now keeps its own copy of the data for the whole frame (the same in the NVIDIA driver tool).
- **The switch is always clickable on a supported card** (the laptop RTX 3050 in the report read its 127-point curve
  fine; the switch was disabled only because the limit field was empty, which nothing said). With an empty limit a
  click writes nothing: the field gets the focus and a red line says "Enter the clock limit first"; Apply stays
  disabled until a number is typed, and the core still refuses a write without a limit.
- **Laptops / Optimus**: only NVIDIA GPUs count (an Intel/AMD iGPU
  next to the NVIDIA card never blocks). A writable V/F curve alone is enough: without NVML, a clock lock the driver
  refuses or an editable P-state offset, the flat curve limits the clock by itself (the limit range then comes from
  the curve's highest stock point, and nothing is unlocked that was never locked). When the mode is not offered, the
  line under the switch names every check that failed: V/F curve not readable, no NVML clock lock, core clock
  offset not editable or not readable, more than one NVIDIA card.
- **More hardening**:
  - every NvAPI V/F block is allocated twice its claimed size (zeros), so a driver that writes a bigger block than
    the version word claims writes into padding, not past the allocation (the most likely cause of a random crash);
  - one lock for every graphics driver call: NvAPI (offsets, curve) and NVML (lock, readings) never run at the same
    time on different threads; the curve's read-modify-write runs in one critical section;
  - the window's 1-second poll (temperature, NVML readings, the seen maximum) skips a reading instead of waiting
    behind a write on another thread;
  - breadcrumbs: before each driver call of the undervolt mode a line `uv: ...` is written to the Toolbox log at once
    (`C:\ProgramData\Domain OS Toolbox\log.txt`), so the next crash shows the last step. A Rust panic is logged there
    as "Unhandled error".

**Test build 2.1.1-test3** (testers only, 10.12.2026), fixes from the owner's first run of the undervolt mode on his
RTX 5060 (test2 worked: the whole curve +350 in Afterburner, Toolbox's lock in force):
- **The clock limit is never prefilled with the card's highest clock.** test2 offered 3090 MHz because no load had
  been measured yet; with +350 that is an overclock to 3090 MHz at about 1000 mV, not an undervolt (at stock the card
  holds 2752-2900 MHz under load). Now the field is filled only from a confirmed limit or from the highest clock
  Toolbox measured with the card at least 80 % busy, the mode off and the core offset at 0. Without one the field is
  empty, the hint says to enter the clock the card holds in games at stock, and the mode cannot be switched on or
  applied without a number.
- **Overclock warning**: a limit above the clock measured under load at stock shows "this is an overclock, not an
  undervolt" under the field and in the log (still allowed).
- **"The card now"**: the first tile is now "Curve top" (stock top of the curve plus the offset, from the driver's
  P-state table; test2 showed it as "Core", 3,785 MHz, which read like the real clock). The real clock is in the Live
  block. On AMD the tile is "Core max".
- **The V/F curve itself is flattened** (owner: with test2 Afterburner still showed the curve rising to 3480 MHz above
  the 3090 lock line). Where the driver offers NvAPI's VF point functions (the ones curve editors use; ids and layouts
  from public work on them, own code: GetInfo 0x507B4B59 / GetStatus 0x21537AD4 / GetControl 0x23F1B133 /
  SetControl 0x0733E009, version 1, 6188 / 7208 / 9248 bytes, `core/src/gpu/nv_curve.rs`), undervolt mode writes
  per-point deltas: +offset for every point whose stock clock + offset stays at or under the limit, and exactly the
  limit for every point above it (flat), with the global core offset at 0. The NVML clock lock stays as well. The
  original deltas are saved in the pending marker and written back by Off, Reset to stock, Put everything back,
  Factory reset, Undo and the restart/driver-reset reverts. The write is read back (15 MHz tolerance) and rolled back
  when it differs. Refused (window says so, offset + lock are used instead): cards older than Turing, a call the
  driver rejects, fewer than 16 or more than 127 core points, a curve without a real boost clock, a control block too
  small. **"Show the curve (read only)"** writes `vf-curve.txt` in the log folder (voltage, stock, now, delta per
  point) and opens it: compare it with Afterburner's curve before the first write. The first curve write on a card
  shows the planned curve and asks (default No). Only checked with fakes; not yet run on a real card.
**Test build 2.1.1-test2** (testers only, 10.12.2026):
- **Undervolt mode for NVIDIA cards** (Graphics card window, middle column). Switch it on, set the **clock limit**
  and raise the core offset: the offset shifts the whole voltage/frequency curve up, the limit stops the card at that
  clock, so it reaches it at a lower voltage (the flat curve people draw by hand in curve editors). The higher the
  offset, the lower the voltage at the limit. Written: the core offset (NvAPI, in this mode 0 to +500 MHz inside the
  driver's range) and a graphics clock lock (NVML `nvmlDeviceSetGpuLockedClocks`, the call behind `nvidia-smi -lgc`),
  the lock first. Never the voltage boost, power limit, temperature limit or memory clock. The limit is prefilled
  with the highest clock Toolbox saw with the card at least 80 % busy and the mode off (else the card's highest
  clock), cut to half the card's highest clock up to the highest. Live readout: clock, power, temperature, load and
  Toolbox's clock limit, every second while the window is open. Measured by the owner on an RTX 5060 by hand
  (+150 MHz, limit 2900, CS2, 3 vs 3 runs): loaded clock 2752 to 2857 MHz, power 104.8 to 93.8 W, 67 to 65 C, FPS
  and lows unchanged within noise.
- **Safety**: a pending marker (`gpu-undervolt.json` in the protected state folder) is saved before every new value;
  the value is confirmed after 2 minutes in force without a driver reset. Windows restarted or crashed before that:
  at the next start the card goes back to stock (lock removed, offset 0), the log says "Undervolt +X MHz was reset
  after an unexpected restart", and the last confirmed value stays the one offered. A driver reset (System log:
  Display 4101, nvlddmkm errors, watched by an event-log subscription and checked again before confirming) goes back
  to the last confirmed value, or to stock when the confirmed value itself was in force. At start only a confirmed
  value is applied again, and not after a crash or a driver reset since. Switching the mode off puts the offset from
  before the mode back and removes the lock. Reset to stock, Put everything back, Factory reset and Undo remove the
  lock and set the offset to 0. Not yet run on a real NVIDIA card.
- **RSS profile of 2.1.1-test1 dropped**: `*RssProfile` is no longer written on hybrid CPUs (owner decision). A value
  2.1.1-test1 wrote is still accepted from the backup and put back when the layout is applied again or by Undo.
  DevicePriority stays as in test1.

**Test build 2.1.1-test1** (testers only, 10.12.2026), two changes to "Optimize devices" and the manual Interrupts
write, both from a reading of the Windows binaries (acpi.sys, pci.sys, ndis.sys):
- **DevicePriority is no longer written.** acpi.sys reads `Interrupt Management\Affinity Policy\DevicePriority` but
  overwrites it before the interrupt vectors are chosen, so the value has no effect. Toolbox never writes a new
  DevicePriority. When the layout or a manual write is applied again, a DevicePriority that an earlier Toolbox wrote
  where the device had none is deleted (only when the backup shows it was absent); any value the device had before
  stays. DevicePolicy and AssignmentSetOverride (the pin itself) are unchanged. Backups that hold a DevicePriority are
  still accepted, so "Restore all devices" and Undo put the old value back. The layout's line "high priority, no core
  of its own" is now "no core of its own, Windows decides".
- **RSS profile on hybrid CPUs.** On a CPU with more than one efficiency class (Intel P+E) NDIS defaults to the
  Balanced RSS profile and then ignores `*RssBaseProcNumber` / `*RssMaxProcNumber`, so the receive queue could land on
  CPU 0 instead of the chosen core. When the layout pins a network card's RSS on such a CPU it also writes
  `*RssProfile` = 4 (NUMA static), backed up and put back like the other RSS values. On a CPU with one efficiency class
  (for example Ryzen 7 7800X3D) nothing changes. Check after the restart: `Get-NetAdapterRss` (Profile,
  BaseProcessor). Not yet run on a hybrid PC.

**Release 2.1.0** (09.12.2026), shipped with playbook 2.5.0. The test builds 2.1.0-test1 to test73 since 2.0.2, as they
ended up:
- **NVIDIA driver settings** (new tool): the driver's 3D settings the way NVIDIA Profile Inspector shows them, with a
  backup before every write, Restore backup, and .nip import and export.
- **Background programs are never lowered.** System threads is removed, and Game threads changes only the game's own
  threads by their names (the owner measured that lowering other programs only harms the game).
- **Domain OS only:** outside Domain OS the window shows a lock screen and changes nothing.
- **Domain Dock is not part of the release.** Where a test build had turned it on, Toolbox takes it off once: the
  Windows taskbar and Start come back, the Windows keys after the next restart.
- **Autostart** through the playbook's logon task is checked at start.
- Measured on one PC (Ryzen 7 7800X3D, CS2); other machines will differ; no FPS gain is promised.

**Release 2.0.0** (02.12.2026). The stable release of the new Toolbox: everything described below for the test builds
1.17.6-test9 and test10, with a new program icon. The Network card tool of test9 is not in the release (taken out
before it). On the author's PC (Ryzen 7 7800X3D, CS2, three runs of 30 seconds each) the rules by thread name gave a
steadier game than the dynamic Top-5 mode of 1.17.x, which kept moving the game's threads between cores: 12 hitches
against 24, the longest frame 7.8 ms against 14-18 ms. One PC; other machines will differ; no FPS gain is promised.
The system threads optimizer showed no gain there and stays off by default.

**Test build 1.17.6-test10** (testers only, 02.12.2026). One fix found on a real PC: with the window open the list
asked the core for the state of every tool on every frame, which cost about half a processor (the log said "Own
load: threads outside the list use 48.68% of one core"). A state is now asked for at most once a second. Also fixed: the right
panels (and the journal in one of them) did not scroll.

**Test build 1.17.6-test9** (testers only, 02.12.2026). The window is a list of tools now: sections at the left,
the tools in the middle, everything about the chosen tool at the right; search (Ctrl+K), favourites, recent.
24 tools in 6 sections:

- **Optimization**: Game threads, System threads, Game profile, Thread rules.
- **Cores** (everything off by default): Game mask (processor sets, soft), Process affinity (hard), Programs (own
  cores for single programs while a game runs), Interrupts (a core per device, a 5 second check that only measures,
  write with a backup, put all back), Core reserve (only the non-game cores of a checked split), Network card (the
  receive queue of one card on one processor: four documented driver settings, a plan first, a check after the
  restart of the card, everything put back by itself when the check fails), CPU topology.
- **Cleanup**: six kinds of files, only by a button, never while a game runs.
- **System**: Power plan, Graphics card (the overclock window: profiles, offsets with a mark of what is on the
  card, the card now), System changes, Autostart (switch off like Task Manager, delete with a kept copy; entries
  of Windows, security, anti-cheats and of Toolbox itself are locked).
- **Profiles**: snapshots of the Toolbox settings, to a file in Downloads and back.
- **Journal**: Action journal, Put everything back.

Parameters are one block (program, updates and test builds, reset and playbook). The tray icon opens a small
window with the session, both optimizers and Open / Put all back / Exit.

Fixed after runs on a Windows machine (the lab test, `lab/Run-Lab.ps1`): the system optimizer no longer delays the
game's rules; a thread the game names a moment after creating it gets its rule at the next pass (the name was read
only once before); no false "could not be put back" for programs and threads that have ended; a thread whose own
priority is not a level a program may set is still changed, and when Windows refuses to put that value back it is
said once in the journal; ordinary journal lines reach the file within 2 seconds. Removed: the old pages (masks,
programs, devices, graphics card, settings, updates, overview).

Not verified on a real gaming PC yet: the Cores tools (the Network card tool among them: it was never run against
a real card), the overclock window on a real card, Autostart, Profiles
and the tray window were checked by tests and by screenshots only.

**Test build 1.17.6-test8** (testers only, 02.12.2026). A new window and a new Optimization page:

- **The look of the website**: a black base, the website's dark theme colours, Unbounded for headings and Golos Text
  for the text (both under the SIL Open Font License, embedded), outlined buttons with a rose primary one, round tags,
  cards with 16 DIP corners. The sections are in the header (Optimization, Cores, System, Settings); the page list at
  the side, the right column, the simple layout and the Overview, Game threads, Thread map and Check pages are gone.
- **Two optimizers, each with its own switch**: Game threads (the game's profile) and System threads (the profile
  that lowers threads of Windows and background programs; its first start asks for consent). Both are also in the
  tray menu. The system one follows a running game also when the game one is off.
- **Games and profiles**: a list of games (cs2.exe by default, any program can be added). A profile is the process
  part (class, disk priority, memory priority, power saving, priority boost) and the thread rules; every rule can be
  edited, switched off, deleted or added (name, find by thread name or module, pattern, priority by name, priority
  boost, preferred core, which threads). An edited profile is "own"; a reset returns the factory one. The factory
  profile of cs2.exe sets the class, disk and memory priority to the Windows defaults, as the algorithm it follows
  does. Dota 2 has no factory profile any more.
- The game optimizer no longer lowers background programs (test7 did); that is the system optimizer's job.
- Not done yet: the Cleanup page, the reservation as its own tab, the 5-second interrupt check, a drawn tray panel
  (the tray has a plain menu with check marks), and the Cores and System pages still use their earlier layouts in
  the new colours.

**Test build 1.17.6-test7** (02.12.2026):

- Auto is rules by thread name plus the background layer, always; it has no switches. Dynamic Top-5, preferred cores,
  the game's priority class, the core mask in Auto, the timer and burst guards and the wait probe are not used.
- Settings hold two optional switches, both off by default: the driver latency watch and "Optimization (testing)".
- A game is recognised by its process name at once; Overview and Game threads show the threads that got a rule, on the
  preferred core Windows itself chose (read only).
- Every page is in place: Masks, Thread map, Processes, System changes, Check, Graphics card, Drivers, Power, Devices.
- Measured on the developer's PC (7800X3D, CS2, 3 runs of 30 s per series, one day): the thread rules against Dynamic
  Top-5 gave fewer hitches and shorter longest frames; "Optimization (testing)" gave no gain there. Short series: not
  a proof. The background layer together with the rules has not been measured yet.

**Test build 1.17.6-test1** (02.12.2026; made from stable 1.17.4). Not verified on a real PC yet: the
numbers below come from local tests only.

- **The window costs less.** It is drawn in software on every core. The frame rate followed the monitor, so on a
  240 Hz monitor a mouse moving over the window drew up to 240 frames a second; now at most 60. A window that a game
  covers completely is no longer drawn at all (it was redrawn every second).
- **One system query per pass instead of two.** While Auto waits for a game or handles one, every second took two
  full snapshots of all processes and threads; now it is one call. Under Wine (8 processes, 51 threads): 5.5 ms
  before, 0.74 ms after. Real Windows numbers will differ.
- **The process list is shared, not copied.** One reader of a 300-process list: 13.8 us before, 0.02 us after.
- **Top-5: threads that trade ranks keep their processors.** On alike cores two leading threads that swapped places
  in the ranking were both moved to each other's core. Now only the priority follows the rank. In a 180 s model of
  drifting load: 42 processor changes before, 0 after. Processors with unlike cores keep the earlier behaviour.

Version **1.17.4** (shipped with playbook 2.3.10 and through Toolbox's own update). New since 1.17.3:

- **Fix for processors with two cache dies (dual-CCD X3D).** When an interrupt core lay on the V-Cache die, the
  game's set fell under half of the processor and the game silently got every processor back. The V-Cache die now
  stays the game's set, whole. Found by reading the code and covered by a test; not yet confirmed on such a PC.
- **"Ideal cores for all game threads" is removed** (switch and code): it never showed a gain in a measurement and
  made the 1% low worse on a Ryzen 7 7800X3D. Top-5 for the leading threads is unchanged.
- **The black box is removed** (page, switch, recorder). Files it wrote earlier stay where they are.
- **Every Auto component has its own switch** in Settings: game threads, Top-5 priorities, Top-5 preferred cores,
  the game's "above normal" class, background lowering. All on by default, as before.
- **Optimize devices uses the Toolbox's own layout**: only the graphics card (one core), the mouse's USB controller
  and the wired network card are moved, one physical core each, never onto the cores of the game's leading threads
  or core 0. Other devices are no longer pinned; a pin of the older layout goes back to its backed-up value when the
  new layout is applied. On a desktop the wired network card's interrupt moderation is switched off when the driver
  offers the setting. Backup, "Restore all devices" and the boot guard work as before.
- Top-5 skips processor 0 only when the game has 6 or more physical cores to choose from.
- Session diagnostics on the Game threads page: what the Toolbox did during the game and what it cost.

Version **1.17.3** (shipped with playbook 2.3.5 and through Toolbox's own update). New since 1.17.2:

- **Playbook download lands in Downloads.** A playbook update downloaded in Toolbox is copied to your Downloads folder
  and Explorer opens there with the file selected. Before, the `/select` argument reached Explorer quoted wrong and it
  opened Documents without the file. A Downloads folder that is a link to somewhere else is never written to, and an
  existing file is never overwritten.

Version **1.17.2**, a very important hotfix (shipped with playbook 2.3.4 and through Toolbox's own update). New since 1.17.1:

- **CS2 under FACEIT is found and kept.** FACEIT lets programs open cs2 but strips the rights of the handle, so 1.17.1
  took the running game for ended a minute into a match and then did not find it again. The game's creation and CPU
  time now come from the system's process list (no handle needed), and a process counts as readable only when its
  module list was really read.
- **"Ideal cores for all game threads" is off by default**: a laptop had flicker and shader-compile-like stutters with
  it. Turned on by hand, it stays on.
- **Auto-tune is removed** (no real benefit in measurements): the button, the card and its code are gone.

Version **1.17.1** (delivered through Toolbox's own update). New since 1.17.0:

- **Ideal cores for all game threads**: Dynamic Top-5 now also looks after every other thread of the game (DLL threads
  too) on the same one-second tick: each gets a preferred core away from core 0, the Top-5 cores and the cores drivers
  keep busy, and is moved only for a clear reason. Switch in Settings and on the Game threads page (on), with a short
  line of what it did and its last moves. On the developer's 7800X3D (Top-5 on 2, 4, 6, 8, 10, graphics driver on
  12-15) the other threads use 3, 5, 7, 9 and 11. The tick costs about 7 µs for 150 threads and allocates nothing.

Version **1.17.0** (shipped with playbook 2.3.2, built and attested by GitHub, in [Releases](https://github.com/6kane1/DomainOS/releases)). New since 1.16.1:

- **Native program**: the same Toolbox rebuilt as a Rust core and a C++20 window (Dear ImGui, DirectX 11, Win32), one
  static exe of about 8 MB instead of the self-contained .NET 8 / WPF exe of about 71 MB. Same exe name, install folder,
  scheduled task, settings, state folder, command-line switches and update keys. The window redraws only on input, on a
  timer a page asked for or when the program's state changed.
- **Look**: a static dark background with a soft pink and violet glow, translucent panels, soft buttons.
- **Overview page**: the row "Boost / Reapply / Resync / Revert" is gone. Auto boosts and re-applies by itself, and
  Revert did the same as "Undo everything" in the status panel. "Resync" is now **Reload hardware and presets** in the
  advanced part of Settings.
- **Thread map** page (Scheduler section), see [What it does](#what-it-does).
- From the 1.16.2 test builds: the burst guard never limits the graphics driver's own processes (NVIDIA and AMD containers, panels, overlays) or DomainSchedTest, so measurements stay exact. **CS2 under FACEIT** is tuned too (switch in Settings, on): FACEIT confirmed in writing on 2026-11-25 that its anti-cheat allows it; only CS2 and only FACEIT, every other anti-cheat stays untouched. The core mask is used only on processors with more than 8 cores of two kinds (Intel with E-cores, Ryzen with two CCDs). The Black box is **off by default** now (switch in Settings). The System changes page keeps only background recording, pointer acceleration and the two Windows Update changes (the playbook still sets the privacy, advertising and interface ones).

Version **1.16.1** (shipped with playbook 2.3.1). New since 1.16.0:

- **Wait probe** (Settings, on): while Auto handles a game, the kernel trace adds context switches, ready threads and hard page faults for 250 ms every 2 s. Dynamic Top-5 ranks the game's threads by load **and** by their p99 wait for a core (a thread that waits 1 ms counts like a 30% share), and a slot leaves its processor for one of three separate reasons: other programs keep it busy (without the interrupt time), drivers take more than 5% of it in DPC/ISR, or its own thread keeps waiting (p99 above 0.5 ms).
- **Core mask**: processors with one cache domain and no E-cores give the game every core at any core count (6 or fewer before). On the developer's 7800X3D the mask made the main game threads wait for a core 13 times per 30 s in CS2 deathmatch, the longest wait 940 µs (202 µs without), with 1% / 0.1% low equal. A **Core mask** button on the game threads page switches it off or on in one click (Auto picks it up within ~10 s), with a short guide on testing it.
- **Graphics-driver and interrupt cores held 60 s**: a driver core stays marked until the driver was quiet on it for 60 s, a busy interrupt core is let go after 60 s of calm (taken after 20 s), so the game's threads are no longer moved every few seconds.
- **Burst guard and memory**: the game's memory is held only when the game reads more than 30 of its own pages per second back from disk, and the hold is lifted after 10 s if it did not halve them.
- Update feeds also come as one file with the signature inside (`*.signed`); the language switch no longer fails on the status panel.

Measured on the developer's Ryzen 7 7800X3D + RTX 5060 (CS2 deathmatch, 3 runs of 30 s, mask off): 1% low 429, 0.1% low 230, the longest wait of a game thread for a core 183 µs, no wait of a main game thread over 0.5 ms.

Previous version **1.16.0** (shipped with playbook 2.3.0). New since 1.15.0:

- **Updates and testing**: one page for the update check, rolling back to the previous version, the tester key and the update channel (they were in About and Settings).
- **Dynamic Top-5 is the only thread mode**: the role plan is removed, in the developer's measurements it only made things worse.
- **Devices**: instead of the big table, one line and an "Apply the layout" button; its confirmation lists which device gets which core. When the layout is already in place, there is nothing to apply.
- **Burst guard** (Settings, on, soft mode): while a game is handled, a background program of your session that keeps using 0.3 of a processor or more for 6 s gets the smallest scheduling weight of a Job Object of its own: it is never stopped, it only gives way when the processors are busy (soft mode off: a hard cap of half a processor). Child processes break away, so a game started from it is never limited. Lifted when you switch to that program, when the game ends, Auto stops or Toolbox exits, and after a crash at the next start. Services, launchers, the shell, audio / voice / streaming / VR, network boosters, security software and anti-cheats are never touched. Only when free memory is low (under 10% of RAM or 1.5 GB) the game keeps its current memory as a hard minimum (at most 25% of RAM). On a clean PC it does nothing; after a game the log says what was limited.
- **6 cores or fewer** (one cache domain, no E-cores): Auto gives the game every core and the device layout gives no device a core of its own. On a tester's i5-10400F the old mask cost 6% of the 1% low in CS2. 8 cores and more work as in 1.15.0. Setting `AutoMask` auto | on | off (`--auto-mask`), `--auto on|off|status` for scripted measurements.
- Check page (one measured run), crash memory of the GPU overclock, own load per thread, shorter texts in Settings.

Test builds are encrypted and live in a private repository that only the developer and invited testers can see. 501 automated tests run against a simulated Windows (`cargo test`, see [Tests](#tests)), including fuzz tests of every parser of outside data and a key-rotation drill. Hardware coverage is narrow: please report your CPU, Windows build and before/after numbers in the issues.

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
`llvm-strip` strips it. The result is `out/DomainScheduler.exe` (about 8 MB).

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
cd core && cargo test --locked --features testsupport   # 473 tests: unit tests and tests/parity_gaps.rs
cd threadmap && cargo test --locked                     # 28 tests
```

508 tests on Linux (2.1.1-test6). A Windows build of the tests runs the core tests too (a few exist only on Windows). The logic runs
against a fake Windows, so nothing on the PC is changed. On GitHub, `tests.yml` runs these tests on Ubuntu (area G of
`tests/run-all.py`) and on windows-latest.

### Proof that an exe is built from this source

`.github/workflows/toolbox-build.yml` of 6kane1/DomainOS builds Toolbox on GitHub's machines (ubuntu-latest): the
pinned toolchain (`.github/actions/native-toolchain`, llvm-mingw checked by SHA-256), the tests first, the crates exactly
as in `Cargo.lock` (`--locked`), build paths taken out of the exe (`--remap-path-prefix`). Every exe gets a signed
build-provenance attestation and an attested SPDX SBOM (`tools/make-sbom-native.py`: the crates, Dear ImGui, the fonts,
the build tools). Check any copy with the GitHub CLI:

```
gh attestation verify DomainOS-Toolbox-2.1.1.exe -R 6kane1/DomainOS
```

## Compatibility with the C# Toolbox

The native Toolbox replaces the C# one (WPF, .NET 8, up to 1.16.x) and keeps everything other parts of Domain OS rely
on: the exe name `DomainScheduler.exe`, the install folder `C:\Program Files\Domain OS`, the scheduled task
`DomainScheduler`, the settings in `HKCU\Software\DomainScheduler` and `HKLM\SOFTWARE\Domain OS\Toolbox`, the state
folder `%ProgramData%\Domain OS Toolbox` with the same files, the same command-line switches (`--auto on|off|status`,
`--auto-mask`, `--after-update` and the others) and the same update signature keys. The playbook and Undo work with both.

**Update feeds:** the native Toolbox reads `update/stable-native.json` and the sealed test feed `update/test-native.bin`.
The C# Toolbox 1.16.x keeps reading `update/stable.json` and `update/test.bin`; `stable.json` keeps the 1.16.1 entry.
A C# Toolbox is therefore **not** updated to the native one by itself: it comes with playbook 2.3.2, installed with AME
Wizard over Domain OS. The C# Toolbox shows a card when playbook 2.3.2 is out and can download it.

**Playbook download (native Toolbox):** a newer playbook from the feed shows as a card. "Download" checks the file
(size + SHA-256 from the signed feed), keeps it in the state folder and, since 1.17.3, copies it to your Downloads
folder (`Domain-OS-<version>.apbx`; an existing file is never overwritten) and opens Explorer with it selected.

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

1. Pin a short notice in Discord **02・news** and **08・changelog**, open a GitHub security advisory in
   6kane1/DomainOS and put a banner on the website: which key id leaked, since when, and what to do.
2. What users do: update Toolbox at once (Update in Parameters), or, until the fixed version is out, turn off
   *Check for updates* in Parameters and install nothing offered by Toolbox; the website and GitHub Releases (verify
   with `gh attestation verify`) stay the trusted source.
3. Publish the fixed Toolbox (signed with the backup key) as soon as it is built, and say so in the same places.
4. Afterwards: in the changelog, name the revoked key id and the new key ids, and what happened.

## Team

- **6kane1** — author and developer of Domain OS.
- **Zero Unflesh (zero_wake)** — co-owner of Domain OS and owner of AerialOS. Made a very large contribution to this project.

## License
**Domain OS License 2.0** — all rights reserved (see [LICENSE](LICENSE)). You may read the code and use the official releases free of charge, for personal non-commercial use, on your own PCs. Copying, re-uploading, publishing changed versions or builds based on this code, removing the author notices and selling are not allowed without the author's written permission. **"Domain OS", "Domain OS Toolbox" and the Domain OS logo identify the author's work: they may not be used for other playbooks, builds, tools, sites, servers or channels, and no other work may be presented as Domain OS or based on it.** Versions published before 18 November 2026 under MIT stay MIT for the copies obtained then.
Windows is a trademark of Microsoft; this project ships no part of Windows.

**Test build 2.1.0-test37** (05.12.2026): Domain Dock matches windows to dock icons by one rule for every program, best first: the exact program file, the app id, a Squirrel launcher, the same file name, then a program from the same install folder (a folder of its own only, never Windows or the root of Program Files / AppData, and only when exactly one icon fits), so launchers and versioned folders (GearUP, Epic, Battle.net...) no longer get a second icon and windows of one program from one folder share an icon. Fix of test36: the dock's own process (it lives in Toolbox's folder) was taken for Toolbox's menu helper, so a right click on Toolbox moved and held the tray and stopped all tray menus; the dock never counts itself now, and waiting for a program's popup ends after 10 s. Tray: Toolbox (elevated) passes the "taskbar created" request on to programs running as administrator (GearUP), at its start when the dock's tray runs and whenever the dock asks; the dock treats that request as an Explorer restart only when Explorer's taskbar window really changed.

**Test build 2.1.0-test38** (05.12.2026): Toolbox runs on Domain OS only. Right after the single-instance check, before the settings migration, the engine or anything that changes Windows, the core looks for the marks the playbook leaves: `HKLM\SOFTWARE\Domain OS\Options`, `%ProgramData%\Domain OS\Undo\state.json` and `%ProgramData%\Domain OS\history.log`. One mark is enough (older playbooks may lack one); a history whose last line is `undone` (Undo ran) locks. Without Domain OS the window shows only a lock screen (Download Domain OS, How to install, Close; `app/src/lock.cpp`) and nothing is applied; the hidden logon start (`--autostart`) just exits. `--uninstall`, `--factory-reset`, `--revert-devices`, `--auto` and `--auto-mask` still work, so Undo and scripts are unaffected. Updates are unaffected: on Domain OS the new version passes the same check. Rule and unit tests: `core/src/ffi/app.rs` (`domain_os_missing`, `domain_os_check_tests`). The Toolbox exe is no longer offered for download on its own (site, Discord); the current GitHub release keeps it only as the update source.

**Test build 2.1.0-test39** (05.12.2026, dock 0.6.1-test38): the Windows key in a game no longer opens the Windows Start menu over the dock's. The dock holds back the real Win release and sends it again right after the neutral key (0xE8) in one SendInput, so Windows always sees "Win + another key" before "Win up"; before, the neutral key could land after the release. Toolbox never lowers DomainDock.exe (it is the shell now): it is in the launcher/shell deny list of the background layer and in the burst guard's never list, so the dock's keyboard hook is never delayed while a game runs.

**Test build 2.1.0-test40** (05.12.2026, dock 0.6.1-test39): test39 did not stop the Windows Start in Fortnite (owner). The keyboard hook thread is now time-critical: it runs only for a key event, so a game using every core can no longer delay it past Windows' hook timeout (after which Windows handles the key itself). And a safety net: when Windows' own Start (a CoreWindow of StartMenuExperienceHost.exe) comes to the front while the dock owns the Windows key, the dock closes it with Esc and opens its own; a late Win event within 0.8 s does not toggle ours shut. dock.log line "win key: Windows Start came up".

**Test build 2.1.0-test41** (05.12.2026, dock 0.6.1-test40): diagnostics only, because test40 still let the Windows Start open in Fortnite (owner). dock.log gets every Windows-key event the hook sees: real or injected, the hook's delay, the program in front (or "no access: elevated?"), whether our Start is open. For 3 s after a Windows key it also logs every window that comes to the front and when Windows' own Start is shown and whether it is in front. Fix: pins of Store apps and of Explorer ("shell:AppsFolder\\<id>", not a file) were dropped at every dock start by a file test and lost at the next save ("pins are lost after a restart", owner); app-id pins always load now, and a pinned file that is missing at start (a drive that comes later) stays in pins.txt. GearUP (elevated) lost from the tray after a restart again: when the dock's tray came up after Toolbox, its "ask the elevated programs" request reached no Toolbox; Toolbox now looks for the dock's tray window every 3 s (every 30 s after 5 minutes) and asks again whenever that window is new. Automatic Wine tests: `lab/winelab.sh` (virtual display, software OpenGL) runs Toolbox and the dock and checks the lock screen, the normal start on Domain OS, pins across a restart, a tray icon of a program started before the dock, and the Windows key; `lab/labprobe.exe` is its helper, `DomainDock.exe --labstate` writes what the dock shows into dock.log.

**Test build 2.1.0-test42** (06.12.2026, dock 0.6.1-test41): Start, the dock and the top bar come out together (owner: in a game Start came first, the dock and the bar later). Opening Start over a full-screen app shows the dock and the capsule at once, sliding in from the screen edges in the same frame as the menu, and they stay while Start is open. Load: the dock's status thread kept making the audio endpoint and the network list (a cross-process COM object) again every 2 s; they are made once now (the network check every 10 s), idle load under Wine went from 4.1% to 0.4% of one core. `lab/load.sh` measures it; `lab/winelab.sh` checks the dock's idle load (below 1% of one core) and runs on any display (`WINELAB_DISPLAY`), with a full-screen window check that Wine cannot always trigger.

**Test build 2.1.0-test43** (06.12.2026, dock 0.6.1-test42): the Windows key over windows that run as administrator. Windows does not show keys typed into an elevated window to an unelevated keyboard hook, so the dock never saw Win while Toolbox, GearUP, Task Manager or an elevated game was in front and Windows opened its own Start (owner: "rarely, but Start comes up"). Toolbox (elevated, always running) now watches the Windows key only while an elevated window is in front and the dock has the key: a lone press is kept from Windows (neutral key, then the release) and the dock opens its Start (`app/src/winkey_relay.cpp`, message `DomainDock.WinKeyRelay`; the dock ignores it when it handled the key itself within 0.4 s). Start search: the program's file name counts (cmd, powershell, regedit, taskmgr...), and a "Run" result runs what was typed as Win+R does, first when no program name starts with it. Every other way Windows' Start could still open is covered too: (1) keys other programs send (on-screen keyboard, keyboard software, remote tools) count now, only the dock's and the relay's own keys are skipped (marked with `DOCK_INPUT_MARK` in `dwExtraInfo`); (2) Windows silently drops a low-level hook that once took too long, so both hooks are put in again every 15 s (new first, then the old one out) and the dock's at once when Windows' Start is seen; (3) Windows' Start is caught when it is uncloaked (`EVENT_OBJECT_UNCLOAKED`, Windows 11 keeps the window and only uncloaks it), not only when it becomes the foreground window, and closed with Esc while ours opens; (4) Ctrl+Esc over an elevated window goes to the dock too. Left: the seconds after sign-in before the dock runs, and the dock not running at all (then Windows' taskbar and Start are back by design).

**Test build 2.1.0-test44** (06.12.2026, dock 0.6.1-test43): "Windows Start menu off completely" (Toolbox, dock page, off by default; owner: Windows' Start still came up at random moments). Windows' own documented key remapping (`Scancode Map` under `HKLM\SYSTEM\CurrentControlSet\Control\Keyboard Layout`, entries LWin/RWin to F24, read at start-up) means Windows never receives a Windows key and can never open its Start from the keyboard. The dock turns F24 back into the Windows key: alone it opens the dock's Start; with another key Windows gets Win + that key (sent marked), Win+L locks, the dock's Win+X/B/T/number stay. Toolbox does the same over elevated windows (relay to the dock) and when the dock is off or does not have the key (then Windows gets its own Windows key and its Start opens as usual). A map the PC had before is kept: its other entries stay, the old value is saved in `HKLM\SOFTWARE\Domain OS\Toolbox\ScancodeMapBefore` and comes back exactly when the switch is turned off; Undo Domain OS (2.4.14+) does the same. A restart applies either way. Left: with neither the dock nor Toolbox running the Windows key does nothing until they start. `app/src/winkey_remap.cpp`; Wine lab checks F24 alone and F24+R.

**Test build 2.1.0-test45** (06.12.2026, dock 0.6.1-test44): "Windows Start menu off completely" is on by default: turning the dock on switches it on, and where the dock already runs Toolbox switches it on once at its next start (a tray notice asks for a restart; marker `HKLM\SOFTWARE\Domain OS\Toolbox\WinRemapDefaultDone`, so a user who turns it off keeps it off); "Bring back the Windows taskbar" turns it off by itself. Tray: the click that closes a program's menu outside the tray panel closes the tray too (one click, not two). Tray icons of programs running as administrator (zapret-style tools, proxies): Windows drops the unelevated dock's click messages to them (error 5), so the dock asks Toolbox (elevated) to pass exactly that click on (`WM_COPYDATA` "TRY1"; Toolbox accepts it only from the installed DomainDock.exe and only as a mouse/select notification on the program's callback message).

**Test build 2.1.0-test46** (06.12.2026): no separate switch for "Windows Start menu off completely" any more (owner: users would not use it). It follows the main button of the dock page: "Turn on Domain Dock" switches it on, "Bring back the Windows taskbar" switches it off, and when that changes the key remapping the PC restarts after a warning (shutdown in 60 s, a message box: OK restarts now, Cancel stops the restart and the change applies at the next one).

**Test build 2.1.0-test47** (06.12.2026, dock 0.6.1-test45): the tray closes at once on a click outside it (owner: "after a long delay"). While the tray is open a low-level mouse hook (installed only then, removed when it closes, on the dock's key thread) sees each button press; a press outside the tray panel that is not on a menu, not on the dock and not on the program whose menu is open closes the tray immediately. dock.log names each right click on a tray icon (program, icon version, click message, window) for the elevated-program cases.

**Test build 2.1.0-test48** (06.12.2026, dock 0.6.1-test46): the tray works like Windows' own notification area (owner: "a messenger's desktop app no longer opens its tray menu; copy the default tray 1 to 1"). A click on an icon sends the program exactly Explorer's messages (down, up, NIN_SELECT / WM_CONTEXTMENU, double click; version-4 anchor point) after allowing it to come to the front, and nothing else: no watching, moving or taking back of the program's menu any more (the menu watcher moved Qt menus and gave the focus back to the tray, which closed them). After a right click the tray only ignores losing the focus to the program for 1.5 s; it closes on the next click outside the dock's own windows (the click still reaches the program's menu: the tray only hides) or when another window comes forward.

**Test build 2.1.0-test49** (06.12.2026): autostart check. The logon task (playbook `DomainScheduler-Task.xml`: group Users, highest available rights, `--autostart`, no time limit, normal priority; Toolbox keeps it and creates its own per-user task only on a PC without one) starts Toolbox elevated at sign-in, often before Explorer's taskbar exists: the first NIM_ADD failed and the "taskbar created" broadcast, the signal to add again, never reached the elevated window. Toolbox now lets that broadcast through (`ChangeWindowMessageFilterEx`), deletes a stale icon before adding, and retries every 2 s for up to 3 minutes while the taskbar is not there; the same covers an Explorer restart. The rest of the autostart was checked and stays: per-session instance lock (`Local\\`), a hidden start into the tray, the Domain OS check exits quietly on a PC without Domain OS or after Undo, the instance waits for the old one after an update.

**Test build 2.1.0-test50** (06.12.2026, dock 0.6.1-test47): Squirrel programs (Discord and the like: `<dir>\app-<version>\<name>.exe` next to `<dir>\Update.exe`) are started through `Update.exe --processStart <name>.exe`, as their own shortcuts do, from a dock pin, the Start menu and the tray. Started from the version folder directly, Discord's updater found that version running while installing the next and stopped with "InconsistentInstallerState: attempt to install host that is currently running" (owner's screenshot).

**Test build 2.1.0-test51** (06.12.2026, dock 0.6.1-test48): the tray host (the dock's stand-in window of class `Shell_TrayWnd`, found first by `FindWindow`) broke programs that talk to the taskbar through `ITaskbarList`: Discord's installer (WPF, Squirrel) died with `NotImplementedException` in `ITaskbarList.HrInit` (owner's event log). The host now passes every message of WM_USER and up to Explorer's taskbar and returns its answer (before: only below 0xC000, so registered messages got 0), except the "taskbar created" broadcast; and it copies Explorer's taskbar window properties onto itself, so shell code that reads them sees the real values.

**Test build 2.1.0-test52** (06.12.2026, dock 0.6.1-test49): the dock behaves like the stock Windows shell, after a full audit against it (`DomainOps/docs/research/dock-audit.md`, 25 findings; the stock rules are in `windows-shell-reference.md`). Tray host: an icon added again (GearUP, after "taskbar created", from a new window) replaces the old entry instead of keeping a dead window; programs get the answer Explorer gave (a duplicate NIM_ADD from our own re-ask goes to Explorer as NIM_MODIFY); WM_CLOSE to the stand-in goes to Explorer and a lost host restarts by itself; the re-ask is broadcast only on a real Explorer restart; an icon learned only from a change gets a re-ask for itself (its version and click message, Qt menus); NIM_SETFOCUS stays in the dock; short messages are never read past their end; appbar queries are answered as by a visible taskbar (no auto-hide strip on maximized browsers); if Explorer has no taskbar while the stand-in exists, the stand-in steps aside until it has. Tray clicks: exactly Explorer's callbacks (single, double, right, middle, hover, NIN_POPUPOPEN/CLOSE), the cursor as anchor, versions 3 and 4, the icon under the cursor at the click; the tray's mouse watch never waits on other programs. Taskbar: windows grouped by app id first (web apps and Store apps not merged by file), the stock rule for which windows get an icon (owned / tool / no-activate with WS_EX_APPWINDOW, empty titles, ghost windows), several windows of one program open a thumbnail picker (click: that window, middle: close it), flashing windows marked (shell hook), an elevated window in front is minimized through Toolbox, icons and the logo come back after a graphics driver reset. Start: pins of apps and settings stay, shut down as Start does it (fast startup), search by file name and Run. Windows key: Remote Desktop and virtual machines get it as in Windows, no periodic hook re-install, a hung dock lets Windows have its key, Esc of the safety net only while Windows' Start is in front. Dock exit or hang: programs are asked to re-add their icons to Explorer, the guard restores the taskbar after 15 s without an answer. Toolbox: the tray-click relay is a named pipe that checks the caller is the installed dock (`app/src/tray_relay.cpp`); a re-ask for one elevated window; minimize of an elevated window. Top bar: "Show desktop" button at the right end. Wine lab: GearUP-like icon life, click protocol, WM_CLOSE survival, window picker, Start pins, show desktop.

**Test build 2.1.0-test53** (06.12.2026, dock 0.6.1-test50): tray icons that a program added before the dock started and never repeats (GearUP: its tray window is a message-only window, which never receives the "taskbar created" broadcast). The dock reads Explorer's own notification-area list (the TrayNotify object the notification settings use) 1.5 s after start and after an Explorer restart; every program it does not know yet is asked at its own window to add its icon again (elevated ones through Toolbox); one that does not answer within 4 s is shown from Explorer's data, and a click on it brings its window up (`dock/src/trayenum.inc`). Wine has no such list: the lab checks that the dock says so and keeps running.

**Test build 2.1.0-test54** (06.12.2026, dock 0.6.1-test51): on Windows 11 Explorer's icon list (test53) came back empty on the owner's PC, and GearUP and the NVIDIA tray icon were still missing. Both keep their tray window message-only, and Windows' "taskbar created" broadcast never reaches such windows. The dock now asks every message-only window of every other program (not Explorer's) directly, at start and after an Explorer restart; Toolbox (OpenMsg wp 5) does the same for elevated and system programs. Programs without a tray icon ignore the message. Wine lab: a probe with a message-only tray window started before the dock must be asked.

**Test build 2.1.0-test55** (06.12.2026, dock 0.6.1-test52): in a borderless ("windowed full screen") game the camera moved down without a visible cursor and the dock came up. As Windows keeps its taskbar behind a full-screen window: with a borderless window covering the monitor in front, or with the cursor hidden, neither the screen edge nor a pointer resting over the dock or the top bar brings them up (`EdgeBlocked` in `dock/src/main.cpp`). The Windows key still opens Start with the dock and the top bar. Wine lab: a borderless full-screen window, the pointer at the bottom edge, the dock must stay hidden.

**Test build 2.1.0-test56** (07.12.2026, dock 0.6.1-test53): the NVIDIA tray icon was missing again. The dock's own request to elevated and system programs goes through Toolbox, and Toolbox may start after the dock, so the request was lost. Now Toolbox, when it finds the dock's tray, asks every tray window itself (top-level ones by the broadcast, message-only ones one by one) and once more 15 s later; the dock's log says whether Toolbox was there.

**Test build 2.1.0-test57** (07.12.2026, dock 0.6.1-test55): the owner's mockups (DomainOps/docs/mockups/dock-v3) built in one build.

**Test build 2.1.0-test58** (07.12.2026, dock 0.6.1-test56), after the owner's first look at test57.
- Removed: the minimize / restore flight (Windows' own animation is back for the session).
- The copies panel is fast: 150 ms hover, 160 ms per card, 35 ms apart, 110 ms back. The old stagger never finished, so the panel repainted forever.
- The playing song stays in the top bar while it plays (with play / pause).
- Program notifications are read from the shell's notification window through UI Automation and shown in the capsule with Open (`notify.inc`).
- Start's games: duplicate Steam libraries merged; a full-screen game counts as last played.
- The voice assistant logs every Right Alt event and step; the Wine lab checks that Right Alt reaches it.
- **Dock.**
  - Two or more windows of one program: the cursor resting 0.25 s on the icon slides the copies out as cards (live picture, title, close cross; Open / Minimize / Right half; New window, Close all). They slide back when the cursor leaves. The wheel over the icon brings the copies up one after another (`dock/src/winpick.inc`).
  - Icon states: a launch arc, an amber breathing glow and badge for a program that asks for attention, one dot per window (up to 3), and a rose bar that flows to the program in front.
  - A minimized window flies into its icon and back (`ghost.inc`). Windows' own minimize animation is off for the session while the dock runs and comes back when it ends.
- **Live capsule** (no empty space: its width follows its content). It shows:
  - the volume after a change;
  - the current song from any player through Windows media sessions (`media.inc`, Spotify title as a fallback), with previous / play-pause / next;
  - a program asking for attention;
  - command results, timers and reminders, a planned shutdown with Cancel.
- **Start 2.0** (`menu.inc`, `games.inc`):
  - a games row (Steam with its library pictures, Epic, Riot; last played first; Play);
  - pin folders (drag a pin onto another; Ungroup);
  - a System box (Domain OS, Toolbox, GPU temperature via nvml, CPU load, memory);
  - quick switches (sound on/off, output device, notifications);
  - a power menu inside Start (sleep, restart, shut down with fast startup, restart into BIOS through Toolbox's checked pipe, shut down in 15/30/60/120 min, lock, sign out).
- **Commands** (`commands.inc`): Start's search and the voice assistant understand free Russian and English phrases. That covers shut down in / at and cancel, restart, BIOS, sleep, lock, sign out, volume, mute, output device, music, open / close / switch to a program, show desktop, window halves, timers, reminders, time and date, screenshot, settings places, a calculator, web and file search, GPU temperature, Toolbox status. Dangerous ones wait 3 s in the capsule with Cancel.
- **Voice assistant** (`voice.inc`, `ToolboxNative/voice`, whisper.cpp v1.9.6).
  - Off by default (Toolbox, Domain Dock page). Hold Right Alt alone for 0.3 s to talk. The default microphone is recorded and goes to DomainVoice.exe, which is carried in the dock and runs once per command, so nothing stays in memory.
  - Model: ggml-small (multilingual, SHA-256 pinned), downloaded once at first use.
- **Wine lab:** hover copies, the command parser with 13 phrases.

**Test build 2.1.0-test59** (07.12.2026, dock 0.6.1-test57), after the owner's look at test58.
- Removed: the voice assistant (owner's decision). `voice.inc` and `ToolboxNative/voice` are gone, the dock no longer carries DomainVoice.exe, and at start it deletes `%LOCALAPPDATA%\Domain OS\Voice` (the downloaded model) and the VoiceAssistant / VoiceLanguage keys in settings.ini. Toolbox's Domain Dock page has no voice switch any more.
- Song names in the top bar switch at once: the media reader (`media.inc`) wakes when a top-level window changes its title (a new song) instead of looking only every 1.5 s.
- **Top bar music** (owner-approved mockup `DomainOps/docs/mockups/dock-v3/music.html`):
  - a pause keeps the segment, grey and at the same width, for 60 s, then it goes (a 1 s timer repaints until then; the lab found it stayed);
  - the highlight stays inside the separators, so nothing goes past the capsule;
  - previous / play / next appear on hover, and a click on the title opens the player;
  - long titles are cut at 220 px.
- **Wine lab:** check 5s (playing, paused at the same width, hover inside the capsule, gone after the pause, long title cut) through the new `--labmedia "artist|title|status"` and `--labbarhover <what>` hooks; the voice check is gone.

**Test build 2.1.0-test73** (09.12.2026). Background programs are no longer lowered at all (owner: "it only harms"): the Game threads layer of test69-72 that lowered browsers, Discord, Steam, messengers and music while the game ran is removed together with its switch (GameBgLower, cleared at start). Game threads changes only the game's own threads. Programs it held when the earlier version exited for this update were put back then.

**Test build 2.1.0-test72** (09.12.2026). Ideal cores removed (owner, after his DM A/B 2+2 with test71: with the hints average FPS 794 vs 816, 1% low 439 vs 493, 0.1% low 283 vs 342, visible stutters about twice as many; on a one-die 8-core CPU Windows already has what the hint knows, and a hint by 2-second load can move the game's main thread off the core CPPC ranks best). The code of test71 is reverted; the tray has Game threads only again; the saved switch IdealHint is cleared at start. Hints test71 gave were put back when it exited for this update.

**Test build 2.1.0-test71** (09.12.2026). Owner: "the ideal processor as a constant hint to the scheduler: not constant migration, but constant help with all cores and threads; its own switch in the tray".
- **Ideal cores** (tray switch, setting IdealHint, off by default; core/src/engine/ideal_hint.rs): one system reading every 2 s (no handles) gives every thread's CPU time; a thread that really works (3% of a core and more, smoothed) gets an ideal processor ONCE and keeps it, on the physical core with the least hinted work inside what its process may use; the game of Game threads comes first (its heavy threads on the V-Cache die or the P-cores, away from pinned device interrupts) and other programs' heavy threads keep off its heavy cores; a hint moves only when two heavy threads share a physical core while another core is nearly free (once a minute per thread, two a pass); never affinity or CPU sets; never system, security, audio / voice / VR, anti-cheat processes, games under an anti-cheat or threads Game threads controls. Off, exit or "Put everything back": every living thread gets its own ideal processor back.

**Test build 2.1.0-test70** (09.12.2026). Owner: "the dock goes into the black box until better times: cut it out of Toolbox and wherever possible, keep the sources".
- Toolbox no longer builds, carries, updates or offers Domain Dock (the tool, the tray relay and the dock resource are gone; dock/ keeps the sources and builds on its own).
- Where an earlier version set the dock up, Toolbox takes it off once, outside a game: the dock's own --restore (the Windows taskbar and Start back as they were), its autostart value and logon task removed, "Windows Start menu off completely" undone (Scancode Map back to the PC's own value; the Windows keys return after the next restart, and until then the relay keeps turning F24 into the Windows key), DomainDock.exe deleted. Its settings in %APPDATA%\Domain OS\Dock stay.

**Test build 2.1.0-test69** (09.12.2026, dock unchanged 0.6.1-test65), from test67 (test68, the Grobyq port, was withdrawn by the owner and deleted; this number is above it so a PC that took test68 updates). Owner: "remove the lowering of the background" and "when Game threads is on, the priority of the browser, Discord, Steam, messengers and any music goes down at once, as our Toolbox did before".
- **System threads removed** (it lowered threads of the desktop, Explorer, svchost, Steam, Discord and others): gone from the tools list and the tray panel; a switch left on by an older version is turned off at start and the next pass gives back what it held.
- **Game threads lowers background programs** (new switch in the Game threads tool, on by default, setting GameBgLower): while the game runs, browsers, Discord, Steam, messengers and music (core/src/engine/game_bg.rs) of the user's session get class Below normal, I/O Low and memory priority Low; never EcoQoS, the timer or cores, never the program in front, never an anti-cheat; put back when the game ends, Game threads goes off or "Put everything back". Discord and music pass the old voice / audio deny list on the owner's request.

**Test build 2.1.0-test67** (08.12.2026, dock 0.6.1-test65), after the owner's look at test66: "still about 0.5 s before letters are read; the rows going down look like 60 frames".
- Letters right after Win: the dock's keyboard hook now marks Start as coming the moment it asks for it, so the letters typed from that moment go to Start's search even before Start exists on the screen (they wait in its queue behind the open). Start's lists (apps, files, games) are built once when the dock starts and refreshed right after Start's first frame, not before it. Lab 5v: Win and two letters at once, both in the search.
- The end of closing: the exact last frame (the copy exactly on the dock) is drawn before the dock comes back; with the faster timeline the last drawn frame was up to 1.7 px wider (lab 5y caught it).
- The rows' and the results panel's clock is the performance counter; GetTickCount64 moves in 15.6 ms steps, so at 144 Hz the rows moved in uneven steps.

**Test build 2.1.0-test66** (08.12.2026, dock 0.6.1-test64), after the owner's look at test65.
- Typing in Start's search: as Windows' own Start does it (its search is kept ready and keys typed while it opens are kept for its box), every key typed while our Start is open but not yet in front goes straight to its search through the dock's keyboard hook: none reaches the program behind, none is lost. Lab 5w: Start opened without the keyboard while another window is in front and typing "ab": the search holds "ab".
- Filtering the columns: rows no longer vanish at once; each row follows the filter in 180 ms, fades and sinks while its place closes, so the rows above glide down; rows that match again come back the same way; an empty column dims smoothly.

**Test build 2.1.0-test65** (08.12.2026, dock 0.6.1-test63), the owner's list after test64.
- Smoother Start frames: a frame used to redraw and hand Windows the whole monitor with the dim. Now the dim is its own plain window that Windows fades by itself (one alpha), and Start's window covers only the band where its parts can be. Under Wine a frame went from about 90 ms to about 50 ms (software drawing; a real PC is much faster). Frames are paced by the screen refresh (DwmFlush), so a 144 or 165 Hz monitor gets that many.
- Faster: the open / close timeline runs 1.5x (about 0.45 s).
- Typing right after opening: Start takes the keyboard before its first frame, and keys are drawn at the next screen refresh (one frame for fast typing, not one per key).
- Long names: a Store app's package id ("Publisher.AppName") shows as the app's display name; every column header is cut to its column with an ellipsis.
- The log tells how long opening took and the frames' average and longest time ("start: open took", "start: frames").

**Test build 2.1.0-test64** (07.12.2026, dock 0.6.1-test62), the owner's list after test63.
- Top bar music: only the playing bars (or the pause mark) and previous / play-pause / next, always shown; no song name and no new-song popup ("the music problem was not fixed; keep the bars and the buttons, remove the name"). The capsule keeps one width playing, paused and on hover ("the panel must not grow").
- Start opening and closing: a softer curve, cubic-bezier(.4, 0, .2, 1), soft at both ends, closing is the same curve backwards; the columns rise 10 px and scale from .98 (were 18 px and .96).
- Start search: the pill stays where it is while typing (its place comes from the columns with all their rows, not the filtered ones); the results panel slides out of the pill upward (220 ms, back 180 ms) and has one fixed height of six rows (more scroll). Lab 5t checks the pill position and the panel height for two queries.

**Test build 2.1.0-test63** (07.12.2026, dock 0.6.1-test61), after the owner's look at test62.
- Closing Start: "a jerk and a slight shrink at the very end". The real dock was shown with its old picture and redrawn a frame later, and Start's copy of the dock had no separator between pinned and running programs and a darker fill. Now the dock is redrawn before it shows, then Start hides, and the copy ends exactly on the real dock (lab 5y: within 1 px, measured 0).
- Spotify: "the name must change instantly". A change of Spotify's window title redraws the top bar at once (before, at the next redraw). Lab 5z: a stand-in named Spotify.exe changes its title; the bar shows the new song in 0 ms under Wine (limit 150 ms).

**Test build 2.1.0-test62** (07.12.2026, dock 0.6.1-test60), after the owner's report on test61: "Start does not open, song switching still lags".
- Start: the new Start is one window over the whole monitor, so Windows told the dock "a full-screen app is in front" (ABN_FULLSCREENAPP) the moment it opened, and the dock closed it at once (the owner's log: Start open, then closed within a second). The dock's own windows never count as a full-screen app now. Wine never sends this notice; lab check 5x sends it by hand.
- Music: Spotify updates its Windows media session a second or more after a song changes, its window title ("Artist - Song") at once; while Spotify plays, the top bar takes the name from its title.

**Test build 2.1.0-test61** (Start part; dock 0.6.1-test59), the owner-approved "Пуск внутри дока" (clickable mockup `DomainOps/docs/mockups/dock-v3/proto-dock.html`).
- **Start inside the dock** (`dock/src/startcols.inc`, in place of the old panel's drawing in `menu.inc`):
  - The Windows key spreads the dock's icons apart, and above each one a column of its things rises.
  - Start: up to 4 Start pins, Параметры, Все приложения (Tab), Питание. Питание turns the column into Назад, Сон, Перезагрузка, Выключение, В BIOS, Заблокировать, Выйти; they go through the command parser, so restart and shut down wait 3 s in the capsule with Cancel.
  - Toolbox: open it, and whether it runs.
  - Explorer: the 3 newest recent files, Загрузки, Документы.
  - Steam, Epic, Riot: their games from `games.inc`.
  - The app that owns the media session: a player with previous, play and next.
  - Any other app: its windows by title (a click brings one up), and Новое окно or Открыть.
- One layered window over the monitor, drawn only while something moves or changes. The real dock is hidden while Start is open; Start draws its own copy of it in the same place and size.
- **Timeline** (the prototype's numbers, ms): dim 0+220; the slots widen 0+420; column i fades 32i+340 and rises 32i+460; the search pill 120+300.
  - Every part uses cubic-bezier(.16,1,.3,1).
  - Closing plays the same parts in reverse order, the last column first, with the same ease-out curve (owner: a mirrored ease-in felt slow at the start and abrupt at the end).
- **Search:** typing filters the column rows (a column with nothing left dims). Apps, files, settings and commands (RU/EN) are listed in a panel above the pill, and All apps is shown in the same panel.
- **Keyboard:** arrows move over the columns, Enter runs. Esc steps back: power, then the text, then All apps, then Start. A click on the empty screen closes.
- **Many apps** (owner rule):
  - Closed dock: with W = monitor width minus 80 dp, the icons shrink toward 40 dp only when the dock would be wider than W. If it still does not fit, the apps past the edge fold into one last tile (three dots and a count), and a click lists them in the dock's menu.
  - Open Start: a column is clamp(W / n, 150, 184) dp. When n x 150 > W, the first W / 150 - 1 apps (pinned first, then running, in dock order) get a column and the last slot is "Ещё N" with the rest as rows. Search still covers every app.
- **Wine lab:**
  - New check 5t: one column per dock app, the real dock hidden, typing filters to 0 rows, the first Esc clears the text, the second closes and the dock comes back. Then 20 dock apps: columns inside the monitor and an "Ещё" column.
  - New hooks: `--labtype "<text>"` and `--labesc`; `--labstate` also logs the dock's base, fold and visibility, and the columns.

- **Tray:** the host now reads tray messages of any NOTIFYICONDATA size from the first version up; older-format icons (936 bytes, no GUID) were dropped before (owner: Spotify's icon missing).
- **Top bar music** (also in test60): the playing session is chosen among all sessions; 0.5 s polling while playing, re-checks after a change.
- **Wine lab:** 5u older-format tray icon.
- The Domain Explorer (own file window) was built for this test and then dropped before release by the owner's decision ("не делай кастом проводник"); its source is kept outside the build in DomainOps/archive/domain-explorer-2026-12-07.

**Test build 2.1.0-test36** (05.12.2026): Toolbox's own tray panel opens under Domain Dock's tray panel when it was opened from there (it used to sit on it: the dock cannot move an elevated window). Domain Dock: no z-order toggling of the tray and no 12 ms move loop for a program's menu any more (the tray flickered on a right click): the menu is made top-most once and placed again at most three times, only while it covers the tray; a tray icon smaller than its box (Epic Games, 16 px) is replaced by the program file's large icon; every capsule's monitor is written to dock.log.

**Test build 2.1.0-test35** (05.12.2026): Domain Dock tray host: an icon that only shows up through a change (NIM_MODIFY with an icon, message or tooltip) is learned; elevated programs (GearUP) never get the medium-integrity "TaskbarCreated" request, so their icons added before the dock started now appear at their next change.

**Test build 2.1.0-test34** (05.12.2026): Domain Dock: the tray waits for a program's menu from the right button DOWN (Chromium/Electron programs such as Discord open it on the down, before the up); the watcher started there is reused on the up.

**Test build 2.1.0-test33** (05.12.2026): Domain Dock: while a caption-less popup of the program whose tray menu was asked for is in front (Discord's Chromium menu), the tray stays open and looks again every 100 ms; it closes only when a captioned window comes to the front or the click went elsewhere.

**Test build 2.1.0-test32** (05.12.2026): Domain Dock, tray menus of Chromium/Electron programs (Discord): while a program's menu is shown the tray panel is not top-most and the menu is raised above it; a menu moved back onto the panel by its program is placed again for half a second; a program that closes one menu and opens another is followed; when the menu is over, the tray closes only if a normal window came to the front (a command opened it, or a click elsewhere), otherwise it keeps the focus.

**Test build 2.1.0-test31** (05.12.2026): Domain Dock: every tray icon is drawn the same 24 dp, its empty transparent margins cut off first (the programs hand in icons of different sizes).

**Test build 2.1.0-test30** (05.12.2026): Domain Dock starts right at sign-in: Toolbox registers the logon task `\\Domain OS\\Domain Dock` (the signed-in user, least privilege, normal priority, no time limit, `DomainDock.exe --logon`), so the Windows start-up delay of Run entries no longer shows the Windows taskbar for seconds. The HKCU Run value stays as the switch and the fallback: with `--logon` the dock starts only while that value exists, so Undo (which removes it) and Bring back the Windows taskbar (which also deletes the task) leave nothing that starts the dock. A dock turned on by an older Toolbox gets the task once.

**Test build 2.1.0-test29** (05.12.2026): Domain Dock: when the icon from a program's app id cannot be had, the program file's icon is used, and then the window's own icon (Steam showed an empty outline); a pinned Squirrel launcher (Discord, Slack: ...\\Update.exe) owns the windows of ...\\app-x.y\\*.exe, so a program started from the dock gets no second icon.

**Test build 2.1.0-test28** (05.12.2026): Domain Dock: the tray closes when another window comes to the front (a program opened from its tray menu), except while a program's menu is shown from it; a program's helpers from its own folder count as the program when its menu is looked for (Steam's tray menu comes from steamwebhelper.exe; never for the Windows folder).

**Test build 2.1.0-test27** (05.12.2026): Dock settings opens the Domain Dock page itself (Shell::OpenDockPage), not just the tools list; the capsule's language chip switches the layout of the window in front (WM_INPUTLANGCHANGEREQUEST, HKL_NEXT), Win+Space only on the desktop.

**Test build 2.1.0-test26** (05.12.2026): Domain Dock 0.5.0: the capsule's panels from the owner's interactive mockup: a calendar under the clock (wheel / arrows change the month, Today, the hovered day shows weekday and week, a row opens Windows' notifications) and quick settings under sound and network (master volume by drag and wheel, mute, the output device opens sound settings, volume per program from Windows' audio sessions, network adapter, speed and internet, Bluetooth / Wi-Fi / all radios through Windows.Devices.Radios, links for night light, project, display). Toolbox lets the unelevated dock through for exactly a registered message DomainOS.Toolbox.Open (shows Toolbox on the Domain Dock tool), WM_CLOSE and WM_SYSCOMMAND (ChangeWindowMessageFilterEx), and opens the dock tool for `--page dock`; Dock settings works when Toolbox is closed to the tray, minimized or not running; Close window and minimize / restore work for Toolbox; a minimized window is restored with its own SC_RESTORE like the Windows taskbar.

**Test build 2.1.0-test25** (05.12.2026): Domain Dock: the dock and the top capsule wait the same 200 ms and leave together when another window comes to the front; the Windows-key hook runs on its own thread (above normal), so a key press in a game never waits for the dock's drawing; Open Toolbox / Dock settings first double-click Toolbox's own tray icon through the tray host (no permission needed), then start Toolbox.

**Test build 2.1.0-test24** (05.12.2026): Domain Dock: a minimized window comes back the way it was (maximized windows with SW_SHOWMAXIMIZED, from their placement); the Alt+Tab way (SwitchToThisWindow) is used only when the window is still minimized 120 ms later (elevated programs such as Toolbox) - test19-23 restored a maximized browser as a normal window cut at the top.

**Test build 2.1.0-test23** (05.12.2026): Domain Dock: the end of a full-screen game is also checked by the dock itself every 100 ms (is the window in front still covering its whole monitor?), so after a game in exclusive full screen at another resolution is minimized (Win key), the dock and the capsule come back even when Windows sends no "full screen ended"; the layout is refreshed for the restored resolution.

**Test build 2.1.0-test22** (05.12.2026): Domain Dock: the dock and the top capsule slide away and back evenly over 260 ms on a soft curve (no sharp start), and wait 200 ms after another window comes to the front before hiding.

**Test build 2.1.0-test21** (05.12.2026): Domain Dock 0.4.0: the top bar becomes the owner's mockup variant G, one capsule at the top centre (logo and Domain OS, time and date, network, sound, language, tray) that reserves no strip and hides like the dock: it slides up when the window in front reaches it and comes back when the mouse touches the top edge under it, while the mouse is on it or the tray is open; windows use the full screen height at the top too.

**Test build 2.1.0-test20** (05.12.2026): Domain Dock: dock icons can be dragged to a new place (Start stays first, pinned among pinned, saved); a program's tray menu is given the point under the tray panel and is placed the moment Windows reports it shown (WinEvent, no polling), so it no longer jumps; the tray stays open when a menu closes with the mouse over it (a right click on the next icon); the tray host forwards without SMTO_BLOCK (Explorer may call back during appbar and work-area changes) and the dock checks every second that the work area starts under the top bar, re-placing the bars if not (logged); Open Toolbox / Dock settings let Windows ask for permission (SEE_MASK_FLAG_NO_UI had silently cancelled it).

**Test build 2.1.0-test19** (05.12.2026): Domain Dock: a minimized elevated program (Toolbox) comes back on a dock click (restored the way Alt+Tab does it); Explorer's own tray icons ("Speakers:" and the like) are not listed, the top bar has them; a right click on a second tray icon no longer closes the tray (only the latest menu decides); a program's tray menu never covers the tray panel (moved just under it); a wired connection shows an Ethernet icon instead of Wi-Fi (interface of the default route); the top bar is fully opaque.

**Test build 2.1.0-test18** (05.12.2026): Domain Dock: a click on the program in front minimizes it the way the Windows taskbar does (the window's own minimize command, SC_MINIMIZE), also when another window of the same program is in front; every dock click is written to dock.log (program, windows, minimized or brought up).

**Test build 2.1.0-test17** (05.12.2026): Domain Dock 0.3.0, a new tray (owner: the UI Automation tray was unstable): the dock hosts the notification area the way other taskbars do, without touching Explorer. A hidden top-most `Shell_TrayWnd` window (title `DomainDockTrayHost`, own thread) receives the programs' Shell_NotifyIcon messages and passes every message on to Explorer's taskbar unchanged, so Windows' tray, balloons, toasts and appbars keep working; if the dock ends, programs talk to Explorer again. The tray shows only live icons (no more programs that once had an icon, like Chrome), drawn at their own size, and a click is sent exactly as Explorer sends it (down/up, NIN_SELECT, WM_CONTEXTMENU with the icon's place, double click, AllowSetForegroundWindow), so menus open at once next to the icon; the tray stays open while the menu is shown. The host window mirrors the taskbar's rect, forwards taskbar commands and asks programs for their icons again after an Explorer restart.

**Test build 2.1.0-test16** (05.12.2026): everything of test15 (not published on its own) plus: Ctrl+Backspace deletes the last word in the Start search; the profile button reacts only on its own size; Dock settings (Toolbox) and Open Toolbox bring the running Toolbox window forward or start Toolbox, failures are written to dock.log.

**Test build 2.1.0-test15** (05.12.2026): Domain Dock: when the tray opens, the notification icons are found once in the background, so a right click asks the program for its menu at once (the full search stays as the fallback); the tray stays open while the program's menu is shown and closes with it, like the Windows hidden-icons flyout; a click on the program in front minimizes it, like the Windows taskbar.

**Test build 2.1.0-test14** (05.12.2026): Domain Dock: the dock never changes size on hover, the hovered icon grows only into its own free space (108 % by default, 115 % at most, the Toolbox slider follows); new programs show at once and at full size: a program started from the Start menu gets its icon the moment it is clicked (matched to its window later by .exe or app id), any other new window within 25 ms; a right click in the tray keeps the tray open until the program's menu is there, the icon is looked for every 50 ms instead of fixed waits and the program's menu is moved to the icon within 8 ms; with the free bottom the dock moves away at once when a new window comes to the front.

**Test build 2.1.0-test13** (05.12.2026): Domain Dock 0.2.0 in the Toolbox look chosen by the owner from the mockups: top bar variant B (logo and the program in front, time and date in the centre, quiet icons for network, sound, language, notifications and the tray), Start menu variant 1 (search, tabs with a rose underline, pinned grid with small real icons, recent files, a Domain OS status column; Apps by letter with a jump list and the Windows folder), the dock with a neutral panel where the hovered icon stays inside, a soft hop on click and new programs shown at once; the Golos Text and JetBrains Mono fonts embedded (SIL OFL). Also: the tray menu comes from the tray icon (not the taskbar button), one click / double click as in Windows, End task ends every process of the program, File Explorer and other pinned apps get the dot instead of a second icon, a dragged window never stays under the top bar, the search text can be selected (mouse, double click, Ctrl+A/C/V/X), the menu opens and closes on the same 180 ms curve, `DomainDock.exe --shot <folder>` draws the parts into BMP files.

**Test build 2.1.0-test12** (05.12.2026): Toolbox carries Domain Dock (its sources are now in `dock/`, built by build.sh and embedded as the resource DOMAIN_DOCK). At every start Toolbox compares the embedded dock with the installed `C:\Program Files\Domain OS\DomainDock.exe` and replaces it when it differs: only where the dock is installed (never after Undo), never during a game, the running dock is closed with its own `--restore` (the Windows taskbar comes back for those seconds), the file is swapped by renames with the old one put back on any failure, and the dock is started again as the signed-in user. The new dock: the program's own menu on a right click in the tray (through UI Automation, also for icons in the hidden-icons flyout), sharp tray icons, no names over the dock icons, End task in the icon menu, menus anchored to the icon, Apps sorted by letter with all Windows apps in one Windows folder, animations paced by the screen refresh, Win+X (the Windows quick-link menu), Win+1..9, Win+B (our tray) and Win+T (next program) done by the dock, windows use the whole screen height (the dock slides away from a window that reaches it and comes back at the bottom edge; switch in the tool), the program's own tray menu moved next to the clicked icon, and the hidden Windows taskbar gets an empty region (nothing to draw even when Explorer shows it for a moment).

**Test build 2.1.0-test11** (05.12.2026): Domain Dock tool: icons from 28 px, menu size 100 % by default.

**Test build 2.1.0-test10** (05.12.2026): Domain Dock tool: a Menu size slider (60-100 %, default 80 %).

**Test build 2.1.0-test9** (05.12.2026): a new tool "Domain Dock" (section Desktop): turns on the Domain Dock that comes with the playbook (a dock with your programs, the Domain OS Start menu opened by the Windows key, a thin top bar), its settings (icon size, growth under the mouse, opacity, dots, animations, accent, Windows key, top bar, full-screen hiding, hiding the Windows taskbar) and "Bring back the Windows taskbar", which closes the dock and returns the Windows taskbar and Start menu exactly as they were. The dock runs as the signed-in user, never elevated.

**Test build 2.1.0-test8** (04.12.2026): the NVIDIA driver tool works the way NVIDIA Profile Inspector does: its driver entry points for writing, reading, listing and resetting settings (they also take settings the public NVAPI does not expose; the public ones are the fallback), the current global profile (GetCurrentGlobalProfile) instead of the base profile, NVIDIA's predefined value read from predefinedValue, and for a game profile the value inherited from the global profile shown.

**Test build 2.1.0-test7** (04.12.2026): the "Not supported by this driver" lock of test6 is removed: the driver's list (EnumAvailableSettingIds) leaves out settings it still keeps (Ultra Low Latency - CPL State). Unknown settings are found at Apply, as in test5.

**Test build 2.1.0-test6** (04.12.2026): settings the installed driver does not list (NvAPI_DRS_EnumAvailableSettingIds) are marked "Not supported by this driver" and cannot be changed, instead of being skipped at Apply.

**Test build 2.1.0-test5** (04.12.2026): a setting the installed driver does not know (NVAPI_SETTING_NOT_FOUND) is left out and named; the rest of the Apply or import is written (it stopped the whole write before).

**Test build 2.1.0-test4** (04.12.2026): a .nip profile without programs (also without a name, as hand-made files have) is imported into the base profile and the preview says so; binary and string values (for example the Resizable BAR size limit) are imported, exported and put back too; only QWORD values are left out, by name.

**Test build 2.1.0-test3** (04.12.2026): Import .nip opens the Windows Open dialog; the user picks any .nip file.

**Test build 2.1.0-test2** (04.12.2026): Apply no longer stops with "Missing EndGroup()" (the confirmation closed its layout group after its child window).

**Test build 2.1.0-test1** (04.12.2026): the NVIDIA driver tool (see "NVIDIA driver settings" above).

**Release 2.0.2** (04.12.2026). Two switches in Game profile, off by default and only with the user's own consent: games under Easy Anti-Cheat and VALORANT can get the game mask. Not approved by Epic or Riot. The process class High is no longer offered: it was never applied.

**Release 2.0.1** (03.12.2026). The test builds 2.0.1-test1 and test2 below, with the same code. A restarted game is handled again by itself; the installed games are found; System threads have a second mode and a switch for every program.

**Test build 2.0.1-test2** (03.12.2026): a game that is closed and started again is handled again by itself (mask, affinity, class, thread rules), also while another program still holds the ended one and when an anti-cheat does not let it be opened.

**Test build 2.0.1-test1** (testers only, 03.12.2026).

- Game profile: the installed games are found by the launchers' own records (Steam, Epic, GOG, EA, Ubisoft, Battle.net, Riot, Xbox) and ticked by the user; an anti-cheat game is shown and can never be ticked (`core/src/system/game_find.rs`).
- System threads: a second mode, "Always while on", works without a game; it has its own consent. Each of the 30 programs of its profile has its own switch.
- Virtual processors: every core-dependent tool is tested on 53 processor layouts (`core/src/auto/virtual_cpus.rs`).
