# Capabilities and limitations

An early version runs on Windows 11 x64. The [functionality guide](functionality.md) describes how to use it.

| Area | Available today | Verification |
| --- | --- | --- |
| Several folders in one window, with trust for each | Yes | Automated tests and the real window |
| Text editing, find in file, saving and light and dark themes | Yes | Automated tests and the real window |
| Browsing folders with the mouse or keyboard | Yes | Automated tests and the real window |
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

The automated tests repeat most of this without a window. They also cover a file that changes during a save, a file that disappears, a damaged trust record, and permissions, which stay with a file when it is saved.

## Performance

Release build on a laptop with an Intel Core i7-13620H, 16 GB of memory and an NVIDIA RTX 4050. Five launches after one that did not count, opening two folders.

| Measured | Median | Worst |
| --- | --- | --- |
| Start of the process to the window | 431 ms | 443 ms |
| Start of the process to both folders shown | 650 ms | 663 ms |
| Start of the process to the first key answered | 685 ms | 698 ms |
| The same with 5,000 files in one folder | 678 ms | 690 ms |
| Opening a folder of 5,000 files in the window | 19 ms | 22 ms |

A closed folder with 20,000 files below it caused no additional reads. No other process was started. Idle for 30 seconds, Xvibecode used less than 0.1 seconds of processor time and about 310 MB of memory.

## Limitations

**Files**

- Only UTF-8 text up to 16 MB opens. Other encodings, binary files and files with old Mac line endings are declined.
- Another program's change to a file or folder appears when you save, return to the window, switch tabs or press F5, not while you watch. Between the last look at the file and its replacement a change could be missed. That takes a moment.
- Reloading a version with different line endings starts a new undo history.
- A file with several hard links is separated from the others when it is saved. While it is being saved, its new text is in a second file with the permissions of the folder.
- If the computer stops during a save, a file named `.name.number.saving` can stay behind. The original is intact.

**Editing**

- There are no syntax colors, line wrapping, replace or go to line.
- Find ignores the case of the letters A to Z only.
- Text that a macro or dictation tool sends as Unicode key events does not arrive in the editor. Paste works.

**Window**

- The open folders, tabs and window size are not remembered.
- The folder and save dialogs are separate windows. A click on the main window can cover them.

**Untested**: input methods for Chinese, Japanese and Korean, other keyboard layouts, display scaling above 100 %, several monitors, screen readers, network drives, other versions of Windows, macOS and Linux.
