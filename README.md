# DomainScheduler

**English** | [Русский](README.ru.md)

![Domain OS Toolbox 2.0.0: the list of tools and the thread rules of a game](docs/media/toolbox-en.png)

**Website:** [6kane1.github.io/DomainOS](https://6kane1.github.io/DomainOS/) · **Guides:** [CS2 stutters](https://6kane1.github.io/DomainOS/guide-cs2-stutter.html) · [1% low and 0.1% low](https://6kane1.github.io/DomainOS/guide-1-percent-low.html) · [DPC latency](https://6kane1.github.io/DomainOS/guide-dpc-latency.html) · **[Discord](https://discord.gg/wBGsV7WEpm)**

A user-mode Windows utility that tunes how the scheduler places a game's threads and how much
room background programs take. Its goal is **steadier frame times** — better 1% and 0.1% lows
and a more even frame pacing — not a higher average FPS.

Since 1.17.0 it is a native program: the logic is a Rust library, the window is C++20 with Dear ImGui and
DirectX 11, and both are linked into one static `DomainScheduler.exe` of about 8 MB. It keeps the behaviour, the
storage, the command-line switches and the scheduled task of the C# Toolbox 1.16.x (see
[Compatibility with the C# Toolbox](#compatibility-with-the-c-toolbox)).

> **Read this first**
> - **Average FPS does not go up.** The program does not make the CPU or GPU faster. It works on
>   the worst frames: 1% low, 0.1% low, p99 frame time.
> - **Not every PC benefits.** On some builds the difference is within measurement noise, and on
>   some it can be negative. Measure on your own system (see [How to check the effect](#how-to-check-the-effect)).
> - Steadier frame times also mean a more *consistent* input-to-screen delay. The program does not
>   measure or reduce input latency directly.
> - Everything is reverted when the game closes, when you turn it off, and when you exit. After a
>   crash the next start restores what was changed.

## What it does

- **One-button Auto mode, nothing to set up.** A game the rules know (CS2, Dota 2) is recognised by its process name
  as soon as it runs. Its threads get the priority their rule names: `MainThrd` two steps up, `GlobPool` and
  `D3D11RenderThread` one step up, the threads of `embree3.dll` and `phonon.dll` two steps down, of `video64.dll` one
  step down. The first rule that fits wins; the rules are applied again every 2 seconds. The game's power-saving mode
  is switched off. The game's priority class, cores and preferred cores are not changed.
- **Background layer, always on with Auto.** While Auto handles a game, other programs get Below-normal priority,
  lowest I/O priority, low memory priority and EcoQoS. Audio, voice, streaming, VR, launchers and Explorer are never
  touched. Everything goes back when the game ends.
- **Two optional switches in Settings, both off by default:** the driver latency watch (drivers that took 1 ms or
  more go to the log; nothing is changed) and "Optimization (testing)", which lowers threads of Windows itself (dwm,
  Explorer, svchost, input programs and others) while a game runs.
- System-critical processes and anti-cheat software are never opened or changed.
- **Built-in presets** for Windows components and common background apps; your own presets with
  import, export and profiles.
- **Core masks** with a visual CPU map, interrupt-aware refinement and optional core reservation.
- **Devices page**: interrupt pinning and the automatic layout (writing is open since 1.16.0 and asks for confirmation first).
  The layout moves only the graphics card, the mouse's USB controller and the wired network card: one physical core
  each, away from the game's five leading cores and from core 0 (1.17.4). Everything else stays where Windows
  put it; with 6 cores or fewer nothing is moved.
  On a desktop the layout also switches the wired network card's interrupt moderation off when its driver offers the
  setting (1.17.4; backed up, back with "Restore all devices").
- **Frame-time watchdog.** If p99 frame time gets worse after the changes, they are taken off,
  re-measured, and kept off if the regression is real.
- **Check page** (1.16.0 Test 1.1): one 30-second run while you play — FPS, 1% / 0.1% low, longest frame, hitches and
  how long the game's threads wait for a processor; the report is saved on the desktop. Nothing in the game is opened
  (kernel trace and DXGI frames only).
- **Thread map** (1.17.0, Scheduler section): the game's processes and threads as a live graph (who wakes whom, who
  waits on whose lock, who takes whose core, who calls whom) over a 30 s history. Its kernel trace runs only while the
  page is on screen.
- **Cache cleaner**, autostart through Task Scheduler, a one-click report, a colour-coded log. The program measures its
  own load by thread; when threads outside the known list use a quarter of a core or more, the log names them.

No kernel driver, no DLL injection, no hooks, no memory patching — only documented Windows APIs
(affinity, CPU Sets, ideal processor, priority classes, thread priority and boost, I/O and memory
priority, EcoQoS). Nothing leaves the machine.

## Requirements

- Windows 10 (1903 or newer) or Windows 11, x64
- Administrator rights (the program asks for them at start)
- No runtime to install: the release build is one static exe (about 8 MB)

## Quick start

1. Run `DomainScheduler.exe`.
2. Press **Turn on** and start the game.
3. To undo everything: **Turn off**, **Revert**, or exit from the tray icon.

## How to check the effect

1. Pick a repeatable scene (the same map, the same demo or benchmark run).
2. Record 1% low, 0.1% low and p99 frame time with CapFrameX or PresentMon — three runs with the
   program off, three with it on.
3. Compare the *typical* values. A difference of a few percent is noise.
4. If the lows did not improve on your system, the program has nothing to give you there — turn it
   off; nothing stays changed.

## Honest limits

- Thread rules exist for CS2 and Dota 2 only.
- On dual-CCD X3D the big-cache CCD is the better choice for most games, not for every game.
- If the GPU is the bottleneck, CPU scheduling has little to change.
- CS2 under FACEIT is handled (FACEIT confirmed in writing on 25.11.2026 that their anti-cheat allows thread
  priorities). Games under other kernel anti-cheats (Vanguard, EasyAntiCheat, BattlEye and others) are not opened. Since
  2.0.2 the user can allow six Easy Anti-Cheat games and VALORANT with two switches (off by default, the game mask only).
  Neither Epic nor Riot approved that: the account can be banned, with Vanguard also the PC. Check the rules of
  your league or platform before using any third-party tool.
- The built-in presets are a starting point; review them for your own software.
- The program runs with administrator rights (without a UAC prompt only if that playbook option was ticked; off by
  default since playbook 2.1.9). Everything it
  restores or acts on by itself is kept where only administrators can write (see below), and every restored value is
  checked against what the program itself writes. Since 1.17.0 the program is one static exe with no runtime host:
  nothing is unpacked into `%TEMP%` at start (the C# Toolbox 1.16.x and older had its .NET host unpack native
  libraries there on the first start of a run). With UAC prompts switched off, any program of an administrator account
  can get administrator rights anyway; these protections matter most when UAC prompts are on.

## GPU overclock

Behind its own feature flag (Settings → feature flags → GPU overclocking, open by default since 1.16.0; nothing is written until you apply a profile) the Graphics card page
offers a small, careful overclock with named profiles, one of which can be applied at every start.

- **NVIDIA** (through the NVIDIA driver): core and memory clock offsets and the voltage boost (0–100 % of what the
  maker allows).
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

## Project status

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

Test builds are encrypted and live in a private repository that only the developer and invited testers can see. 401 automated tests run against a simulated Windows (`cargo test`, see [Tests](#tests)), including fuzz tests of every parser of outside data and a key-rotation drill. Hardware coverage is narrow: please report your CPU, Windows build and before/after numbers in the issues.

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
  src/gpu            GPU overclock (NVIDIA, AMD) and its profiles
  src/ffi            the C ABI for the app (header app/src/dos_core.h): the long-lived objects, start-up, command line,
                     single instance, update hand-over
  res/               embedded into the exe: lang/ (en.json, ru.json, tables.json, threads.ini), ru.native.json
  tests/             integration tests (parity_gaps.rs), signature test samples (data/sigsample)
threadmap/           Rust crate threadmap: the Thread map logic (graph, history, layout), linked into dos_core (threadmap.h)
app/                 the window: C++20, Dear ImGui + DirectX 11 + Win32; no logic, everything that decides or changes
                     something is a call into the core
  src/               shell (main, window chrome, sidebar, theme, widgets, tray, error popup, charts, bridge to the core)
  src/pages/         one file per page
  src/app.rc         icon, manifest, embedded fonts
  third_party/imgui  Dear ImGui 1.92.9b (vendored, with its LICENSE.txt)
  res/               app.ico, app.manifest (administrator, per-monitor DPI v2), Fonts/ (Inter, JetBrains Mono)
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
cd core && cargo test --locked --features testsupport   # 344 unit tests + 4 integration tests (tests/parity_gaps.rs)
cd threadmap && cargo test --locked                     # 28 tests
```

401 tests on Linux. A Windows build of the tests runs 364 core tests (6 of them only exist on Windows). The logic runs
against a fake Windows, so nothing on the PC is changed. On GitHub, `tests.yml` runs these tests on Ubuntu (area G of
`tests/run-all.py`) and on windows-latest.

### Proof that an exe is built from this source

`.github/workflows/toolbox-build.yml` of 6kane1/DomainOS builds Toolbox on GitHub's machines (ubuntu-latest): the
pinned toolchain (`.github/actions/native-toolchain`, llvm-mingw checked by SHA-256), the tests first, the crates exactly
as in `Cargo.lock` (`--locked`), build paths taken out of the exe (`--remap-path-prefix`). Every exe gets a signed
build-provenance attestation and an attested SPDX SBOM (`tools/make-sbom-native.py`: the crates, Dear ImGui, the fonts,
the build tools). Check any copy with the GitHub CLI:

```
gh attestation verify DomainOS-Toolbox-1.17.4.exe -R 6kane1/DomainOS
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
- **Settings → Factory reset** removes all of the above.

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
2. What users do: update Toolbox at once (Update on the home page), or, until the fixed version is out, turn off
   *Check for updates* in Settings and install nothing offered by Toolbox; the website and GitHub Releases (verify
   with `gh attestation verify`) stay the trusted source.
3. Publish the fixed Toolbox (signed with the backup key) as soon as it is built, and say so in the same places.
4. Afterwards: in the changelog, name the revoked key id and the new key ids, and what happened.

## Team

- **6kane1** — author and developer of Domain OS.
- **Zero Unflesh (zero_wake)** — co-owner of Domain OS and owner of AerialOS. Made a very large contribution to this project.

## License
**Domain OS License 2.0** — all rights reserved (see [LICENSE](LICENSE)). You may read the code and use the official releases free of charge, for personal non-commercial use, on your own PCs. Copying, re-uploading, publishing changed versions or builds based on this code, removing the author notices and selling are not allowed without the author's written permission. **"Domain OS", "Domain OS Toolbox" and the Domain OS logo identify the author's work: they may not be used for other playbooks, builds, tools, sites, servers or channels, and no other work may be presented as Domain OS or based on it.** Versions published before 18 November 2026 under MIT stay MIT for the copies obtained then.
Windows is a trademark of Microsoft; this project ships no part of Windows.

**Release 2.0.2** (04.12.2026). Two switches in Game profile, off by default and only with the user's own consent: games under Easy Anti-Cheat and VALORANT can get the game mask. Not approved by Epic or Riot. The process class High is no longer offered: it was never applied.

**Release 2.0.1** (03.12.2026). The test builds 2.0.1-test1 and test2 below, with the same code. A restarted game is handled again by itself; the installed games are found; System threads have a second mode and a switch for every program.

**Test build 2.0.1-test2** (03.12.2026): a game that is closed and started again is handled again by itself (mask, affinity, class, thread rules), also while another program still holds the ended one and when an anti-cheat does not let it be opened.

**Test build 2.0.1-test1** (testers only, 03.12.2026).

- Game profile: the installed games are found by the launchers' own records (Steam, Epic, GOG, EA, Ubisoft, Battle.net, Riot, Xbox) and ticked by the user; an anti-cheat game is shown and can never be ticked (`core/src/system/game_find.rs`).
- System threads: a second mode, "Always while on", works without a game; it has its own consent. Each of the 30 programs of its profile has its own switch.
- Virtual processors: every core-dependent tool is tested on 53 processor layouts (`core/src/auto/virtual_cpus.rs`).
