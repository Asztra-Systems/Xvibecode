# Functionality

The first part describes what works today. What is [planned](#planned) comes after it. See [capabilities and limitations](capabilities.md) for how each part was checked.

## The window

The explorer is on the left and the file on the right, with the terminals below it. The title bar has the mark of Xvibecode and the open folders at its left. Click the folders for a menu that goes to one in the explorer or adds another one. The buttons at its right hide the explorer, show or hide the terminals, choose the [accent and switch between light and dark](#theme). Drag the title bar anywhere else to move the window, also by the mark, and double-click it to maximize or restore.

The line at the bottom says whether the file in front is **Saved**, **Unsaved** or **Not saved**, which means that saving it failed or has to wait for a decision. Its right side shows the encoding and line endings. For a terminal among the tabs, the line shows the folder it was started in.

## Work in several folders

Choose **Open folder**, or start Xvibecode with folders as arguments. The folder button with a plus above the explorer puts another one in the same window. Each gets a heading in the explorer. Where two have the same name, the heading and the tabs show as much of the path as tells them apart.

Opening a folder that is already open selects it. A folder inside an open one, or around it, is declined with an explanation, because a file can only belong to one folder. To remove a folder from the window, right-click its heading. It stays on disk.

### Trust

A new folder is restricted. Choose **Trust Folder** or **Keep Restricted** below the explorer. Browsing, editing and saving work either way. A terminal starts only in a trusted folder. Opening a folder never runs anything in it.

Trusting one folder leaves the others alone. To change your mind, click **Trusted** or **Restricted** beside the folder's name, or right-click the heading. Decisions are kept for your user in `%LOCALAPPDATA%\Xvibecode`, by the exact path. Nothing inside a folder can make it trusted, and a decision that cannot be read or written down counts as restricted.

## Browse

A folder is read when you open it, and never what is below it. Folders come first. Files that start with a dot are shown and Git's own `.git` folder is not. Links and junctions are shown but not followed. If a folder cannot be read, the reason appears under it.

Drag the grip between explorer and file to resize the explorer, and the one above the terminals to resize those. It is read again when you return to the window, press **F5** or click the round arrows above it.

The icon of a file, here and on its tab, goes by its name alone: `Cargo.toml` has that of Rust and `config.toml` that of TOML. It does not say whether Xvibecode can open the file. A name that is not known has a plain one. Nothing is read or looked up for it.

A filled row is the file in front. An outline shows the row that the keys act on while the explorer has the keyboard. Point at a name to see the whole path.

## Edit and save

Click a file to open it in a tab. Opening it again shows the same tab, with its undo history. A dot marks unsaved changes.

Saving is always up to you. A save keeps the file's line endings, byte order mark and permissions. The new version is written beside the file and then takes its place. If you keep typing during a save, the later text stays unsaved.

### When another program changes the file

Xvibecode looks at the file in front when you save, return to the window, switch to its tab or press **F5**.

- Without unsaved changes, the tab follows the file. You can undo that.
- With unsaved changes, both versions are kept and a bar offers two ways on. **Reload** shows the version on disk. **Save a Copy…** writes yours to another file. Saving never overwrites a version you have not seen.
- To keep your own version after all, choose **Reload**, undo it with **Ctrl+Z** and save.
- If the file is gone, its text stays in the tab and you can save a copy.

Closing a tab, a folder or the window with unsaved changes asks whether to **Save**, **Discard** or **Cancel**. If a file cannot be saved, everything stays open.

## Terminals

Right-click a folder and choose **Open Terminal Here**. On a file, that is the folder it is in. **Ctrl+Shift+`** or the plus above the terminals starts one in the folder you are working in, and asks which one if that is unclear. The arrow beside the plus lists the folders and the shells that are installed. The shell you choose there is used from then on.

In a folder that is not trusted, Xvibecode first shows where the shell would start and what the trust is for. **Cancel** starts nothing. A shell can do everything that you can, also outside of its folder. If you take the trust back, no more terminals start there, and you are asked whether to end those that run. Restricting a folder does not confine them.

Every terminal has its own folder, history and programs. Several can run at once, in one folder or in several. A new one appears below the file. The arrow at the right moves it among the tabs of the files and back, and so does a right click on its tab. **Ctrl+`** goes to the terminals below, and hides them if you are there already. Moving or hiding a terminal, or changing the theme, leaves what runs in it alone.

While a terminal has the keyboard, the keys go to the program in it, except for those [below](#keys). That includes **Ctrl+C**, **Ctrl+W**, **Tab** and **Esc**. **Shift+Enter** starts a new line in PowerShell and Claude Code. Command-line tools such as Claude Code run as in any other terminal, with their own accounts and settings.

- **Select** by dragging. Two clicks take a word and three a line. With **Alt** it is a block. Selecting does not copy.
- **Scroll** with the wheel, the bar at the right or **Shift+Page Up**. The last 5,000 lines are kept.
- **A right click** opens a menu with **Copy** and **Paste**. A program that uses the mouse gets the clicks and the wheel. Hold **Shift** to keep them.
- **Pasting several lines** asks first when the program would run each of them at once.
- **Text and colors** are those of the program. Black and white text on a colored ground is turned into the one that can be read.

When a shell ends, its last output stays with a line that says how it ended. **Enter** closes it. Closing a terminal, a folder or the window while a shell runs asks first. The shell and what runs in it then end. A program that it started outside of the terminal, for example with `Start-Process`, goes on.

If a command changes the file in front, the file follows when you leave the terminal, by the same rules as [any other program](#when-another-program-changes-the-file).

## Theme

The sun or moon at the top right switches between light and dark. Until you use it, Xvibecode follows Windows.

The colored dot beside it opens the accents: **Electric Violet**, **Slate Blue**, **Cyan**, **Emerald**, **Amber** and **Rose**. Each works in light and dark. A new installation starts with Electric Violet. If you had chosen light or dark in a version from before there were accents, you keep its colors, which are now Slate Blue.

Both choices are remembered apart. The keyboard, selection, scroll position and undo history stay where they were, and what runs in a terminal goes on. A terminal keeps its sixteen colors, which are those for light or dark. Icons of files and the mark keep theirs as well.

## Keys

| Key | Action |
| --- | --- |
| **Ctrl+S** | Save the file in front |
| **Ctrl+F** | Find in the file. **Enter** and **Shift+Enter** go to the next and previous match, **Esc** closes |
| **Ctrl+Z**, **Ctrl+Y** or **Ctrl+Shift+Z** | Undo, redo |
| **Ctrl+X**, **Ctrl+C**, **Ctrl+V**, **Ctrl+A** | Cut, copy, paste, select all |
| **Ctrl+Tab**, **Ctrl+Shift+Tab** | Next and previous tab, in the terminals below if you are there |
| **Ctrl+W** or a middle click | Close the tab |
| **Ctrl+`** | Go to the terminals below. Hide them if you are there |
| **Ctrl+Shift+`** | New terminal |
| **Ctrl+B** | Show the explorer and go to it, or hide it and go to the file |
| Arrows, **Home**, **End**, **Page Up**, **Page Down**, **Enter** | Move in the explorer, open and close folders, open a file |
| **Up**, **Down**, **Enter**, **Esc** | Move in a menu, choose, close it |
| **F5** | Read the open folders and the file in front again |

In a terminal, **Ctrl+Tab** and the two keys for terminals work as above. All others go to the program, except these:

| Key | Action |
| --- | --- |
| **Ctrl+Shift+C** | Copy what is selected |
| **Ctrl+Shift+V** or **Shift+Insert** | Paste |
| **Ctrl+Shift+W** | Close the terminal |
| **Shift+Page Up**, **Shift+Page Down** | Scroll |

# Planned

None of this exists yet.

## Find and arrange files

Use **Ctrl+P** to jump to a file across the open folders and **Ctrl+Shift+F** to search all of them.

Create, rename, copy, move and recycle files or folders from the explorer. Dropping a file from the desktop copies it into the highlighted folder. Dragging within a folder tree moves the item. A drag between roots defaults to a copy. A name collision leaves the existing file intact.

## Arrange the window

Drag a tab, of a file or a terminal, along its strip to reorder it. Drop it on another group to join that, or on an edge to split the work area. A terminal can then also sit beside the editor.

**Reopen Last Workspace** brings back the folders, saved files and layout. It never starts a shell or replays a command.

## Review changes

Select a repository to see its branch, changed files and diffs. Stage or unstage files, commit the index, fetch, pull with fast-forward only or push to the displayed remote. Each action applies to one repository.

For a GitHub remote, open the repository, pull requests or branch comparison in the browser. Git uses the credentials you already configured. Editing and terminals work independently of GitHub.
