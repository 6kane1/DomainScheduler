<picture>
  <source media="(max-width: 640px)" srcset="docs/media/header-phone-en.svg">
  <img src="docs/media/header-en.svg" alt="Domain OS Toolbox" width="100%">
</picture>

**English** · [Русский](README.ru.md) · [Website](https://domainos.dev/scheduler.html) · [Articles](https://domainos.dev/articles.html) · [Discord](https://discord.gg/wBGsV7WEpm)

The source of **Domain OS Toolbox** (`DomainScheduler.exe`), the user-mode program of [Domain OS](https://github.com/6kane1/DomainOS). While a game runs, it sets the priorities of the game's own threads by the rules of its profile. Every other tool acts only when you use it.

It is not a separate download. [Domain OS Setup](https://github.com/6kane1/DomainOS/releases/latest/download/DomainOS-Setup.exe) installs it, and it runs only on Domain OS; on any other Windows it shows a lock screen and changes nothing. The exe in the releases of DomainScheduler is the file Toolbox updates itself from.

## Rules of the CS2 profile

```diff
  threads by name
+ MainThrd          Highest
+ D3D11RenderThread Above normal
+ GlobPool          Above normal

  threads by module
- video64.dll       Below normal
- embree3.dll       Lowest
- phonon.dll        Lowest
```

The list is read top-down and the first rule that fits a thread wins. Rules can be edited, switched off and added. Only CS2 has a factory set of thread rules; for another game you write and measure your own.

<picture>
  <source media="(max-width: 640px)" srcset="docs/media/toolbox-rules-phone-en.png">
  <img src="docs/media/toolbox-rules-en.png" alt="Domain OS Toolbox: the list of tools at the left, the thread rules of CS2 open at the right" width="100%">
</picture>

## Tools

- **Optimization.** Game threads, the game profile, thread rules.
- **Cores.** Game mask (CPU Sets), process affinity, cores for single programs, interrupts, core reserve, topology. Off by default.
- **Graphics.** Clock offsets with profiles and a crash guard, NVIDIA undervolt, the 3D settings of the NVIDIA driver with a backup.
- **Cleanup.** Update cache, temporary files, error reports, program and shader caches, recycle bin. By a button, never while a game runs.
- **System.** Power plan, Windows settings with a way back, autostart.
- **Profiles, journal.** Toolbox settings to a file and back; the action journal; **Put everything back**, on the start page and in the tray **Undo everything**.

[What each tool does and writes](docs/REFERENCE.md#what-it-does).

## How it behaves

- **No driver and no injection.** Documented Windows calls only: thread and process priority, CPU Sets, affinity, I/O and memory priority, power throttling, NVAPI and the AMD driver interface. The game's memory is not touched.
- **The background is left alone.** Toolbox does not lower Windows or other programs.
- **Everything goes back** when the game closes, when you turn Game threads off and when you exit. After a crash the next start restores the saved values.
- **The window is drawn by the graphics card** and its background moves slowly. It stands still while a game runs, when another window is in front, on battery, with the animation effects of Windows off and with **Parameters > Moving background** off. In the tray nothing is drawn. The open window takes about 70 MB of memory.
- **Nothing leaves the PC.** Updates come only from a signed list (ECDSA P-256), each file is checked by SHA-256.

## Limits

- Average FPS does not go up. The work is on frame times: 1% low, 0.1% low, p99. On some PCs the difference is within the noise, on some it is negative. [How to check the effect](docs/REFERENCE.md#how-to-check-the-effect).
- Measured on one PC: Ryzen 7 7800X3D, RTX 5060, CS2. When the graphics card is the limit, CPU scheduling changes little.
- Games under a kernel anti-cheat are not opened by default; for VALORANT and Fortnite a registry value (IFEO) asks Windows to start them in the Above normal class. CS2 under FACEIT AC is found, but the anti-cheat refuses access to its threads, so the thread rules do not apply there. Compatibility with an anti-cheat is not promised: check the rules of your platform. [Details](docs/REFERENCE.md#honest-limits).
- The overclock on AMD cards and the NVIDIA tool on most cards were checked by tests, not on real hardware.

## Build

Cross-built on Linux: Rust 1.100.0 (`x86_64-pc-windows-gnullvm`) and llvm-mingw 20260922.

```
./build.sh          # tests, then out/DomainScheduler.exe, one static exe of about 7 MB
```

| Folder | Contents |
|---|---|
| `core/` | Rust: all the logic, tested against a fake Windows |
| `threadmap/` | Rust: the graph of a game's threads |
| `app/` | C++20, Dear ImGui, DirectX 11: the window |

GitHub builds the released exe and attests it: `gh attestation verify <file> -R 6kane1/DomainOS`. The C# version (1.16.x and older) is on the `csharp` branch of [DomainScheduler](https://github.com/6kane1/DomainScheduler/tree/csharp).

[Reference](docs/REFERENCE.md) · [History](docs/HISTORY.md) · [Where things are stored](docs/REFERENCE.md#where-things-are-stored) · [Update keys](docs/REFERENCE.md#update-keys-and-key-rotation)

## Team and license

**6kane1**, author and developer. **Zero Unflesh (zero_wake)**, co-owner of Domain OS and owner of AerialOS.

[Domain OS License](LICENSE), all rights reserved. You may read the code and use the official releases free of charge for personal, non-commercial purposes on your own PCs. Copies, changed versions and resale need written permission from the author. The name and the logo of Domain OS may not be used for other projects.

Windows is a trademark of Microsoft; this project ships no part of Windows.
