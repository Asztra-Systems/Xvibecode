# Xvibecode

A lightweight desktop code editor for working in several folders with several terminals open. The first target is Windows 11, using Rust and [Floem](https://github.com/lapce/floem).

**Project status**: early. You can open several folders, browse them, edit and save text files, and run terminals in them. Create, rename, move and recycle files, or drag them between the folders and from File Explorer. What a tool in a terminal changes shows up at once. **Ctrl+P** goes to a file and **Ctrl+Shift+F** searches all folders. Drag any tab, of a file or a terminal, to put it beside, above or below another one. Look at what has changed in each repository, stage it, commit it, pull and push. The last workspace can be reopened. Six accents come in light and dark.

## Build and run

You need [Rust](https://rustup.rs) and, on Windows, the C++ build tools from Visual Studio with a Windows SDK, which also puts the icon into the program. The right Rust version is chosen by `rust-toolchain.toml`. The first build takes a few minutes.

```sh
cargo run --release -- path/to/frontend path/to/backend
```

Every argument is a folder to open. Without one, choose **Open folder** in the window. The program is `target/release/xvibecode.exe`.

Press **Ctrl+`** for a terminal at the bottom, and drag its tab wherever you want it. It uses PowerShell, Windows PowerShell, Command Prompt or Git Bash, whichever is installed, and starts only in a folder that you trust.

Source Control uses the [Git](https://git-scm.com) that is installed, with its settings and sign-in. Without it, everything else works.

Before you send a change:

```sh
cargo fmt --check
cargo check --locked --all-targets
cargo test --locked
```

The tests need Git. They make repositories in a temporary folder and use none of your settings.

## Where it is going

Open a frontend and a backend in one window. Run the dev server below the code and put an interactive CLI beside it, or into a full-size tab, without restarting it. Find and manage files across the folders. When you review a change, see which repository and branch it belongs to before you commit. All of that works today. Next comes using it every day, and fixing what gets in the way.

The goal is a fast file explorer, a text editor and ordinary local terminals. Bring the shell and command-line tools you already use. Xvibecode will leave accounts, credentials and AI sessions to those tools.

## Documentation

- [Functionality](docs/functionality.md) describes how it works.
- [Capabilities and limitations](docs/capabilities.md) records what has been verified, and what has not.

## License

[Apache License 2.0](LICENSE)

The program contains the eXposition Sans typeface, which derives from [IBM Plex Sans](https://github.com/IBM/plex), under the [SIL Open Font License 1.1](assets/fonts/LICENSE-eXposition-Sans.txt) and icons from [Lucide](https://lucide.dev) under the [ISC License](assets/icons/LICENSE-Lucide.txt). The icons of files come from [Seti UI](https://github.com/jesseweed/seti-ui) by way of [Visual Studio Code](https://github.com/microsoft/vscode), and from [Material Icon Theme](https://github.com/material-extensions/vscode-material-icon-theme), all under the MIT License. [Their sources and changes](src/file_icons/SOURCES.md) are listed beside the notices for [Seti UI](src/file_icons/NOTICE-Seti.txt), [Visual Studio Code](src/file_icons/LICENSE-VSCode.txt) and [Material Icon Theme](src/file_icons/LICENSE-Material.txt). Pass these notices on with the program. Names and marks belong to their owners. Its terminals are built on [alacritty_terminal](https://github.com/alacritty/alacritty) under the Apache License 2.0 and [portable-pty](https://github.com/wezterm/wezterm) under the MIT License.
