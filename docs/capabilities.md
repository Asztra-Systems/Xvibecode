# Capabilities and limitations

An early version runs on Windows 11 x64. The [functionality guide](functionality.md) describes how to use it.

| Area | Available today | Verification |
| --- | --- | --- |
| Several folders in one window, with trust for each | Yes | Automated tests and the real window |
| Text editing, find in file and saving | Yes | Automated tests and the real window |
| Six accents, each in light and dark | Yes | Automated tests and the real window |
| Icons by the type of a file, in the explorer and on tabs | Yes | Automated tests and the real window |
| The mark in the title bar, the taskbar and the program file | Yes | The real window and Windows Explorer |
| Browsing folders with the mouse or keyboard | Yes | Automated tests and the real window |
| A title bar of its own, with the folders, the theme and the usual window controls | Yes | The real window |
| Several terminals, below the file or among the tabs, with PowerShell, Windows PowerShell, Command Prompt or Git Bash | Yes | Automated tests and the real window |
| Command-line agents in a terminal | Claude Code | The real window, up to its prompt |
| Creating, renaming, moving and searching files, drag-and-drop | Planned | |
| Splitting the work area, moving tabs by dragging | Planned | |
| Git and GitHub | Planned | |

## What was checked

Everything in this part was checked on Windows 11 Home (build 26300) with the release build, 100 % display scaling and a US keyboard, by sending mouse and keyboard input to the window. Apart from Xvibecode's own, all folders were made for the test.

### Colors, icons and the mark

Checked on December 28, 2026.

- All twelve combinations with two shells running, one of them moved to a tab and back. Process IDs, folders and variables stayed the same. The editor and a scrolled terminal looked the same afterwards but for the blinking cursor. Typing replaced the text that had been selected before, and undo went back to the start. Half a command in a shell was still there and could be finished.
- The accent menu with the mouse and the arrow keys, **Esc**, and in a window of 480 × 320.
- The accent and the theme after a restart, with a damaged setting, with one from before there were accents, and on a new installation. The first press of the button for light and dark keeps Electric Violet.
- In Slate Blue, the editor, a terminal and the window buttons matched the previous version pixel for pixel.
- An automated test measures the contrast of text, buttons, focus, selection and warnings in every combination.
- All 247 icons were drawn on light and dark and looked at. Names such as `Cargo.toml`, `config.toml`, `view.test.ts`, `Dockerfile`, `LICENSE-MIT`, `Mixed.RS` and one of an unknown type were looked at in the explorer and on tabs, with two folders that have files of the same names.
- The mark moves the window and maximizes it like the rest of the title bar. A copy of the program at a new path showed its icon in the taskbar and in Windows Explorer. For **Alt+Tab**, the window has the icon that Windows asks for, but the list itself was not photographed.

### Terminals

Checked on December 28, 2026 with PowerShell 7, unless it says otherwise.

- Two folders with a shell each, with its own working directory and variable. A command that counted without end went on below the file, among the tabs, hidden, in a smaller window and in the other theme. Its process ID, folder and variable stayed the same, and the other shell took commands meanwhile.
- **Ctrl+C** ended a running command and the shell went on. Fast typing arrived letter by letter. **Tab**, **Up**, **Home**, **Ctrl+Right**, **Delete** and **Backspace** did what they do in PowerShell.
- A restricted folder started nothing, whether from its menu, from the button, or by typing on into the question and pressing **Enter**. After trust was taken back, the shells that ran could stay or be ended, and no other one started.
- Closing a terminal ended its shell, its console and a program in it. Closing or killing Xvibecode left no process behind. After 20 more terminals were opened, moved and closed, handles, threads and memory were where they had been.
- Text with Japanese, Greek, accents and emoji was pasted, shown and copied. Pasting several lines into PowerShell asked first.
- Colors, tables, block characters and wide characters in both themes. `less` and Vim in Git Bash used the whole pane, the wheel and the mouse, followed a change of size and gave the shell back.
- Claude Code 2.1.358 up to its prompt: typing, a new line with **Shift+Enter**, a paste of several lines, its menus, a change of size and of the theme, a move from the tabs to the bottom, and back to the shell.
- Xvibecode's own tests ran in one of its terminals, while two other folders had a program running.

### Files and the window

Checked on December 27, 2026, and again on December 28 with the terminals built in, by comparing the files on disk byte for byte.

- Two folders named `app`, each with its own `src/main.rs`. Both were edited, the theme was switched, one edit was undone, and saving one left the other alone.
- Trusting one folder kept the other restricted. Removing and adding a folder kept its decision, and a revoked decision stayed revoked after a restart.
- A folder that was open already, a folder inside an open one, a missing folder and a cancelled picker all left the window usable.
- Windows line endings, a byte order mark, and a name with spaces, accents and Japanese survived editing and saving.
- A read-only file was left alone, and could be saved once that was allowed. Text typed right behind a save stayed unsaved until the next one.
- A file was changed by another program while it had unsaved edits. Two attempts to save left the other version on disk, and the edits were saved to another file.
- Closing a file, a folder and the window with unsaved changes. Cancelling kept everything, and saving wrote both files.
- The window was moved, resized at its edges, minimized, maximized, restored and snapped, with the mouse and with **Windows+Left**. A press on the title bar or the bottom line left the keyboard in the file.
- Open Folder and Save a Copy stayed in front when the main window was clicked, and it took the keyboard back afterwards.
- Long names, several tabs and a window of 500 × 360, in dark and light. The tab in front stayed in view.

