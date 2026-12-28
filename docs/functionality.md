# Functionality

The first part describes what works today. What is [planned](#planned) comes after it. See [capabilities and limitations](capabilities.md) for how each part was checked.

## The window

The explorer is on the left and the file on the right. The title bar has the open folders at its left. Click them for a menu that goes to a folder in the explorer or adds another one. The buttons at its right hide the explorer and switch the theme. Drag the title bar anywhere else to move the window, and double-click it to maximize or restore.

The line at the bottom says whether the file in front is **Saved**, **Unsaved** or **Not saved**, which means that saving it failed or has to wait for a decision. Its right side shows the encoding and line endings.

## Work in several folders

Choose **Open folder**, or start Xvibecode with folders as arguments. The folder button with a plus above the explorer puts another one in the same window. Each gets a heading in the explorer. Where two have the same name, the heading and the tabs show as much of the path as tells them apart.

Opening a folder that is already open selects it. A folder inside an open one, or around it, is declined with an explanation, because a file can only belong to one folder. To remove a folder from the window, right-click its heading. It stays on disk.

### Trust

A new folder is restricted. Choose **Trust Folder** or **Keep Restricted** below the explorer. Browsing, editing and saving work either way. The decision will matter for terminals and Git, which will only start in a trusted folder. Nothing in Xvibecode starts a program today.

Trusting one folder leaves the others alone. To change your mind, click **Trusted** or **Restricted** beside the folder's name, or right-click the heading. Decisions are kept for your user in `%LOCALAPPDATA%\Xvibecode`, by the exact path. Nothing inside a folder can make it trusted, and a decision that cannot be read or written down counts as restricted.

## Browse

A folder is read when you open it, and never what is below it. Folders come first. Files that start with a dot are shown and Git's own `.git` folder is not. Links and junctions are shown but not followed. If a folder cannot be read, the reason appears under it.

Drag the grip between explorer and file to resize the explorer. It is read again when you return to the window, press **F5** or click the round arrows above it.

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

### Theme

The sun or moon at the top right switches between light and dark. The keyboard, selection, scroll position and undo history stay where they were. Your choice is remembered. Until you make one, Xvibecode follows Windows.

## Keys

| Key | Action |
| --- | --- |
| **Ctrl+S** | Save the file in front |
| **Ctrl+F** | Find in the file. **Enter** and **Shift+Enter** go to the next and previous match, **Esc** closes |
| **Ctrl+Z**, **Ctrl+Y** or **Ctrl+Shift+Z** | Undo, redo |
| **Ctrl+X**, **Ctrl+C**, **Ctrl+V**, **Ctrl+A** | Cut, copy, paste, select all |
| **Ctrl+Tab**, **Ctrl+Shift+Tab** | Next and previous tab |
| **Ctrl+W** or a middle click | Close the tab |
| **Ctrl+B** | Show the explorer and go to it, or hide it and go to the file |
| Arrows, **Home**, **End**, **Page Up**, **Page Down**, **Enter** | Move in the explorer, open and close folders, open a file |
| **Up**, **Down**, **Enter**, **Esc** | Move in a menu, choose, close it |
| **F5** | Read the open folders and the file in front again |

# Planned

None of this exists yet.

## Find and arrange files

Use **Ctrl+P** to jump to a file across the open folders and **Ctrl+Shift+F** to search all of them.

Create, rename, copy, move and recycle files or folders from the explorer. Dropping a file from the desktop copies it into the highlighted folder. Dragging within a folder tree moves the item. A drag between roots defaults to a copy. A name collision leaves the existing file intact.

## Terminals and layout

Files and terminals share a tab strip. Drop a tab on another group to join it, or on an edge to split the work area. Drag a divider to resize it. A terminal can sit below the editor, beside it or take the whole work area. Hiding or moving it leaves the shell running.

Choose **Open Terminal Here** on a trusted folder to start a shell there. Each terminal has its own working directory and scrollback. A running shell has your operating system permissions. Run any installed CLI directly. Closing the application ends its terminal sessions. Reopening a workspace never replays commands.

**Reopen Last Workspace** brings back the folders, saved files and layout.

## Review changes

Select a repository to see its branch, changed files and diffs. Stage or unstage files, commit the index, fetch, pull with fast-forward only or push to the displayed remote. Each action applies to one repository.

For a GitHub remote, open the repository, pull requests or branch comparison in the browser. Git uses the credentials you already configured. Editing and terminals work independently of GitHub.
