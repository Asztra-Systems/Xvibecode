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

## What was checked

Everything in this part was checked on Windows 11 Home (build 26300) with the release build, 100 % display scaling and a US keyboard, by sending mouse and keyboard input to the window. Apart from Xvibecode's own, all folders were made for the test.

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

The scenarios below were repeated with this version, except for those with Claude Code.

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

The automated tests repeat most of this without a window. They also cover junctions, a file that is too large for the Recycle Bin, another drive, a copy that is stopped, results of an older search that arrive late, and thousands of changes at once.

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

A closed folder with 20,000 files below it caused no additional reads. No other process was started. Idle for 30 seconds, Xvibecode used less than 0.1 seconds of processor time. Its working set was about 316 MB. With the terminals built in, again with the accents and icons, and again with the groups, all of this was the same within a few percent.

On December 28 the version with file operations and search was started in turns with the one before, 16 times each. The first key was answered after 723 ms with it and 725 ms without (median). Watching the folders and the search add no measurable time to a start, and nothing to the processor time at rest.

With 25,000 files in the open folders:

| Measured | Median | Worst |
| --- | --- | --- |
| **Ctrl+P** to its list | 8 ms | 22 ms |
| A letter in it to the new list | 13 ms | 19 ms |
| The last letter of a search to the first lines, with the 150 ms it waits for more | 165 ms | 179 ms |
| The same to the end of the search | 0.3 s | 0.4 s |
| A file made or deleted by another program to the explorer showing it | 90 ms | 93 ms |
| New text in an open file | 90 ms | 98 ms |

A search over files that were made a moment before takes longer the first time, more than 1.5 s for 20,000. **Esc** ended one within 44 ms. When 5,000 files were made and deleted at once, the window answered within 5 ms at worst. It did so within 2 ms while 20,000 small files were copied, which took 9.7 s, against 8.9 s with `robocopy`. Removing the large folder gave back 14 of the 27 MB that the copy had added.

Scrolling 400 steps through 5,000 files of 46 types, the window answered within 2 ms at worst, about as before each type had its icon. The program file has 30.7 MB. File operations, search and following changes added 3.9 MB of that.

### Git

On the same day the version with Git was started in turns with the one before, 16 times each, with two trusted repositories. The first key was answered after 707 ms with it and 716 ms without (median), and after 730 and 745 ms at worst. The first Git process starts once the window is there. The program file has 32.6 MB, 1.9 MB more. At rest the working set was 320 to 331 MB.

| Measured | Result |
| --- | --- |
| Git processes at the start | Two for each trusted repository, at most four at once, none for a restricted one |
| The state of two repositories known, after the start of the process | 621 ms |
| The same for twelve repositories, after the first Git process started | 450 ms |
| Git processes in a minute without changes | None |
| A save or a change by another program to its letter in the explorer | 145 ms, 153 ms at worst. In a repository of 25,000 files 175 and 188 ms |
| A click to the changes of another file | 6 ms, 7 ms at worst |
| A difference of 40,000 lines | 8 ms, once Git has it |
| 5,000 files made and deleted in 1.5 s | 10 Git processes. The window answered within 12 ms at worst |
| 5,000 new files that are ignored | No Git process |
| 20,000 files of a repository changed in 5.8 s | 4 Git processes. The window answered within 2 ms at worst |
| Staging those 20,000 files | 10 s, nearly all of it Git. The window answered within 21 ms at worst |
| Working set with the 20,000 changes, and after the folder was removed | 363 and 346 MB |

### Groups and terminals

With several groups, in a window of 1720 × 960:

| Open | Working set | Processor time in 15 s |
| --- | --- | --- |
| One file | 341 to 349 MB | 0.08 s |
| Four files in four groups | 351 to 359 MB | 0.14 s |
| The same with three terminals, seven groups | 362 to 370 MB | 0.27 s |
| The same after 200 moves in 24 s | 364 to 373 MB | 0.17 s |
| All terminals closed again | 324 MB | 0.12 s |

While a tab or a divider is dragged, what it shows follows after 14 ms (median) and 21 ms (worst), and after 28 and 35 ms beside two terminals that write without pause. Terminals were opened, filled, moved and closed 14 times over. Handles and threads were where they had been. Memory went up and down by about 20 MB and did not grow.

With terminals, over 20 seconds each and with one file open. The shells and what runs in them are counted apart.

| Terminals | Xvibecode, working set | Xvibecode, processor time | Shells and programs |
| --- | --- | --- | --- |
| None | 322 MB | 0.05 s | None |
| One idle | 332 MB | 0.06 s | 115 MB, 0.13 s |
| Four idle | 338 MB | 0.06 s | 457 MB, 0.32 s |
| Four that write without pause, one in view | 403 MB | 19.5 s, about one core | 503 MB, 67 s |
| The same four, none in view | 387 MB | 15.1 s | 504 MB, 68 s |

The increase stays, as it is the history of the four terminals. A full one takes about 16 MB. A letter typed in the file showed after 7 ms (median) and 12 ms (worst) without a terminal, and after 14 and 21 ms beside one that wrote without pause.

## Limitations

**Files**

- Only UTF-8 text up to 16 MB opens. Other encodings, binary files and files with old Mac line endings are declined.
- Between the last look at a file and its replacement by a save, a change of another program could be missed. That takes a moment.
- While a folder is open here, the folders around it cannot be renamed by any program. Windows does not allow that for a folder that is watched. A folder in which a terminal runs cannot be renamed or moved either.
- Network drives may not tell of changes. **F5** and returning to the window work without that.
- A name that is taken can be kept beside the other one or not at all. There is no way to replace a file.
- Links and junctions are not copied, and a line says how many were left out. There is no undo for file operations. The Recycle Bin has what was deleted.
- Moving to another drive copies first and then puts the original in the Recycle Bin. This computer has one drive, so only the automated tests have done that, with a stand-in for the other one.
- Files from another program open in the work area only if they are in an open folder.
- Reloading a version with different line endings starts a new undo history.
- A file with several hard links is separated from the others when it is saved. While it is being saved, its new text is in a second file with the permissions of the folder.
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
- Groups are resized with the mouse only. They keep at least 180 × 120, less if the window is too small for that.
- Only the last workspace is remembered. Unsaved text, the size of the window, the cursor and scroll positions are not part of it.
- Pointing at the maximize button does not offer the Windows 11 snap layouts, and a right click on the title bar opens no menu. Dragging to the top and **Windows+Left** do work.
- The explorer is resized with the mouse only.
- **Tab** visits the buttons from top to bottom, so the buttons that close tabs come before the names of the tabs. In a file, **Tab** and **Shift+Tab** both insert a tab.
- Icons go by the name only, and cannot be changed. For an ending that several programs use, one was chosen. Folders have the same icon.
- The interface is set in eXposition Sans, which has the letters of most European languages in Latin script. Others, such as Greek and Cyrillic, come from the fonts of Windows.
- In the light theme, the edges of some file icons are a little darker than they were drawn.

**Untested**: Codex and other command-line agents, which were not installed, input methods for Chinese, Japanese and Korean, other keyboard layouts, display scaling above 100 %, several monitors, screen readers, network drives, fetching and pushing over a network, other versions of Git and Windows, macOS and Linux.