The automated tests repeat most of this without a window. They also cover a file that changes during a save, two saves at once, another file with the name a save would use for its draft, a file that disappears, a damaged trust record, and permissions, which stay with a file when it is saved. Those about terminals start real shells. They also cover a folder that is gone, a flood of output, titles and answers that a program asks for, and keys that were pressed in another part of the window.

## Performance

Release build on a laptop with an Intel Core i7-13620H, 16 GB of memory and an NVIDIA RTX 4050. Three rounds of five launches with two folders, each after one that did not count. The median is that of the middle round, the worst is that of all.

| Measured | Median | Worst |
| --- | --- | --- |
| Start of the process to the window | 452 ms | 466 ms |
| Start of the process to both folders shown | 671 ms | 715 ms |
| Start of the process to the first key answered | 705 ms | 750 ms |
| The same with 5,000 files in one folder | 675 ms | 698 ms |
| Opening a folder of 5,000 files in the window | 22 ms | 24 ms |

A closed folder with 20,000 files below it caused no additional reads. No other process was started. Idle for 30 seconds, Xvibecode used less than 0.1 seconds of processor time. Its working set was about 316 MB. With the terminals built in, and again with the accents and icons, all of this was the same within a few percent.

Scrolling 400 steps through 5,000 files of 46 types, the window answered within 2 ms at worst, about as before each type had its icon. The program file has 26.3 MB. The icons, the pictures of the mark and the rest of this version added 0.9 MB of that.

With terminals, over 20 seconds each and with one file open. The shells and what runs in them are counted apart.

| Terminals | Xvibecode, working set | Xvibecode, processor time | Shells and programs |
| --- | --- | --- | --- |
| None | 330 MB | 0.05 s | None |
| One idle | 331 MB | 0.08 s | 114 MB, 0.06 s |
| Four idle | 337 MB | 0.17 s | 457 MB, 0.24 s |
| Four that write without pause, one in view | 394 MB | 18.7 s, about one core | 503 MB, 67 s |
| The same four, none in view | 394 MB | 15.9 s | 504 MB, 67 s |

The increase stays, as it is the history of the four terminals. A full one takes about 16 MB. A letter typed in the file showed after 7 ms (median) and 15 ms (worst) without a terminal, and after 14 and 28 ms beside one that wrote without pause.

## Limitations

**Files**

- Only UTF-8 text up to 16 MB opens. Other encodings, binary files and files with old Mac line endings are declined.
- Another program's change to a file or folder appears when you save, return to the window, switch tabs or press F5, not while you watch. Between the last look at the file and its replacement a change could be missed. That takes a moment.
- Reloading a version with different line endings starts a new undo history.
- A file with several hard links is separated from the others when it is saved. While it is being saved, its new text is in a second file with the permissions of the folder.
- If the computer stops during a save, a file with a name like `.name.1234-0.saving` can stay behind. The original is intact, and later saves leave that file alone.

**Editing**

- There are no syntax colors, line wrapping, replace or go to line.
- Find ignores the case of the letters A to Z only.
- Text that a macro or dictation tool sends as Unicode key events does not arrive, in a file or a terminal. Paste works.

**Terminals**

- They end with the window and are not brought back.
- There is one place for them below the file and one among the tabs. They cannot be beside a file yet, and tabs keep their order.
- When the output of a command ends exactly in the last column, PowerShell's next prompt is drawn one row too low. The console of Windows places it there.
- There is no search in the output. Links cannot be clicked, pictures are not shown and the bell is silent.
- A program cannot reach the clipboard on its own.
- **Shift+Enter** starts a new line in PowerShell and in programs that behave as Claude Code does. Others may take it for **Enter**.
- A program that was started outside of the terminal, for example with `Start-Process`, goes on when the terminal is closed.

**Window**

- The open folders, tabs and window size are not remembered.
- Pointing at the maximize button does not offer the Windows 11 snap layouts, and a right click on the title bar opens no menu. Dragging to the top and **Windows+Left** do work.
- The explorer is resized with the mouse only.
- **Tab** visits the buttons from top to bottom, so the buttons that close tabs come before the names of the tabs. In a file, **Tab** and **Shift+Tab** both insert a tab.
- Icons go by the name only, and cannot be changed. For an ending that several programs use, one was chosen. Folders have the same icon.
- In the light theme, the edges of some file icons are a little darker than they were drawn.

**Untested**: Codex and other command-line agents, which were not installed, input methods for Chinese, Japanese and Korean, other keyboard layouts, display scaling above 100 %, several monitors, screen readers, network drives, other versions of Windows, macOS and Linux.
