<p align="center">
  <img src="launcher/src/assets/logo.png" width="140" alt="Leila">
</p>

<h1 align="center">Leila</h1>

<p align="center">
  <b>The Leila launcher for VI. One click.</b><br>
  All the public port work merged with my own, in one launcher. By tshado.
</p>

<p align="center">
  <a href="https://github.com/Njax0x/Nexora-47/releases/latest"><img src="https://img.shields.io/badge/Download-leila.exe-111111?style=for-the-badge&logo=windows&logoColor=white" alt="Download leila.exe"></a>
  <a href="https://discord.gg/5TTPDJ26z"><img src="https://img.shields.io/badge/Discord-Join%20the%20Leila%20server-5865F2?style=for-the-badge&logo=discord&logoColor=white" alt="Join the Leila Discord"></a>
</p>

<p align="center">
  <b>Discord: <a href="https://discord.gg/5TTPDJ26z">discord.gg/5TTPDJ26z</a></b>
</p>

## How to use

1. Download `leila.exe` from [Releases](https://github.com/Njax0x/Nexora-47/releases/latest). Only get it there, and check its SHA-256 (see [Check your download](#check-your-download)).
2. Open it and pick your game folder.
3. Press Play.

That's all. The first start preloads the shaders. Everything else is set in the launcher: graphics, DLSS, FSR 3, ray tracing, fullscreen, mouse and keyboard. The mod menu is built in (F4).

Leila runs your own copy of the game on a Windows PC. You don't have to pick a fork, patch anything or build anything: point it at your game folder once and press Play.

Leila is my project: the launcher, the mod menu, the save decoding, the window branding and most of the engine patches here are my own work. It runs on an open-source engine, and I took the best fixes from the other open projects into it, so you get all of it in one place. Everything ships as one portable exe. It sets the game up, preloads shaders, fetches DLSS, writes your graphics settings and starts the game.

Leila does not include the game or any of its files. You need your own copy.

## Features

**Launcher**

- One portable exe, no installer. Point it once at your game folder.
- Shaders are translated before the first start, with progress shown, and again only when an update changes the shader translator. Pipelines your runs used while loading are built ahead too; the rest are built the first time the game meets them.
- Graphics settings are written into the game's `settings.xml` before every start (the game writes its defaults back when it closes).
- NVIDIA DLSS files are downloaded from NVIDIA's own Streamline release when they are needed.
- On Windows 10, Microsoft's Direct3D 12 runtime (Agility SDK) is fetched once, since Windows 10's own runtime refuses the game's translated shaders.
- A prerequisites check (Visual C++ runtime, drivers, memory, page file, free space, DLSS files) with one-click fixes where possible.
- A frame rate estimate from your own past runs, read from the engine's logs.
- Updates itself from this repository's GitHub releases, checking each download's size and SHA-256.

**In the game**

- **Mod menu** (F4). Player: heal and armour, wanted level, never wanted. Vehicles: the game's nine vehicle spawns. World: time of day, freeze time, weather by name, freeze weather. Teleport: save and return to a position, jump ahead. Info: position, time, weather, wanted level and frame rate. Every action is done by the game's own functions on the game's own thread. It can be switched off completely in Settings, Engine.
- **Saves as JSON.** Each story save the game loads or writes is also written as readable JSON to `saves-json` in the install folder.
- **Ray-traced lighting** (Settings, Light; off by default). The game's own ray tracing, for real light in rooms and shadows. Much slower and needs about 3 GB more memory, so it is for fast PCs with 32 GB of RAM. Turning it on or off needs no new shader preload.
- **Window and controls** (Settings, Display): fullscreen, mouse and keyboard, and the US English keyboard layout while the game is open. Keys are in `bindings.ini` in the install folder and can be changed in the game with F1, Key bindings.
- **F1 in the game**: save export and import (to share saves), key bindings, the frame rate line and the stats panel. Everything else is set in the launcher.
- Leila's name and icon on the game window.

## Requirements

- Windows 10 or 11, 64-bit
- A CPU with AVX2
- A Direct3D 12 graphics card with a recent driver. NVIDIA RTX cards get DLSS. AMD and Intel cards run without DLSS and have not been tested
- 16 GB of RAM at least (32 GB recommended), and a page file of 24 GB or more on 16 GB
- An SSD with room for the shader cache
- Your own copy of the game

## Performance

The game runs at 30 fps at most. One CPU thread feeds the graphics card every frame, so the processor sets the frame rate far more than the graphics settings do.

Measured in game with the engine's own frame counter:

| PC | Frame rate |
|---|---|
| Core i5-14400F, RTX 2060 SUPER 8 GB, 16 GB RAM | 8-15 fps |

## Building

Only needed if you build Leila yourself. Players just download `leila.exe`.

You need Windows, Git, [Rust](https://rustup.rs), [Node.js](https://nodejs.org) 20.19 or newer, and the Visual Studio Build Tools with "Desktop development with C++".

- **Rust** builds the engine and the launcher.
- **Visual Studio Build Tools** give Rust the Windows linker it needs.
- **Node.js** only builds the launcher's interface. The launcher is a [Tauri](https://tauri.app) app: its window is a small web page that Windows shows with WebView2, which comes with Windows 10 and 11. Node turns that page into plain HTML and JavaScript, which is packed into `leila.exe`. Node is not part of the exe.

```powershell
git clone https://github.com/tshadofr/Leila
cd Leila
powershell -ExecutionPolicy Bypass -File .\engine\build.ps1
cd launcher
npm ci
npm run release
```

`engine\build.ps1` clones the V engine at the commit in `engine\BASE`, applies the patches in `engine\patches` in order and builds the engine with its own pinned Rust toolchain. It also downloads AMD's FidelityFX frame generation DLLs, checked against fixed SHA-256 hashes. Both go into `launcher\src-tauri\resources\engine`, from where they are built into the launcher.

The exe ends up in `launcher\src-tauri\target\release\leila.exe`. For live reload while working on the interface, run `npm run app` in `launcher`.

The launcher can show cover art from `launcher\src\assets\local\cover.*` and `hero.*` if they are there. They are not part of the repository and release builds leave them out; without them it shows the Leila logo.

## How it works

1. **First start.** The engine is unpacked to the install folder (`%LOCALAPPDATA%\Leila` by default, changeable in the Library). DLSS files are fetched on NVIDIA RTX cards, and the Direct3D 12 runtime on Windows 10.
2. **Settings.** Your choices go into the game's `settings.xml` and into the engine's switches.
3. **Preload.** The game's shaders are translated and the pipelines from earlier runs are built. `engine\translator-key.ps1` fingerprints the translator's source when the engine is built, and the preload runs again only when that fingerprint changes.
4. **Play.** The game starts through the engine. The first start of a new engine version restarts once after it loads.

Launcher settings are in `%APPDATA%\Leila\config.json`. Logs are in the install folder under `logs`.

## Releases

```powershell
.\scripts\release.ps1 -Version 1.0.1 -Notes "What changed"
```

It sets the version, builds the engine and the launcher, commits, tags, pushes and creates a GitHub release with `leila.exe`, then checks that the size and SHA-256 GitHub reports match the built exe. Launchers on an older version offer the update the next time they open.

## What Leila changes in the engine

On top of the engine, Leila adds:

- **Speed:** lighter CPU work every frame (the part that holds the frame rate back most), and a shader preload that only builds what your runs use.
- **Picture:** no black cutscenes, no dark patches on open water, no white grain on shiny floors, no green or black textures on 8 GB cards, and lit rooms in mirrors.
- **Its own features:** the mod menu, story saves as JSON, mouse and keyboard from the launcher, and Leila's name and icon on the game window.
- **Stability:** slow loads no longer end the game, and memory is given back to Windows when the PC runs short.

Every change is a readable patch in [`engine/patches`](engine/patches), applied in order on top of the engine commit in `engine/BASE`. Each patch's message says what it does and why.

## Credits

Leila is made by tshado. It stands on these open projects:

- Engine: the V engine.
- Downloaded at run time, not part of this repository: NVIDIA DLSS (Streamline), AMD FidelityFX, Microsoft's Direct3D 12 Agility SDK, each under its own licence.

## Check your download

Each release's notes give the SHA-256 of its `leila.exe`, and GitHub shows the same digest beside the file. In PowerShell, in the folder you downloaded it to:

```powershell
Get-FileHash .\leila.exe -Algorithm SHA256
```

If the hash is not the one in the release notes, do not run the file. Leila is only released here; a `leila.exe` from anywhere else is not mine.

## Community and bugs

- Discord: **https://discord.gg/5TTPDJ26z**
- Bugs: open an issue on this repository's [Issues](https://github.com/tshadofr/Leila/issues) page with what happened, your PC (CPU, GPU, RAM, Windows version), your Leila version and the newest log from the `logs` folder in the install folder (Settings, Engine, Open logs).

## Experimental Foxhound engine build

An optional Windows build can compile the Victory engine from the pinned Foxhound source revision and embed it in a portable launcher. It is kept separate from the existing engine path because Nexora's older title-specific patches have not been rebased onto Foxhound, and Foxhound requires an external title profile for some title-specific features.

See [the integration notes](docs/FOXHOUND_INTEGRATION.md) and run the **Foxhound engine bundle** workflow for the experimental artifact. Do not treat it as a verified performance upgrade until it has been tested in-game.

## License

GNU General Public License v3.0, the same as the engine. See `LICENSE`.

## Disclaimer

Leila does not provide the game or any of its files. Leila is not affiliated with, endorsed by or connected to the game's developer or publisher. All trademarks belong to their owners.
