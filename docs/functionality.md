# Functionality

This describes what works today. See [capabilities and limitations](capabilities.md) for how each part was checked.

## The window

The explorer is on the left and the work area on the right. There, files and terminals have tabs, and you can [arrange them](#arrange-the-window) as you like. At first, files are above and terminals at the bottom. The title bar has the mark of Xvibecode and the open folders at its left. Click the folders for a menu that goes to one in the explorer or adds another one. The buttons at its right hide the explorer, show or hide the bottom, choose the [accent and switch between light and dark](#theme). Drag the title bar anywhere else to move the window, also by the mark, and double-click it to maximize or restore.

The line below everything says whether the file you are in is **Saved**, **Unsaved** or **Not saved**, which means that saving it failed or has to wait for a decision. Its right side shows the encoding, the line endings, and the [branch](#use-git) of the repository you are in. For a terminal, the line shows the folder it was started in.

## Install and remove

The setup program for Windows 11 x64 installs Xvibecode for your user, without administrator rights, in `%LOCALAPPDATA%\Programs\Xvibecode`. **Xvibecode** is then in the Start menu and under **Installed apps**. Nothing else on the computer changes: no file types, no `PATH`, nothing that starts with Windows and nothing that looks for updates.

To upgrade, run a newer setup program. To remove it, use **Installed apps**. If Xvibecode is open, both ask you to save your work and close it, and wait. Your settings, the last workspace and [text that was not saved](#when-xvibecode-ends-without-asking) stay in `%LOCALAPPDATA%\Xvibecode` either way. Delete that folder to begin anew.

[Git for Windows](https://git-scm.com/downloads/win) is needed for [Source Control](#use-git) only. Everything else works without it.

## Work in several folders

Choose **Open folder**, or start Xvibecode with folders as arguments. The folder button with a plus above the explorer puts another one in the same window. Each gets a heading in the explorer. Where two have the same name, the heading and the tabs show as much of the path as tells them apart.

Opening a folder that is already open selects it. A folder inside an open one, or around it, is declined with an explanation, because a file can only belong to one folder. To remove a folder from the window, right-click its heading. It stays on disk.

### Trust

A new folder is restricted. Choose **Trust Folder** or **Keep Restricted** below the explorer. Browsing, editing and saving work either way. A terminal starts only in a trusted folder, and so does Git, even to look. Opening a folder never runs anything in it.

Trusting one folder leaves the others alone. To change your mind, click **Trusted** or **Restricted** beside the folder's name, or right-click the heading. Decisions are kept for your user in `%LOCALAPPDATA%\Xvibecode`, by the exact path. Nothing inside a folder can make it trusted, and a decision that cannot be read or written down counts as restricted.

## Browse

A folder is read when you open it, and never what is below it. Folders come first. Files that start with a dot are shown and Git's own `.git` folder is not. Links and junctions are shown but not followed. If a folder cannot be read, the reason appears under it.

Drag the grip beside the explorer to resize it. It follows [what other programs do](#when-another-program-changes-something) while you watch. **F5** reads everything that is open again.

The buttons above it [search](#find-a-file-or-text) the folders, open [Source Control](#use-git), make a file, add a folder and open a menu for everything else. **Collapse All** in there closes the folders. **Reveal Active File** opens them down to the file you are in.

The icon of a file, here and on its tab, goes by its name alone: `Cargo.toml` has that of Rust and `config.toml` that of TOML. It does not say whether Xvibecode can open the file. A name that is not known has a plain one. Nothing is read or looked up for it.

A filled row is the file you used last. An outline shows the row that the keys act on while the explorer has the keyboard. Rows you have chosen together are filled more strongly. Point at a name to see the whole path.

**One click** on a file shows it and leaves the keyboard in the explorer, so **F2** and **Del** mean the file. **Two clicks** or **Enter** go on into its text.

## Arrange files

Right-click a file, a folder or one of the headings for what can be done with it. The same is there with the keys while the explorer has the keyboard.

- **New File** and **New Folder** ask for the name right in the explorer. The button above it makes a file in the folder you are in.
- **Rename** or **F2** selects the name up to its ending. **Enter** or a click elsewhere takes the new name, and **Esc** leaves the old one. What Windows does not accept is said below the name. Only the case of a letter can be changed too, and names keep their endings and dots as you type them.
- **Cut**, **Copy** and **Paste** work with File Explorer in both directions. What is cut stays where it is until you paste it. **Esc** takes that back.
- **Delete** or **Del** asks, and then moves to the Recycle Bin. What is in use stays where it is. So does what the Recycle Bin may not keep: anything on a network drive or a removable one, anything with a path of more than 259 characters, anything larger than the whole bin, and what the bin cannot hold together with the rest of what you delete at once. A line says why, and **Shift+Alt+R** in the explorer then reveals the first of these in File Explorer. Xvibecode never deletes a file for good. A full bin loses its oldest things to new ones, as it does with the File Explorer.
- **Copy Path** and **Copy Relative Path**, which starts at the opened folder.
- **Reveal in File Explorer** shows it there. **Open Terminal Here** starts a terminal in the folder.

To choose several, click them with **Ctrl**, or the first and the last with **Shift**. **Shift** with the arrow keys and **Ctrl+A** do it from the keyboard. A menu, a key or a drag then concerns all of them. **Esc** goes back to one.

**Remove Folder from Window** on a heading only takes the folder out of the window. An opened folder itself cannot be renamed, moved or deleted here.

### Drag files

What is colored is where they will go, and a label says whether they are moved or copied, and to where. A file in the tree stands for the folder it is in. **Esc** puts everything back.

| Drag | To | Does |
| --- | --- | --- |
| From the explorer | A folder below the same heading | Moves. With **Ctrl** it copies |
| From the explorer | A folder below another heading | Copies, and the label names both. With **Shift** it moves |
| From the explorer | A group in the work area | Opens the files there, or beside it at an edge |
| From File Explorer | A folder in the explorer | Copies |
| Folders from File Explorer | The work area, or the space below the tree | Adds them to the window. They are restricted until you trust them |

Hold something over a closed folder and it opens. At the upper and lower edge, the explorer scrolls.

### What is protected

- **Nothing is replaced.** If a name is taken, you are asked. **Keep Both** gives the new one a name such as `README copy.md`.
- **From a restricted into a trusted folder**, you are asked first, because programs may be started there.
- **If a part fails**, the rest goes on, and a line says what was copied and what was not, and why. The originals stay.
- **Large copies** go on beside your work. A line shows how far they are and has **Stop**.
- **Open files go along.** When a file or a folder around it is renamed or moved, its tab stays, with unsaved text, undo history, selection and scroll position. The next save goes to the new place. A file with unsaved text that is deleted stays open, marked as gone.
- **Links and junctions** are renamed and deleted as links. They are not copied.

## Find a file or text

**Ctrl+P** finds a file by its name in all open folders. Type some letters of it, in order. A part of the path narrows it down, as in `api main`. The best match is first, and each says which folder it is in. Before you type, it lists the files that are open. **Enter** opens the file in the group you used last, and **Esc** goes back to where you were.

**Ctrl+Shift+F** or the magnifier searches the text of all folders. What you have selected is filled in. The results take the place of the tree, by folder and file, with the number of each line. **Up** and **Down** go through them, **Enter** or a click opens the file with the match selected. **Esc** brings the tree back.

The text is searched as you type it, without patterns, and the case of A to Z does not matter. Unsaved text of open files counts. Both leave out what `.gitignore` and `.ignore` files name, `.git`, and folders such as `node_modules` that tools make. Binary files and those over 16 MB are not searched. If there are more than 5,000 lines, or something could not be read, the line above the results says so.

Nothing is prepared or kept for this. The files are read when you ask, and closing it ends that.

## Use Git

Xvibecode uses the Git that is installed, with your settings, your name and the way you already sign in. It has no accounts and keeps no passwords. A repository can run programs through its settings, so Git starts only in a trusted folder.

**Ctrl+Shift+G**, the branch above the explorer or the one in the bottom line opens **Source Control** in the place of the tree. **Esc** brings the tree back.

The box at the top says which repository you are looking at. Click it to choose another one. Each is listed with its branch and how much has changed, and where two have the same name, with as much of the path as tells them apart. Everything below the box, and every button, concerns this one repository and no other. It never changes by itself while it is there. A folder is either a repository itself or can have several right inside. One around the folder you opened is named, and not touched.

In the explorer, a letter marks a changed file and a dot the folders it is in. **M** is modified, **A** added, **D** deleted, **R** renamed, **U** untracked and **!** in conflict.

### Look at changes

The list has what is **Staged**, the other **Changes**, what is **Untracked** and any **Conflicts**. The same file can be in two of them. Click one to see its changes in a tab, which can be arranged like any other. The next one of the same repository takes its place. **Show in a Tab of Its Own** in the menu of a row keeps it.

A label says which two versions are compared, and a button leads to the others:

| Label | Compares |
| --- | --- |
| **Staged** | The last commit with the index, which is what will be committed |
| **Unstaged** | The index with the file on disk |
| **Untracked** | Nothing with the file on disk |
| **Unsaved** | The file on disk with the text in the editor |
| **Conflict** | Your last commit with the file on disk, where both versions are |

Removed and added lines have a color, a sign and the numbers they have in each version. **F7** and **Shift+F7** or the arrows go from change to change. The text can be selected and copied, but not changed. **Open File** goes to where you can. A line warns you when the editor has text that is not saved, because Git does not see it. A binary file and a difference of more than 4 MB are named and not shown.

### Stage and commit

Point at a row and click its plus or minus, or press **Space**, to stage or unstage it. Choose several with **Ctrl** and **Shift**, as in the explorer. The sign beside a heading does it for that group, and **Stage All** and **Unstage All** in the menu for the whole repository. What is staged is the file as it is on disk at that moment. Later edits are not part of it.

Write the message, in as many lines as you like, and press **Ctrl+Enter** or the button. It says how many files go to which branch. Exactly what is staged is committed, and nothing is added to it. The rest of your changes, saved or not, stays as it is. The first commit of a new repository works in the same way.

**If something else changes what is staged**, or the branch, while you have a message, the commit waits. Look at the list, and then choose **I Have Looked**. The message stays if a commit fails, and what Git or a hook said is shown above it.

A file in conflict can be edited like any other. **Resolve** or **Space** stages it as it is then, after a question.

### Fetch, pull and push

These happen only when you press them. Point at one to see where it goes.

- **Fetch** gets what is new and changes no file.
- **Pull** goes forward only. If both sides have new commits, nothing happens and a line says so. Files with unsaved text in that repository are saved first, if you agree.
- **Push** sends the branch to the one it follows. If there is none, or it has another name, you are asked where to, with the address. A new branch follows that one from then on.

The arrows with a number count the commits that only one side has, as of the last fetch. What takes longer has **Stop** beside it. Until it ends, the folder and the window stay open.

Nothing here ever pushes with force, resets, stashes, discards a change or rewrites a commit. For branches, merging, history and everything else, use a terminal. **Open Terminal Here** in the menu starts one in the right folder. If a remote wants to know who you are and Git cannot ask you here, sign in there once.

### On GitHub

For a remote on github.com, the menu has **Open Repository**, **Open Pull Requests** and **Compare** with the name of the branch. They open a page in your browser, where you are signed in or not. Nothing is sent from here. Other hosts have no such entries.

### When it is looked at

The list follows a save, a change by another program, and a commit or another branch in a terminal. **F5** and returning to the window look again too. Otherwise no Git runs, and none stays behind.

## Edit and save

Click a file in the explorer to open it in a tab, beside the file you used last. Opening it again shows the same tab, wherever that is, with its undo history. A dot marks unsaved changes.

**Tab** moves the lines you have selected to the right and **Shift+Tab** to the left. A step is what the file already uses: a tab, or two, three or four spaces. A file without any gets four spaces. Without a selection, **Tab** fills up to the next step and **Shift+Tab** moves the line. With several cursors or selections, it applies to each.

Saving is always up to you. A save keeps the file's line endings, byte order mark and permissions. The new version is written beside the file and then takes its place. If another program writes the file at the same moment, its version stays and you are asked, as [below](#when-another-program-changes-something). While another program holds the file, a save waits for up to about half a second. If you keep typing during a save, the later text stays unsaved.

### When another program changes something

The explorer and the open files follow at once what others do in the open folders, such as a CLI in a terminal right here. If Windows cannot tell of changes in a folder, a line says so. Then they show when you return to the window or press **F5**.

- Without unsaved changes, the tab follows the file. You can undo that.
- With unsaved changes, both versions are kept and a bar offers two ways on. **Reload** shows the version on disk. **Save a Copy…** writes yours to another file. Saving never overwrites a version you have not seen.
- To keep your own version after all, choose **Reload**, undo it with **Ctrl+Z** and save.
- If the file is renamed or moved within the open folders, the tab goes with it.
- If the file is gone, its text stays in the tab and you can save a copy. When it comes back unchanged, so does the tab.

Closing a tab, a folder or the window with unsaved changes asks whether to **Save**, **Discard** or **Cancel**. If a file cannot be saved, everything stays open.

### When Xvibecode ends without asking

You may sign out or shut down with unsaved text, or something may end Xvibecode. Windows does not wait for a question then. So unsaved text is also kept outside of your folders, once you stop typing for a moment, at least every five seconds while you go on, and when Windows says that the session ends. This does not save the file, which stays as it is until you save it.

The next start lists what was not saved:

- **Open** shows it as unsaved text of its file, in its folder. That folder is as trusted or restricted as you left it, and nothing is run. Saving is up to you, as always. If the file was changed since, or is gone, that is treated [as above](#when-another-program-changes-something): saving leaves the other version alone, and you can reload it or save a copy.
- **Save a Copy…** writes the text to a file you choose, and leaves it in the list.
- **Discard** asks once more, and then throws the text away.

If you do none of it, the text is offered again the next time. What another window still has open is not listed.

The text is in `%LOCALAPPDATA%\Xvibecode\recovery`. Windows encrypts it for your account, together with the path of its file, and the names of the files there say nothing. Text from a private file or a removable drive is there too while it is unsaved. It is removed when you save, undo everything or discard, and does not expire otherwise.

- The encryption depends on your Windows account. Another account cannot open the text, and neither can you after Windows was installed anew or somebody else has reset your password. Text that cannot be opened stays where it is, and a line says so. It does not protect against a program that runs as you.
- Two copies are kept in turn. If one of them cannot be read, the other one is offered, and says that there was another one, which may have been newer.
- Of a text longer than 64 KB, mostly only what has changed is written, so typing in a long file does not write all of it every few seconds.
- If the text of a file cannot be kept, a bar says why and from when the last copy is. **Retry** tries again at once, which otherwise happens by itself after a while. **Save a Copy…** writes the text to a file you choose.

**Recovery on** at the foot of the window says that all this happens. Press it to read where the text is and to turn it off, for all windows. Then nothing more is written. What was kept before stays, and is still offered, until you save or discard it. To clear all of it away, close Xvibecode and delete the folder `recovery`, and `unsaved` beside it if there is one.

Versions before this one kept the text unencrypted in the folder `unsaved` beside it. At the first start such text is encrypted, read again and compared, and then the old copy is removed. If that does not work, a line says so and names the folder. The text can be read there until it works at a later start, or until you save or discard it. Text that was damaged stays there as well. An older version does not find what this one has kept, and leaves it alone. So save or discard before you go back to one, or start this one again to get at the text.

## Terminals

Right-click a folder and choose **Open Terminal Here**. On a file, that is the folder it is in. **Ctrl+Shift+`** or the plus above a terminal starts one in the folder you are working in, and asks which one if that is unclear. The arrow beside the plus lists the folders and the shells that are installed. The shell you choose there is used from then on. A new terminal takes `PATH` from the settings of Windows. It finds what you have just installed, and not what was added to `PATH` only in the shell that Xvibecode was started from.

In a folder that is not trusted, Xvibecode first shows where the shell would start and what the trust is for. **Cancel** starts nothing. A shell can do everything that you can, also outside of its folder. If you take the trust back, no more terminals start there, and you are asked whether to end those that run. Restricting a folder does not confine them.

Every terminal has its own folder, history and programs. Several can run at once, in one folder or in several. A new one appears beside the terminal you are in, or else at the bottom. The plus above a terminal puts it right there. Moving, resizing or hiding a terminal, or changing the theme, leaves what runs in it alone. Its history and what you selected stay as well.

While a terminal has the keyboard, the keys go to the program in it, except for those [below](#keys). That includes **Ctrl+C**, **Ctrl+W**, **Tab** and **Esc**. **Shift+Enter** starts a new line in PowerShell and Claude Code. Command-line tools such as Claude Code run as in any other terminal, with their own accounts and settings.

- **Select** by dragging. Two clicks take a word and three a line. With **Alt** it is a block. Selecting does not copy.
- **Scroll** with the wheel, the bar at the right or **Shift+Page Up**. The last 5,000 lines are kept.
- **A right click** opens a menu with **Copy** and **Paste**. A program that uses the mouse gets the clicks and the wheel. Hold **Shift** to keep them.
- **Pasting several lines** asks first when the program would run each of them at once.
- **Text and colors** are those of the program. Black and white text on a colored ground is turned into the one that can be read.

When a shell ends, its last output stays with a line that says how it ended. **Enter** closes it. Closing a terminal, a folder or the window while a shell runs asks first. The shell and what runs in it then end. A program that it started outside of the terminal, for example with `Start-Process`, goes on.

If a command changes a file that is open, the tab follows right away, by the same rules as with [any other program](#when-another-program-changes-something). A folder in which a terminal was started cannot be moved or renamed while that runs. Windows does not allow it.

## Arrange the window

The work area is divided into groups. Each has a row of tabs, of files, terminals or both. A colored line marks the tab you are in, and a gray one the tab in front of every other group. A name that is longer than the row is shortened.

Drag a tab by its name.

- **Along a row of tabs**, a line shows where it goes. Rows with more tabs than fit scroll while you hold it there.
- **To the middle of a group**, it joins that group.
- **To an edge of a group**, the group is split. At the left or right border of the work area, the tab takes the whole height, or all of it above the bottom while that is shown.
- **To the bottom border**, it opens the bottom, if that is empty or hidden.

What is colored is where the tab will be, at the size it will have. **Esc**, or letting go anywhere else, puts it back. A group without tabs closes by itself, and its neighbor takes the space. A split that would leave too little room is not offered.

Drag the grips between groups to resize them. With the keyboard, **Tab** goes from the explorer to the grip beside it, and then along the tabs. **Shift+Tab** from the explorer goes back past the buttons at the top to the grips between groups. The left and right arrow keys move the grip you are on. In a small window, groups shrink together and keep their proportions.

Moving a tab only changes where it is shown. A file keeps its unsaved text, undo history, cursor, selection and what you were looking for in it. A terminal keeps its process, folder, history and selection, and its program is told the new size. The keyboard goes with the tab.

**Ctrl+J** hides the bottom and brings it back, with everything in it running on. If it is empty, it starts a terminal there. **Ctrl+`** goes to it, and hides it if you are there already.

Without a mouse, **Ctrl+Shift+M** opens a menu with every place the tab can go. **Move…** in the menu of a tab is the same. **Reset Layout** in there puts all files above and all terminals at the bottom again, and closes nothing. The arrow at the right of a terminal takes it to the bottom or away from there. **Ctrl+Alt** with an arrow key goes to the next group on that side.

## Reopen the last workspace

When no folder is open, **Reopen last workspace** brings back the folders, files and tabs, each where it was, with the groups at the proportions they had. The window itself opens at its usual size.

No shell starts with that. Where there was a terminal, a tab says that it is not running. **Start** or **Enter** starts a new shell in the same folder, once the folder is trusted. Whether it is trusted is looked up again each time.

What is not there any more is left out, and a line says what. The record has the paths of folders and files and how the window was divided. It has no text, no commands and no output, so unsaved text is not in it. That is [kept elsewhere](#when-xvibecode-ends-without-asking). It is a file for your user in `%LOCALAPPDATA%\Xvibecode`, written a second after a change and when the window closes. With several windows, the last one that wrote it counts.

## Theme

The sun or moon at the top right switches between light and dark. Until you use it, Xvibecode follows Windows.

The colored dot beside it opens the accents: **Electric Violet**, **Slate Blue**, **Cyan**, **Emerald**, **Amber** and **Rose**. Each works in light and dark. A new installation starts with Electric Violet. If you had chosen light or dark in a version from before there were accents, you keep its colors, which are now Slate Blue.

Both choices are remembered apart. The keyboard, selection, scroll position and undo history stay where they were, and what runs in a terminal goes on. A terminal keeps its sixteen colors, which are those for light or dark. Icons of files and the mark keep theirs as well.

## Keys

| Key | Action |
| --- | --- |
| **Ctrl+S** | Save the file you used last |
| **Ctrl+F** | Find in the file. **Enter** and **Shift+Enter** go to the next and previous match, **Esc** closes |
| **Ctrl+Z**, **Ctrl+Y** or **Ctrl+Shift+Z** | Undo, redo |
| **Ctrl+X**, **Ctrl+C**, **Ctrl+V**, **Ctrl+A** | Cut, copy, paste, select all |
| **Tab**, **Shift+Tab** | In a file, move the selected lines to the right and to the left |
| **Ctrl+Tab**, **Ctrl+Shift+Tab** | Next and previous tab of the group |
| **Ctrl+W** or a middle click | Close the tab |
| **Ctrl+J** | Show or hide the bottom |
| **Ctrl+`** | Go to the bottom. Hide it if you are there |
| **Ctrl+Shift+`** | New terminal |
| **Ctrl+Shift+M** | Move the tab, with a menu |
| **Ctrl+Alt+Arrow** | Go to the group on that side |
| **Ctrl+B** | Show the explorer and go to it, or hide it and go to the file |
| **Ctrl+P** | Go to a file by its name |
| **Ctrl+Shift+F** | Search the text of all folders |
| **Ctrl+Shift+G** | Source Control |
| **Ctrl+Enter** | In the message, commit what is staged |
| **Tab** | In the message, go to the list of changes |
| **Space**, **Enter** | In that list, stage or unstage, show the changes |
| **F7**, **Shift+F7** | In a tab with changes, go to the next and the one before |
| Arrows, **Home**, **End**, **Page Up**, **Page Down**, **Enter** | Move in the explorer, open and close folders, open a file |
| **F2**, **Del** | In the explorer, rename and delete |
| **Ctrl+X**, **Ctrl+C**, **Ctrl+V** | In the explorer, cut, copy and paste files |
| **Shift+Arrow**, **Ctrl+A** | In the explorer, choose several |
| **Shift+Alt+C**, **Shift+Alt+R** | In the explorer, copy the path, show it in File Explorer |
| **Shift+F10** or the menu key | In the explorer, open the menu of the row |
| **Up**, **Down**, **Enter**, **Esc** | Move in a menu, choose, close it |
| **F5** | Read the open folders and the files you can see again |

In a terminal, **Ctrl+Tab** and the keys for terminals, for the bottom, for moving a tab, for going to a group and for Source Control work as above. **Ctrl+J** is one of them, so a program that uses it for a new line does not get it. **Shift+Enter** does that. All others go to the program, **Ctrl+P** and **Ctrl+Shift+F** included, except these:

| Key | Action |
| --- | --- |
| **Ctrl+Shift+C** | Copy what is selected |
| **Ctrl+Shift+V** or **Shift+Insert** | Paste |
| **Ctrl+Shift+W** | Close the terminal |
| **Shift+Page Up**, **Shift+Page Down** | Scroll |
