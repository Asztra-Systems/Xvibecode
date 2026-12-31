# Capabilities and limitations

An early version runs on Windows 11 x64. The [functionality guide](functionality.md) describes how to use it.

| Area | Available today | Verification |
| --- | --- | --- |
| Several folders in one window, with trust for each | Yes | Automated tests and the real window |
| Text editing, find in file and saving | Yes | Automated tests and the real window |
| Unsaved text that comes back after Xvibecode ended without asking | Yes | Automated tests, and the real window with a process that was ended and the messages Windows sends at the end of a session. No real sign-out or shutdown |
| Six accents, each in light and dark | Yes | Automated tests and the real window |
| Icons by the type of a file, in the explorer and on tabs | Yes | Automated tests and the real window |
| The mark in the title bar, the taskbar and the program file | Yes | The real window and Windows Explorer |
| Browsing folders with the mouse or keyboard | Yes | Automated tests and the real window |
| A title bar of its own, with the folders, the theme and the usual window controls | Yes | The real window |
| Files and terminals side by side, above each other and in tabs, arranged by dragging or with a menu | Yes | Automated tests and the real window |
| Reopening the last workspace, without starting a shell | Yes | Automated tests and the real window |
| Several terminals anywhere in the work area, with PowerShell, Windows PowerShell, Command Prompt or Git Bash | Yes | Automated tests and the real window |
| Command-line agents in a terminal | Claude Code | The real window, up to its prompt |
| Creating, renaming, copying, moving and recycling files and folders | Yes | Automated tests and the real window |
| Dragging files within the explorer, to the work area and from File Explorer | Yes | Automated tests, the real window and real drags out of File Explorer |
| Following what other programs change while you watch | Yes | Automated tests and the real window |
| Going to a file by its name, and searching the text of all folders | Yes | Automated tests and the real window |
| Changes, diffs, staging and commits for each of several repositories | Yes | Automated tests and the real window, with Git 2.53 |
| Fetch, pull with fast-forward only, and push | Yes | Automated tests and the real window, with remotes that are folders on this computer |
| Opening the repository, its pull requests and a comparison on GitHub | Yes | Automated tests of the addresses, and the menu in the real window. No page was opened |
| A setup program for one user, without administrator rights | Yes | Installed, upgraded and removed on one computer. It is not signed |

## What was checked

Everything in this part was checked on Windows 11 Home (build 26300) with the release build, 100 % display scaling and a US keyboard, by sending mouse and keyboard input to the window. Apart from Xvibecode's own, all folders were made for the test. The dates say when something was checked first. The checks were repeated on December 29, 2026 with the version of that day, except for the look of each single icon and the taskbar.

### Git

Checked on December 28, 2026 with repositories made for it, a test identity, and bare repositories in a folder as their remotes. No real project, account or server was used. The bytes in the commits, the index and the files were compared.

- Two repositories with a file of the same name and changes in both. A commit in one left the last commit, the index and every file of the other as they were.
- A file was staged, changed again and committed. The commit had the staged bytes, and the later change was still there. The same with a third version in the editor that was not saved.
- Additions, deletions and a renamed file, where both names were staged and taken back together. The first commit of a new repository, messages of several lines, and a commit without a branch.
- Names with spaces, brackets, letters from other languages and a hyphen in front. `[x]` in a name staged that file alone, and a file named `--all` was only a file.
- Fetch, pull and push, a new branch that asked where to go, a push that the remote rejected, and two sides with commits of their own. Nothing was merged, reset, stashed or forced. A list of every Git command that was started had none that does.
- A terminal in the window staged, committed, renamed and changed the branch while Xvibecode was in front. A commit then waited until the new list had been looked at.
- A locked repository, a hook that said no, a missing name, a remote that was gone, a conflict, a binary file and one that is too large.
- In a restricted folder no Git process started, also not after a change, **F5** or opening Source Control. Trusting one folder started it in that one only.
- A folder was removed while Git was at work in it with a filter that takes seconds. All of its processes were gone 0.02 seconds later, and the folder could be renamed.
- A commit and a push went through while three terminals wrote without pause and two files had unsaved text, which stayed as it was.
- A remote with a password in its address showed the address without it.
- All twelve looks, long names and a window of 620 × 480.

