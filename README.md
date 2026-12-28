# Xvibecode

A lightweight desktop code editor for working in several folders with several terminals open. The first target is Windows 11, using Rust and [Floem](https://github.com/lapce/floem).

**Project status** — Design stage. There is no executable or buildable application yet.

## The workflow

Open a frontend and a backend in one window. Run the dev server below the code, keep an interactive CLI beside it and move either terminal into a full-size tab without restarting the process. When you review a change, see which repository and branch it belongs to before you commit.

The goal is a fast file explorer, a text editor and ordinary local terminals. Bring the shell and command-line tools you already use. Xvibecode will leave accounts, credentials and AI sessions to those tools.

## Documentation

- [Functionality](docs/functionality.md) describes the intended workflow.
- [Capabilities and limitations](docs/capabilities.md) records what has been implemented and verified.

## License

[Apache License 2.0](LICENSE)
