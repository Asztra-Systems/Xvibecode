# Functionality

The first part describes what works today. What is [planned](#planned) comes after it. See [capabilities and limitations](capabilities.md) for how each part was checked.

## The window

The explorer is on the left and the work area on the right. There, files and terminals have tabs, and you can [arrange them](#arrange-the-window) as you like. At first, files are above and terminals at the bottom. The title bar has the mark of Xvibecode and the open folders at its left. Click the folders for a menu that goes to one in the explorer or adds another one. The buttons at its right hide the explorer, show or hide the bottom, choose the [accent and switch between light and dark](#theme). Drag the title bar anywhere else to move the window, also by the mark, and double-click it to maximize or restore.

The line below everything says whether the file you are in is **Saved**, **Unsaved** or **Not saved**, which means that saving it failed or has to wait for a decision. Its right side shows the encoding and line endings. For a terminal, the line shows the folder it was started in.

## Work in several folders

Choose **Open folder**, or start Xvibecode with folders as arguments. The folder button with a plus above the explorer puts another one in the same window. Each gets a heading in the explorer. Where two have the same name, the heading and the tabs show as much of the path as tells them apart.

Opening a folder that is already open selects it. A folder inside an open one, or around it, is declined with an explanation, because a file can only belong to one folder. To remove a folder from the window, right-click its heading. It stays on disk.

### Trust

A new folder is restricted. Choose **Trust Folder** or **Keep Restricted** below the explorer. Browsing, editing and saving work either way. A terminal starts only in a trusted folder. Opening a folder never runs anything in it.

Trusting one folder leaves the others alone. To change your mind, click **Trusted** or **Restricted** beside the folder's name, or right-click the heading. Decisions are kept for your user in `%LOCALAPPDATA%\Xvibecode`, by the exact path. Nothing inside a folder can make it trusted, and a decision that cannot be read or written down counts as restricted.

## Browse

A folder is read when you open it, and never what is below it. Folders come first. Files that start with a dot are shown and Git's own `.git` folder is not. Links and junctions are shown but not followed. If a folder cannot be read, the reason appears under it.

Drag the grip beside the explorer to resize it. It follows [what other programs do](#when-another-program-changes-something) while you watch. **F5** reads everything that is open again.

The buttons above it [search](#find-a-file-or-text) the folders, make a file, add a folder and open a menu for everything else. **Collapse All** in there closes the folders. **Reveal Active File** opens them down to the file you are in.

The icon of a file, here and on its tab, goes by its name alone: `Cargo.toml` has that of Rust and `config.toml` that of TOML. It does not say whether Xvibecode can open the file. A name that is not known has a plain one. Nothing is read or looked up for it.

A filled row is the file you used last. An outline shows the row that the keys act on while the explorer has the keyboard. Rows you have chosen together are filled more strongly. Point at a name to see the whole path.

**One click** on a file shows it and leaves the keyboard in the explorer, so **F2** and **Del** mean the file. **Two clicks** or **Enter** go on into its text.

## Arrange files

Right-click a file, a folder or one of the headings for what can be done with it. The same is there with the keys while the explorer has the keyboard.

- **New File** and **New Folder** ask for the name right in the explorer. The button above it makes a file in the folder you are in.
- **Rename** or **F2** selects the name up to its ending. **Enter** or a click elsewhere takes the new name, and **Esc** leaves the old one. What Windows does not accept is said below the name. Only the case of a letter can be changed too, and names keep their endings and dots as you type them.
- **Cut**, **Copy** and **Paste** work with File Explorer in both directions. What is cut stays where it is until you paste it. **Esc** takes that back.
- **Delete** or **Del** asks, and then moves to the Recycle Bin. What cannot go there, because it is in use or too large, stays where it is. Nothing is ever deleted for good.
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

## Edit and save

Click a file in the explorer to open it in a tab, beside the file you used last. Opening it again shows the same tab, wherever that is, with its undo history. A dot marks unsaved changes.

Saving is always up to you. A save keeps the file's line endings, byte order mark and permissions. The new version is written beside the file and then takes its place. If you keep typing during a save, the later text stays unsaved.

### When another program changes something

The explorer and the open files follow at once what others do in the open folders, such as a CLI in a terminal right here. If Windows cannot tell of changes in a folder, a line says so. Then they show when you return to the window or press **F5**.

- Without unsaved changes, the tab follows the file. You can undo that.
- With unsaved changes, both versions are kept and a bar offers two ways on. **Reload** shows the version on disk. **Save a Copy…** writes yours to another file. Saving never overwrites a version you have not seen.
- To keep your own version after all, choose **Reload**, undo it with **Ctrl+Z** and save.
- If the file is renamed or moved within the open folders, the tab goes with it.
- If the file is gone, its text stays in the tab and you can save a copy. When it comes back unchanged, so does the tab.

Closing a tab, a folder or the window with unsaved changes asks whether to **Save**, **Discard** or **Cancel**. If a file cannot be saved, everything stays open.

## Terminals

Right-click a folder and choose **Open Terminal Here**. On a file, that is the folder it is in. **Ctrl+Shift+`** or the plus above a terminal starts one in the folder you are working in, and asks which one if that is unclear. The arrow beside the plus lists the folders and the shells that are installed. The shell you choose there is used from then on.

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

The work area is divided into groups. Each has a row of tabs, of files, terminals or both. A colored line marks the tab you are in, and a gray one the tab in front of every other group.

Drag a tab by its name.

- **Along a row of tabs**, a line shows where it goes. Rows with more tabs than fit scroll while you hold it there.
- **To the middle of a group**, it joins that group.
- **To an edge of a group**, the group is split. At the left or right border of the work area, the tab takes the whole height.
- **To the bottom border**, it opens the bottom, if that is empty or hidden.

What is colored is where the tab will be, at the size it will have. **Esc**, or letting go anywhere else, puts it back. A group without tabs closes by itself, and its neighbor takes the space. A split that would leave too little room is not offered.

Drag the grips between groups to resize them. In a small window, groups shrink together and keep their proportions.

Moving a tab only changes where it is shown. A file keeps its unsaved text, undo history, cursor, selection and what you were looking for in it. A terminal keeps its process, folder, history and selection, and its program is told the new size. The keyboard goes with the tab.

**Ctrl+J** hides the bottom and brings it back, with everything in it running on. If it is empty, it starts a terminal there. **Ctrl+`** goes to it, and hides it if you are there already.

Without a mouse, **Ctrl+Shift+M** opens a menu with every place the tab can go. **Move…** in the menu of a tab is the same. **Reset Layout** in there puts all files above and all terminals at the bottom again, and closes nothing. The arrow at the right of a terminal takes it to the bottom or away from there. **Ctrl+Alt** with an arrow key goes to the next group on that side.

## Reopen the last workspace

When no folder is open, **Reopen last workspace** brings back the folders, files and tabs, each where it was, with the groups at the proportions they had. The window itself opens at its usual size.

No shell starts with that. Where there was a terminal, a tab says that it is not running. **Start** or **Enter** starts a new shell in the same folder, once the folder is trusted. Whether it is trusted is looked up again each time.

What is not there any more is left out, and a line says what. The record has the paths of folders and files and how the window was divided. It has no text, no commands and no output, so unsaved text is not in it. It is a file for your user in `%LOCALAPPDATA%\Xvibecode`, written a second after a change and when the window closes. With several windows, the last one that wrote it counts.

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
| Arrows, **Home**, **End**, **Page Up**, **Page Down**, **Enter** | Move in the explorer, open and close folders, open a file |
| **F2**, **Del** | In the explorer, rename and delete |
| **Ctrl+X**, **Ctrl+C**, **Ctrl+V** | In the explorer, cut, copy and paste files |
| **Shift+Arrow**, **Ctrl+A** | In the explorer, choose several |
| **Shift+Alt+C**, **Shift+Alt+R** | In the explorer, copy the path, show it in File Explorer |
| **Shift+F10** or the menu key | In the explorer, open the menu of the row |
| **Up**, **Down**, **Enter**, **Esc** | Move in a menu, choose, close it |
| **F5** | Read the open folders and the files you can see again |

In a terminal, **Ctrl+Tab** and the keys for terminals, for the bottom, for moving a tab and for going to a group work as above. **Ctrl+J** is one of them, so a program that uses it for a new line does not get it. **Shift+Enter** does that. All others go to the program, **Ctrl+P** and **Ctrl+Shift+F** included, except these:

| Key | Action |
| --- | --- |
| **Ctrl+Shift+C** | Copy what is selected |
| **Ctrl+Shift+V** or **Shift+Insert** | Paste |
| **Ctrl+Shift+W** | Close the terminal |
| **Shift+Page Up**, **Shift+Page Down** | Scroll |

# Planned

None of this exists yet.

## Review changes

Select a repository to see its branch, changed files and diffs. Stage or unstage files, commit the index, fetch, pull with fast-forward only or push to the displayed remote. Each action applies to one repository.

For a GitHub remote, open the repository, pull requests or branch comparison in the browser. Git uses the credentials you already configured. Editing and terminals work independently of GitHub.