### Files, search and changes from outside

Checked on December 28, 2026 with three small repositories, and with 25,000 files for the search. The files on disk were compared before and after.

- A folder was renamed around an open file with unsaved text. The text, its undo history and the tab stayed, saving wrote to the new place, and the old path did not come back.
- Another case of the same letters, a name that starts with a dot, and another ending, with the icon that belongs to it. Names that Windows does not accept were explained.
- A move within a folder, a copy with **Ctrl**, a copy between two folders with a name that was taken, and drags that were cancelled. **Delete** asked, and the file was in the Recycle Bin afterwards.
- Real drags out of File Explorer: two files onto a row, a folder with what is in it, a taken name, a folder onto the empty work area, a file that belongs to no open folder, and **Esc**. What was dragged stayed as it was.
- Copying and cutting files here and pasting them in File Explorer, and the other way around.
- A file in use by another program was neither renamed, deleted nor copied, and each time a line said why. The other three files of its folder were copied. A read-only file was renamed and stayed read-only. A folder could not be dropped into itself.
- A shell in the window renamed an open file and the folder around it, and the tab went along. It changed files with and without unsaved text. Unsaved text was kept, and saving over the other version was refused.
- Two shells wrote without pause while files were copied, and stayed the same processes.
- Dragging from a restricted to a trusted folder asked first. **Cancel** changed nothing.
- A folder was removed right after a search in it had been cut short. No work went on. The automated tests remove one while the search runs.
- A workspace was reopened after a folder had been renamed and another one deleted. What was gone was named, and nothing was made again.
- Files dropped on an edge of a group opened beside it. A folder opened under the pointer, and the explorer scrolled at its edge.

The automated tests repeat most of this without a window. They also cover junctions, what the Recycle Bin has no room for or does not take, another drive, a copy that is stopped, results of an older search that arrive late, and thousands of changes at once.

### Arranging the window

Checked on December 28, 2026 with three small repositories and PowerShell 7.

- Two files side by side with a terminal below. A file beside a terminal. Two files with a terminal below each. Three terminals beside a file. One terminal over all of the work area, and back to several groups. Splits within splits, and all of it merged into one group again.
- Three shells kept their process ID, folder and variable through all of this. One of them counted without end, and went on through every move, twelve quick moves in a row, both kinds of dividers, a hidden bottom and a change of theme. No process was added and none was left after closing.
- A file with unsaved text kept its cursor, selection, scroll position and undo history. A terminal kept what was selected and which lines were in view while its width changed. `less` drew itself again in every size.
- **Esc**, a drop on the explorer and one on the title bar changed nothing. A shaky click on a tab moved nothing, and the button that closes a tab cannot be dragged.
- Every move with the keyboard alone, long names, and windows of 820 × 620 and 620 × 480.
- Claude Code 2.1.358 at its prompt went to every side of a file, among the tabs and to the bottom, was hidden, and was made narrow and wide. It stayed the same process, drew itself anew each time and kept the text that was typed and not sent.
- A workspace of three folders, four files and two terminals came back as it was, in a new process. Nothing was started then or in the two seconds after. The record had no command, output or variable in it. A file and a folder that were gone were named and left out. A damaged record is not offered.
- All twelve looks with four groups.

The automated tests repeat most of this without a window. They also check that a move makes no new view, that only the terminal in use hears the keyboard, that a question keeps the keyboard when another tab comes to the front, and that 5,000 random changes always leave a layout that works.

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

Checked on December 29, 2026:

- **Tab** and **Shift+Tab** in files with tabs, two spaces and four, on one line and on several, and back with undo. The bytes on disk were compared.
- With several selections, selections that end in an accented letter, and mixed line endings, **Tab** and **Shift+Tab** change the indentation and nothing else.
- Other programs asked for the picture of the window in each way that Windows has, as for sharing it in a call. They got it, and the window stayed as it was. The same after other sizes, minimizing, maximizing, snapping, another window in front and twenty changes of the theme in a row.
- With a program made for the test: a driver that says no, fails or does not answer, a picture that the driver does not show, and the message of Windows about a display with 125 % scaling. These are simulations, not other hardware.

