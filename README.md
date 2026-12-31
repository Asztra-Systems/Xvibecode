# Xvibecode

Xvibecode is a desktop code editor built in Rust with [Floem](https://github.com/lapce/floem). Open several projects in one window, arrange files and terminals side by side, and review Git changes for each repository.

![Xvibecode with two project folders, a Rust file and a docked terminal](docs/images/xvibecode.png)

## Install on Windows

There is no setup program to download yet. You can [make one](packaging/windows/README.md) for Windows 11 x64, or build and run Xvibecode as below. After setup, open **Xvibecode** from the Start menu and choose **Open folder** to start a project. Install [Git for Windows](https://git-scm.com/downloads/win) if you want to use Source Control.

## Build and run

Install [Git](https://git-scm.com/downloads/win), [Rust with rustup](https://rustup.rs/) and [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) with **Desktop development with C++** and a Windows SDK. The repository pins the Rust toolchain. The first build needs the internet: Cargo fetches the libraries, among them [XVC Core](https://github.com/Asztra-Systems/XVC-Core), which starts the window, arranges the tabs and saves files, at the commit that `Cargo.toml` names.

```powershell
git clone https://github.com/Asztra-Systems/Xvibecode.git
Set-Location Xvibecode
cargo build --release --locked
.\target\release\xvibecode.exe
```

To open several folders at launch, pass their paths as arguments.

```powershell
.\target\release\xvibecode.exe "C:\dev\frontend" "C:\dev\backend"
```

[How to use it](docs/functionality.md) · [What was checked, and what is missing](docs/capabilities.md)

## License

Copyright 2026 Danny Phung. An Asztra Systems project.

Xvibecode is under the [Apache License 2.0](LICENSE). Pass its [notice](NOTICE) and the [third-party notices](THIRD-PARTY-NOTICES.md) on with it.
