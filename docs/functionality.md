# Functionality

Xvibecode is in design. The examples below describe the intended first version. See [capabilities and limitations](capabilities.md) for what you can run today.

## Work in several folders

Open a folder, then choose **Add Folder** to put another one in the same window. Each gets a heading in the explorer. If both contain `src/main.rs`, the tab and file picker show enough of each path to tell them apart. Removing a folder from the window leaves it on disk.

A new folder starts in restricted mode. You can browse, read and edit files. Opening a terminal or using Git in that folder requires a trust decision. Trusting one folder leaves the others alone. Trust controls what the editor starts. A running shell still has your operating system permissions.

## Find and edit

Use **Ctrl+P** to jump to a file across the open folders, **Ctrl+F** to find text in the current file and **Ctrl+Shift+F** to search all roots. Save with **Ctrl+S**. If another program has changed a file you are editing, keep both versions available until you choose what to do.

Create, rename, copy, move and recycle files or folders from the explorer. Dropping a file from the desktop copies it into the highlighted folder. Dragging within a folder tree moves the item. A drag between roots defaults to a copy. A name collision leaves the existing file intact.

## Arrange the window

Files and terminals share a tab strip. Drop a tab on another group to join it, or on an edge to split the work area. Drag a divider to resize it. A terminal can sit below the editor, beside it or take the whole work area. Hiding or moving it leaves the shell running.

Choose **Open Terminal Here** on a trusted folder to start a shell there. Each terminal has its own working directory and scrollback. Run any installed CLI directly. Closing the application ends its terminal sessions. Reopening a workspace never replays commands.

Switch between light and dark from the window. The editor, explorer and terminals change together without losing focus or selections. **Reopen Last Workspace** brings back the folders, saved files and layout.

## Review changes

Select a repository to see its branch, changed files and diffs. Stage or unstage files, commit the index, fetch, pull with fast-forward only or push to the displayed remote. Each action applies to one repository.

For a GitHub remote, open the repository, pull requests or branch comparison in the browser. Git uses the credentials you already configured. Editing and terminals work independently of GitHub.