The automated tests repeat most of this without a window. They also cover a file that changes during a save, two saves at once, another file with the name a save would use for its draft, a file that disappears, a damaged trust record, and permissions, which stay with a file when it is saved. Those about terminals start real shells. They also cover a folder that is gone, a flood of output, titles and answers that a program asks for, and keys that were pressed in another part of the window.

### Unsaved text

Checked on December 31, 2026 with folders and preferences made for it. The files that were kept were opened with a second program that knows only their format, and compared byte for byte.

- The process was ended 0.3 and 1.5 seconds after an edit. The file was as before, and what came back was the first edit or both, never anything else.
- Text that the version before had kept unencrypted was encrypted at the first start and came back whole. Nothing readable was left. That version, started again, left the encrypted text alone.
- The messages that Windows sends at the end of a session: once taken back, once carried out. The last letter was kept.
- Two folders with a file of the same name, a file with a byte order mark, Windows line endings, accents and no line break at its end.
- Another program changed the file after the end. Its version stayed on disk, the text that came back was beside it as unsaved, and saving over the other version was refused. The restricted folder stayed so, and nothing was started for it.
- Undo back to the version on disk and **Discard** removed what was kept. Redo kept it again.
- A file of 15 MB, with letters typed at its beginning and its end in turn until the process was ended. 50 of 53 came back in the right order, and all else as it was. The last three were typed in the last moments.
- Keeping text was turned off and stayed off at the next start, was made to fail and tried again with **Retry**, and one of the two copies was damaged, where the other one was offered with a line about it.

The automated tests also stop a write at each of its steps, let Windows refuse to encrypt or to open, fill the disk, and exchange, shorten and change the files.

### Setup

Checked on December 29, 2026 with setup programs made by `packaging/windows/build.ps1`.

- The first installation did not ask for an administrator. It put the program, its notices, one shortcut and one entry under **Installed apps** in place and started nothing. The program was the one that had been packed, byte for byte.
- From the Start menu, a folder was opened, a file saved and a terminal started in a trusted folder.
- An older version was replaced, and the same version installed once more. There was still one shortcut and one entry, and preferences and files were as before. As nothing has been released yet, the version of December 28 was packed as the older one.
- While Xvibecode was open with unsaved text, setup and removal asked to close it and changed nothing. Without a window, they gave up with an error code.
- Removal took away what setup had put there. A file that was not from it, the preferences and the projects stayed.
- Without Git, Source Control says that it is missing, and the rest works.
- A folder with other things in it was left alone. Of two copies in different folders, one was removed and the other stayed complete.
- The installed program is built from the same source with the same settings as with `cargo build`, except that the folder names Rust writes into it are shortened. It is 26,112 bytes smaller. In single runs, both used 117 MB of working set and 53 MB of private memory with one folder.

## Performance

Measured on December 29, 2026 with the release build on a laptop with an Intel Core i7-13620H and 16 GB of memory. Its Intel UHD graphics drive the display of 1920 × 1080 at 144 Hz, and there is an NVIDIA RTX 4050 as well. **Before** is the version of December 28, which went through the same steps in turns with this one. Times are medians, with the worst in brackets. A megabyte has 1,048,576 bytes here.

### Start and rest

With two folders for the start, seven times each, and two trusted repositories for the rest, five times each and 30 seconds after the start.

| Measured | Before | Now |
| --- | --- | --- |
| Start of the process to the window | 453 ms (490) | 132 ms (137) |
| Start to both folders shown | 678 ms (733) | 352 ms (381) |
| Start to the first key answered | 713 ms (767) | 387 ms (416) |
| Working set | 322 MB | 120 MB |
| Of that, not shared with other programs | 217 MB | 38 MB |
| Private memory, used or reserved | 312 MB | 55 MB |
| System memory used by the graphics card | 262 MB | 94 MB |
| Handles and threads | 722 and 30 | 337 and 13 |
| Program file | 32,619,520 bytes | 29,133,312 bytes |

