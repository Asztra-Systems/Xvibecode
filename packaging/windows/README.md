# The setup program for Windows

`build.ps1` builds the release for x64, gathers the licenses of everything in it, and packs both into `target\installer\Xvibecode-<version>-windows-x64-setup.exe`. The version is the one in `Cargo.toml`. At the end it prints sizes and SHA-256 hashes.

It needs what an ordinary build needs, and [NSIS 3](https://nsis.sourceforge.io). The license of the font comes from the folder where Cargo keeps XVC Core.

```powershell
.\packaging\windows\build.ps1
.\packaging\windows\build.ps1 -Makensis 'C:\path\to\makensis.exe'
```

If PowerShell does not run scripts, begin with `powershell -ExecutionPolicy Bypass -File`.

## What it does on a computer

- It installs for the current user, without administrator rights, in `%LOCALAPPDATA%\Programs\Xvibecode`. There is one shortcut in the Start menu and one entry under **Installed apps**.
- A newer version replaces an older one in the same place.
- Preferences, workspaces, which folders are trusted, and unsaved text that was kept in case Xvibecode ends without asking (the folders `unsaved` and `recovery`) are in `%LOCALAPPDATA%\Xvibecode`. Neither setup nor removal touches any of it.
- If Xvibecode is open, both ask the user to close it and wait. They never end it.
- `/S` runs either of them without a window. Nothing is done then while Xvibecode is open, and setup ends with exit code 2.

## Before you pass one on

- Sign `xvibecode.exe` and the setup program if you have a certificate. Nothing here does that, and Windows warns about a download that is not signed.
- Install it on a Windows without Rust and Visual Studio, for example in Windows Sandbox. Open it from the Start menu, open a folder, save a file and run a terminal.
- Install it over the version before, and remove it.
- After a change of dependencies, look through `target\installer\parts\Rust-crates.txt` for a license that is new, and through a new crate for texts about code or tables of others in it.

## What stops it

- A crate that comes without a text of its license and is not in the list at the top of `build.ps1`. `LICENSE-taffy.txt` and `LICENSE-accesskit-Chromium.txt` are here because of that.
- Anything in the program or the texts that names the computer it was made on. `scan.ps1` looks for folders, names, mail addresses, links to sessions, private notes and keys, and can be used alone: `.\packaging\windows\scan.ps1 -Path FILE_OR_FOLDER`. The addresses of authors in the licenses are listed and stay. It does not see what is compressed, so it runs before setup is packed.
