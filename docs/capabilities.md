# Capabilities and limitations

An early version runs on Windows 11 x64. The [functionality guide](functionality.md) describes how to use it.

| Area | Available today | Verification |
| --- | --- | --- |
| Several folders in one window, with trust for each | Yes | Automated tests and the real window |
| Text editing, find in file, saving and light and dark themes | Yes | Automated tests and the real window |
| Browsing folders with the mouse or keyboard | Yes | Automated tests and the real window |
| A title bar of its own, with the folders, the theme and the usual window controls | Yes | The real window |
| Creating, renaming, moving and searching files, drag-and-drop | Planned | |
| Movable tabs and interactive terminals | Planned | |
| Git and GitHub | Planned | |

## What was checked

Checked on December 27, 2026 with the release build on Windows 11 Home (build 26300), 100 % display scaling and a US keyboard, by sending mouse and keyboard input to the window and comparing the files on disk byte for byte. All folders were made for the test.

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

The automated tests repeat most of this without a window. They also cover a file that changes during a save, two saves at once, another file with the name a save would use for its draft, a file that disappears, a damaged trust record, and permissions, which stay with a file when it is saved.

## Performance

Release build on a laptop with an Intel Core i7-13620H, 16 GB of memory and an NVIDIA RTX 4050. Three rounds of five launches with two folders, each after one that did not count. The median is that of the middle round, the worst is that of all.

| Measured | Median | Worst |
| --- | --- | --- |
| Start of the process to the window | 452 ms | 466 ms |
| Start of the process to both folders shown | 671 ms | 715 ms |
| Start of the process to the first key answered | 705 ms | 750 ms |
| The same with 5,000 files in one folder | 675 ms | 698 ms |
| Opening a folder of 5,000 files in the window | 22 ms | 24 ms |

A closed folder with 20,000 files below it caused no additional reads. No other process was started. Idle for 30 seconds, Xvibecode used less than 0.1 seconds of processor time. Its working set was about 316 MB.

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
- Text that a macro or dictation tool sends as Unicode key events does not arrive in the editor. Paste works.

**Window**

- The open folders, tabs and window size are not remembered.
- Pointing at the maximize button does not offer the Windows 11 snap layouts, and a right click on the title bar opens no menu. Dragging to the top and **Windows+Left** do work.
- The explorer is resized with the mouse only.
- **Tab** visits the buttons from top to bottom, so the buttons that close tabs come before the names of the tabs. In a file, **Tab** and **Shift+Tab** both insert a tab.
- All files have the same icon.

**Untested**: input methods for Chinese, Japanese and Korean, other keyboard layouts, display scaling above 100 %, several monitors, screen readers, network drives, other versions of Windows, macOS and Linux.