Nearly all of the difference is the way to the graphics card. Before, the library that draws started every driver for Vulkan, Direct3D 12 and OpenGL, for both cards, and used one of them. Now Xvibecode first asks whether OpenGL can do what is needed, and then only that is started. Where it cannot, all is as before. If a driver takes more than five seconds to answer, only those for Vulkan and Direct3D 12 are started. Without a graphics card the processor draws. An empty window of this library takes 109 MB with OpenGL, so there is little left to save.

Windows checks a program file that it has not seen before. The first key was then answered after 827 ms, against 1,216 ms before. A start right after the computer was restarted was not measured.

At rest, no other program is started, and the processor is used for less than 1 ms in a second. While the cursor blinks with four files open, it is 6 ms, against 15 ms before, as only the cursor that has the keyboard blinks now. A start without folders reads 0.2 MB from disk, against 13 MB before. A closed folder with 20,000 files below it adds nothing to that.

**On another computer, and since the foundation is shared with eXposition.** On December 30, 2026, the version of the table above and the one with the shared crates were started three times each in turns, on a desktop with an AMD Ryzen 7 9800X3D and an NVIDIA RTX 5070 Ti that drives the display. They take the same: the first key was answered after 435 and 439 ms, the working set at rest was 99 and 100 MB, and private memory 124 MB with both. It is higher than on the laptop with either version, most likely because of the driver of this card.

### Memory while you work

| Open | Working set, before and now | Private memory, before and now |
| --- | --- | --- |
| No folder | 317 and 113 MB | 308 and 50 MB |
| Three repositories | 338 and 134 MB | 318 and 62 MB |
| The same with four files in four groups, one of them not saved | 359 and 139 MB | 335 and 63 MB |
| The same with three terminals | 374 and 148 MB | 354 and 79 MB |
| The same after 40 MB of output in one of them | 389 and 163 MB | 369 and 92 MB |
| All of that closed again | 370 and 149 MB | 346 and 74 MB |
| Four terminals that write without pause | 406 and 182 MB | 402 and 124 MB |
| A text of 16 MB | 375 and 162 MB | 366 and 98 MB |

The shells and what runs in them come on top, about 115 MB for one PowerShell. The full history of a terminal takes 14 MB.

Three repositories were opened, worked in and closed again 20 times in one window, each time with terminals, output, moved tabs, files, a search and changes. The private memory rose from 59 to 84 MB in the first five rounds and stayed between 84 and 92 MB from then on. Before, it rose from 318 to 390 MB and was still rising. No process was left. Handles rose once, from 340 to about 700, when Windows loaded its dialog for folders, which it keeps.

A harder session ran for 42 minutes, until it was stopped by hand: 26 rounds of the same, beside a shell and a full-screen program that wrote all the time and other programs that changed files 20 times a second. With everything closed, the private memory was 102 MB the first time, and between 113 and 130 MB from the second to the eighth. A slow rise over many hours cannot be ruled out. Each time, no process and no watched folder was left.

### Speed while you work

| Measured | Before | Now |
| --- | --- | --- |
| A letter in a file to the screen | 5 ms | 5 ms |
| The same with four files, at 1500 × 900 | 6 ms | 6 ms |
| The same on the whole screen | 11 to 13 ms | 6 to 11 ms |
| The same with four files and three idle terminals, at 1720 × 960 | 12 ms | 7 ms |
| The same beside a terminal that writes without pause | 14 ms (21) | 14 ms (16) |
| A dragged tab or divider, to the screen | 14 ms (22) | 14 ms (22) |
| The same beside two terminals that write without pause | 21 ms | 21 ms |
| 20 MB of output in view, time of the processor and the graphics card | 3.6 and 2.4 s | 1.8 and 1.0 s |
| The same, hidden | 1.8 s | 0.6 s |
| Four terminals that write for 20 s, one in view | 19.4 s of the processor | 7.1 s |
| A text of 16 MB saved, time of the processor and highest private memory | 188 ms, 456 MB | 94 ms, 107 MB |
| The same changed by another program | 344 ms, 495 MB | 62 ms, 133 MB |

With 25,000 files in the open folders:

