# Work with files in shares

Logged-in users can view, add, and move files in shares from a browser. This works the same from a phone.
What you can do depends on your permission for each share (→ [Add shares](04-shares.md)). Administrators can do everything.

## Open a share

1. Log in, then select a share in the “Shares” section below the list on Home.

   For read-only and add-only shares, the right end of the row shows what you can do in that share (“Read only” or “Add only”; only the icon on a phone).

2. Select a folder to go into it. Select an item in “Home / Shares / share name / …” at the top to go back.

Select a file to open it in place, just like in folder content (→ [View files](08-viewing.md)).

When you open a folder listed on Home (→ [Register content](06-register-content.md)), the same actions as on the share screen appear if it is a place in a share where you can make changes, except “List on Home”.

### When a folder contains symbolic links

A symbolic link to another place appears with an arrow on its icon. Select it to go to the share that contains the destination.

<!-- os: windows -->
Junctions appear the same way.
<!-- /os -->

“Can't be opened” appears when:

- the destination is not in any share, or is in one you can't see
- the destination no longer exists, or is on a NAS or drive that isn't connected

You can't rename, move, copy, or delete a symbolic link itself on the share screen. Do that on the computer running WebLAV.

## Work with several items at once

You can select several folders and files, then move, copy, download, or delete them together.

1. Select “Select” above the list.
2. Select rows to choose them. Select a row again to clear it. “Select all” chooses everything you can see.
3. Select “Move...”, “Copy...”, “Download”, or “Delete...”. On a phone, these appear at the bottom of the screen.

Only the actions you can use appear. To stop choosing, select “Done”.

While the list is filtered by name, only the items you can see are included.

## Download

Select “⋮” on the row, then choose “Download”. You can do this in any share you can see.

A folder, or several items chosen together, is downloaded as one zip file. Symbolic links and items that do not appear in the list are left out.

## Upload files

You can do this in shares with “Add only” or “Full access”.

1. Open the folder to put the files in, select “⋮” to the right of the heading, then choose “Upload...”.
2. Select the area to choose files, or drop them there. You can choose any number of files. On a phone, you can also choose from your photos.
3. Select “Upload”.

On a computer, you can also drop files straight onto the list of the open folder. The upload dialog opens with them selected.

Progress appears for each file. If you select “Stop” partway, files already sent are kept. If a file fails, the reason appears. Select “Retry” to send only the failed files again.

- If a file with the same name exists, the new file is not overwritten but saved with a number, such as `photo (1).jpg`. The saved name is shown.
- If a photo's contents do not match its extension (for example, an iPhone photo arrives as JPEG with a `.HEIC` name), the extension is corrected when it is saved.
- If you upload from a folder listed on Home and the file doesn't match its patterns, the file is saved but doesn't appear in that list. The file's row says so.
- If an administrator has set an upload limit, larger files cannot be sent (→ [Maintain WebLAV](10-maintenance.md)).

## Create a new folder

1. Select “⋮” to the right of the heading, then choose “New folder...”.
2. Enter a name, then select “Create”.

Names that contain `/` or `\`, and names that match “Hidden items” in Site settings or the share's “Hidden items” (by default, names that start with a dot), cannot be used.

<!-- os: windows -->
When WebLAV runs on Windows, characters and names not allowed on Windows cannot be used either.
<!-- /os -->

## Rename

You can do this in shares with “Full access”.

1. Select “⋮” on the row, then choose “Rename...”.
2. Enter a name, then select “Rename”.

A share itself, and folders that contain another share or WebLAV's data, cannot be renamed.

## Move or copy

You can move in shares with “Full access”, and copy from any share you can see. The destination must be a share with “Add only” or “Full access”.

1. Select “⋮” on the row, then choose “Move...” or “Copy...”.
2. Browse from a share to the destination folder, then select “Move here” or “Copy here”.
3. If an item with the same name exists at the destination, choose what to do.
   - “Overwrite”: Once the new item is ready, moves the existing item to the trash and puts the new one in its place. Available only when the destination is a share with “Full access”.
   - “Add a number”: Saves it with a numbered name.
   - “Skip”: Does not put it there.

   When you chose several items, the same choice applies to every item with the same name.

> **In places with no trash, overwritten items cannot be restored.**
>
> NAS and network drives, for example, have no trash. In that case, the confirmation screen says so.

Even where there is a trash, WebLAV stops instead of overwriting a file that is too large for the trash. If you do want to replace it, delete the existing file first, then try again.

If what you are overwriting, or something inside it, is listed on Home, it appears on the confirmation screen. Overwriting makes that content show different files or stop opening.

A share itself, and folders that contain another share or WebLAV's data, cannot be moved or overwritten. Folders that contain WebLAV's data cannot be copied either.

## Delete

You can do this in shares with “Full access”.

1. Select “⋮” on the row, then choose “Delete...”.
2. Read the confirmation screen, then select “Delete”.

> **“Delete” in a share deletes the files on the computer.**
>
> Usually they are moved to the computer's trash, so you can restore them from there. In places with no trash, such as a NAS or a network drive, they are deleted permanently and cannot be restored. When the confirmation screen says it “can't be undone”, check carefully before you select it.

If something you are deleting is listed on Home, it appears on the confirmation screen. After deleting, that content can no longer be opened (restoring it from the trash makes it open again).

A share itself, and folders that contain another share or WebLAV's data, cannot be deleted.

## Long-running tasks

When moving, copying, or deleting does not finish right away, its progress appears at the bottom right of the screen. It continues even if you go to another page. Select “Stop” to stop it. What was already done stays as it is. If you stop a deletion in a place with no trash, files already deleted cannot be restored. If you stop during an overwrite before the replacement happens, the existing item stays as it is.

Quitting WebLAV stops any task in progress.

## List on Home

This shows a folder or file in a share on Home as a shortcut. You can do this in any share you can see.

1. Select “⋮” on the folder or file row, then choose “List on Home...”.
2. Choose the visibility, then select “List”.

The title is the folder or file name. To change it, open the edit page with “Edit” in the “⋮” at the right end of the row on Home (→ [Register content](06-register-content.md)).

If a place has hidden content and its creator or an admin lists it, that content comes back with the visibility chosen instead of a new one being created. Its title and its patterns for what to show stay the same. Content inside a hidden group is taken out of the group and shown on Home. In both cases, the screen where you choose the visibility says so. When someone who is neither its creator nor an admin lists it, or an admin lists someone else's content as “Creator only”, it becomes separate content.

Items listed on Home show “Listed”. When you open a listed folder, “Listed on Home as “title”” appears below the heading.

## Renaming in shares

Items you rename or move on the share screens keep their place in the library list. Items you rename or move outside WebLAV join the list as new files the next time the folder is read.

What a folder listed on Home shows depends on matching names and locations against its patterns, so renaming or moving an item matches it again (→ [Register content](06-register-content.md)).

Shortcuts listed on Home follow what they point to when you rename or move it on the share screens. They do not follow items you rename or move outside WebLAV, and can no longer be opened. Choose the location again on the edit page.

## Activity records

Adding, moving, and deleting in shares are recorded with who did it and when, and administrators can see the records (→ [Maintain WebLAV](10-maintenance.md)).