| Measured | Before | Now |
| --- | --- | --- |
| **Ctrl+P** to its list | 7 ms (14) | 7 ms (20) |
| A letter in it to the new list | 13 ms (21) | 13 ms (20) |
| The last letter of a search to the first lines, with the 150 ms it waits for more | 167 ms | 167 ms |
| A search that finds 5,000 lines, to its end | 0.48 s | 0.45 s |
| A file made or deleted by another program to the explorer showing it | 90 ms (91) | 90 ms (91) |
| New text in an open file | 90 ms (91) | 90 to 97 ms (98) |
| Opening a folder of 5,000 files in the window | 20 ms (26) | 21 ms (25) |
| 20,000 small files copied | 10.2 s (10.3) | 10.3 s (10.7) |

The first search over files that were made a moment before took about 25 s with either version, as Windows checks each of them. **Esc** ends one within 50 ms. While the files were copied, the window answered within 6 ms at worst. `robocopy` needed 9 s for them.

### Git

| Measured | Result |
| --- | --- |
| Git processes at the start | Two for each trusted repository, at most four at once, none for a restricted one |
| The state of two repositories known, after the start of the process | 270 ms |
| The same for twelve repositories, after the first Git process started | 357 ms |
| Git processes in a minute without changes | None |
| A change by another program to its letter in the explorer | 138 ms (144). In a repository of 25,000 files 166 ms (173) |
| A click to the changes of another file | 6 ms (7) |
| A difference of 40,000 lines | 9 ms, once Git has it |
| 5,000 files made and deleted in 1.8 s | 10 Git processes. The window answered within 12 ms at worst |
| 5,000 new files that are ignored | No Git process |
| 20,000 files of a repository changed in 5.3 s | 4 Git processes. The window answered within 2 ms at worst |
| Staging those 20,000 files | 10 s, nearly all of it Git. The window answered within 22 ms at worst |
| Working set with the 20,000 changes, and after the folder was removed | 137 and 124 MB, against 340 and 344 MB before |

## Limitations

**Files**

- Only UTF-8 text up to 16 MB opens. Other encodings, binary files and files with old Mac line endings are declined.
- If another program writes a file at the very moment it is saved here, its version stays, and yours is still unsaved. On a drive without hard links, such as many sticks, the file is not there for a moment during a save.
- While a folder is open here, the folders around it cannot be renamed by any program. Windows does not allow that for a folder that is watched. A folder in which a terminal runs cannot be renamed or moved either.
- Network drives may not tell of changes. **F5** and returning to the window work without that.
- A name that is taken can be kept beside the other one or not at all. There is no way to replace a file.
- Links and junctions are not copied, and a line says how many were left out. There is no undo for file operations. The Recycle Bin has what was deleted.
- Nothing that is larger than the whole Recycle Bin can be deleted. Of several things deleted at once, those stay that the bin cannot hold together with the ones before them. When the bin is full, Windows deletes the oldest things in it for good to make room, as it does for the File Explorer.
- What puts files into the Recycle Bin was replaced after the checks in the real window. The automated tests use a stand-in, so the new way was not tried with the one of Windows yet.
- Moving to another drive copies first and then puts the original in the Recycle Bin. From a network drive or a removable one, which have none, the original stays. This computer has one drive, so only the automated tests have done that, with a stand-in for the other one.
- Files from another program open in the work area only if they are in an open folder.
- Reloading a version with different line endings starts a new undo history.
- A file with several hard links is separated from the others when it is saved. While it is being saved, its new text is in a second file with the permissions of the folder.
- Unsaved text that comes back at the next start has no undo history, and the last seconds of typing can be missing: up to about one after a pause, and five or a little more while typing without one. A real sign-out and a real shutdown were not tried, only the messages that Windows sends for them.
- Unsaved text is encrypted by Windows for the account it was written with. After Windows was installed anew or somebody else has reset the password it cannot be opened any more. That was not tried with a real second account, only with tests in which Windows refuses to open it. On other systems no unsaved text is kept.
- An older version of Xvibecode does not see unsaved text that this one has kept.
- If the computer stops during a save, a file with a name like `.name.1234-0.saving` can stay behind. The original is intact, and later saves leave that file alone.

**Search**

- It is for plain text, ignores the case of A to Z only, and cannot replace. It shows at most 5,000 lines. **Ctrl+P** looks at no more than 200,000 files.
- Files in a folder that is ignored cannot be found, also when you want to. Binary files and those over 16 MB are left out.
- The results do not follow later changes. Search again for that.
- In a terminal, **Ctrl+P** and **Ctrl+Shift+F** go to the program. **Ctrl+Shift+G** does not. Use the buttons above the explorer or click somewhere else first.

**Git**

- It is found in the folder you opened, or in the folders right inside. A repository deeper down has to be opened as a folder of its own. One around the folder is not used.
- Whole files are staged, not single lines. There is no history, no list of branches, no way to change or make one, no amending and no way to discard a change. Use a terminal for these.
- A repository inside another one, such as a submodule, is listed but not staged from the outer one.
- Between the last look at the index and the commit, another program could still stage something. That takes some milliseconds. A hook can change what is committed, as in any other use of Git.
- Git asks nothing in this window. A password for an SSH key or a server has to be known to an agent or the credential manager, or be entered in a terminal. The window of the credential manager has not been tried, as that needs an account.
- A commit that has to be signed works only if the program for that has a window of its own or needs no answer. This was not tried.
- The numbers of commits ahead and behind are those of the last fetch.
- Changes have no syntax colors, cannot be searched, and are shown one below the other, not side by side. A change within a line is not marked. Moved lines are shown as removed and added.
- What two files in the usual places ignore is known here. A `.gitignore` further down is left to Git, so changes to files that it names can start Git without need.
- A long path of a file is cut at its end. Point at the row for all of it.

**Editing**

- There are no syntax colors, line wrapping, replace or go to line.
- **Tab** goes by what a file already has. A file without any indentation gets four spaces, also a new `Makefile`, which needs a tab.
- Find ignores the case of the letters A to Z only.
- Text that a macro or dictation tool sends as Unicode key events does not arrive, in a file or a terminal. Paste works.

**Terminals**

- They end with the window. A workspace that is reopened has a place to start a new one, without the old output.
- A selection that is a block, and one in a program that uses the whole screen, is dropped when the width changes.
- **Ctrl+J** shows or hides the bottom, so it does not reach the program in a terminal.
- When the output of a command ends exactly in the last column, PowerShell's next prompt is drawn one row too low. The console of Windows places it there.
- There is no search in the output. Links cannot be clicked, pictures are not shown and the bell is silent.
- A program cannot reach the clipboard on its own.
- **Shift+Enter** starts a new line in PowerShell and in programs that behave as Claude Code does. Others may take it for **Enter**.
- A program that was started outside of the terminal, for example with `Start-Process`, goes on when the terminal is closed.

**Window**

- All groups are in one window. A tab cannot be dragged out of it or into another one.
- A file has one tab. The same file cannot be shown twice.
- Groups keep at least 180 × 120, less if the window is too small for that.
- Only the last workspace is remembered. The size of the window, the cursor and scroll positions are not part of it.
- If the driver resets while Xvibecode runs, the window can end. What was not saved is then offered at the next start. This was not tried.
- The window is drawn with OpenGL. If your driver shows something wrong, set the variable `WGPU_BACKEND` to `vulkan` before you start Xvibecode. It then takes about 200 MB more.
- Pointing at the maximize button does not offer the Windows 11 snap layouts, and a right click on the title bar opens no menu. Dragging to the top and **Windows+Left** do work.
- Icons go by the name only, and cannot be changed. For an ending that several programs use, one was chosen. Folders have the same icon.
- The interface is set in eXposition Sans, which has the letters of most European languages in Latin script. Others, such as Greek and Cyrillic, come from the fonts of Windows.
- In the light theme, the edges of some file icons are a little darker than they were drawn.

**Setup**

- The setup program is not signed. Windows warns about it when it comes from the internet.
- It was tried only where Rust and Visual Studio are installed. The program asks for no library that Windows does not bring along.
- It does not look for updates, and does not make Xvibecode the program for any kind of file.

**Untested**: Codex and other command-line agents, which were not installed, input methods for Chinese, Japanese and Korean, other keyboard layouts, real displays with scaling above 100 %, several monitors, other graphics cards, sharing the window in a real call, the lock screen, Remote Desktop, a computer that wakes up with Xvibecode open, screen readers, network drives, fetching and pushing over a network, other versions of Git and Windows, macOS and Linux.
