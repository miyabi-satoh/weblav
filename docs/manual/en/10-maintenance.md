# Maintain WebLAV

## Start and quit

<!-- os: windows -->
- Start: Open WebLAV from the Start menu.
<!-- /os -->
<!-- os: macos -->
- Start: Open WebLAV from the Applications folder.
<!-- /os -->
<!-- os: linux -->
- Start: Open WebLAV from the applications list.
<!-- /os -->
- Restart: Select your username at the top right, then choose “Restart WebLAV” (shown only in the WebLAV window).
- Quit: Select your username at the top right, then choose “Quit WebLAV” (shown only in the WebLAV window).
- WebLAV keeps running after you close the window. Start WebLAV again to open the window.
<!-- os: windows -->
- Icon menu: You can also open the window, restart, quit, and more from the WebLAV icon in the system tray.
<!-- /os -->
<!-- os: macos -->
- Icon menu: You can also open the window, restart, quit, and more from the WebLAV icon in the menu bar.
<!-- /os -->
<!-- os: linux -->
- Icon menu: On desktops that show the WebLAV icon in the tray, you can also open the window, restart, quit, and more from there.
<!-- /os -->

WebLAV runs only while you are signed in to the computer.

## Change site settings

Change these on the “Site settings” tab in the admin pages.

![The Site settings tab](images/settings-page.webp)

- This computer: Shown only in the WebLAV window. Changes take effect right away.

<!-- os: windows -->
  - Start at sign-in: Starts WebLAV automatically when you sign in to the computer.
<!-- /os -->
<!-- os: macos linux -->
  - Start at login: Starts WebLAV automatically when you log in to the computer.
<!-- /os -->
  - Menu language: The language of the WebLAV icon menu and WebLAV's confirmation dialogs. “System” follows the OS display language. Choose the language of the pages separately with the globe icon at the top right.

- Home page: The site name and home heading. Leave them blank to hide them.

  ![The Home page section in Site settings](images/settings-home.webp)

- Passwords: The minimum length for new passwords. The default is 8 characters. It applies when you add a user, reset a password, change your password on the account page, or reset it with a recovery code. Existing passwords that are shorter still work for logging in.

- Server: The port, upload limit, and how long to stay logged in (days). Changes take effect as soon as you save. After you change the port, the old address stops working the next time WebLAV starts.
  The upload limit is the maximum size of each file uploaded to a share. The default is 0 (no limit). If you enter a number of MB, larger files cannot be uploaded. “Stay logged in for” counts days since the last use. If you shorten it, devices that have been unused for longer than that are logged out right away. If you set it to 0, you stay logged in with no time limit.
  A setting you changed shows “Reset to default”. Select it, then save, to go back to the original value.

  ![The Server section in Site settings](images/settings-server.webp)

- Hidden items: What never appears on any page in any share. By default, names that start with a dot and files and folders that the OS or a NAS creates (`Thumbs.db`, `@eaDir`, and so on) are hidden. For “Name patterns”, select “Edit...”, write one pattern per line, then select “Save”. Patterns match names (→ [Write patterns](15-patterns.md)). If they differ from the default, “Reset to default” appears there. Select it, then save, to go back to the original value. To hide items in a single share, use that share's “Hidden items” (→ [Add shares](04-shares.md)).
  You can change these only in the WebLAV window, on the computer running WebLAV.

- Logs: Use “Detailed logs” when looking into a problem. It turns off when WebLAV restarts. Use “Download logs” to save up to 14 days of logs in one file.

  ![The Logs section in Site settings](images/settings-log.webp)

## Check activity

Logging in and out, and changes to content, users, shares, and settings, are recorded with who did it and when. Failed logins are recorded too. Viewing and automatic tasks (such as scheduled rescans) are not recorded.

The records are listed newest first on the “Activity” tab in the admin pages. You can narrow them down by “Type” and “User”. Edits show the changed items with their values before and after (long text such as descriptions and patterns shows only the item name). When several files or folders in a share were moved, copied, or deleted together, select the line with the number of items to see each name. The IP address of the device used is recorded too. Select “Load more” to show older ones. Records are deleted after one year.

## Back up and restore

1. Select the “Site settings” tab in the admin pages.

   ![The Site settings tab](images/settings-page.webp)

2. In “Backup”, select “Download a backup” to make one, or “Restore from a backup...” to restore one.

   ![The Backup section in Site settings](images/maintenance-backup.webp)

A backup contains content, users, the activity records, and Site settings. Files inside shares are not included.

<!-- os: windows -->
Of the Site settings, “Start at sign-in” and “Detailed logs” are not included.
<!-- /os -->
<!-- os: macos linux -->
Of the Site settings, “Start at login” and “Detailed logs” are not included.
<!-- /os -->

The port is restored too. If it differs from the current one, the confirmation before restoring shows the new address. If another app is using that port, WebLAV keeps running on the current port and tells you so. Once the other app stops using the port, restart WebLAV to go back to the port in the backup.

Settings you wrote by hand in `config.toml` (→ [Advanced settings](14-advanced.md)) are not included, except `port`, `expiry_days`, `max_size_mb`, and `language`. If you have written any, keep a separate copy of `config.toml`.

<!-- os: macos -->
If you restore on a different Mac, or on the same Mac after the WebLAV data has been deleted, permission to read the shared folders is not restored, so choose the same folder again for each share. The steps are the same as in “Choose the location again after moving the folder” in [Add shares](04-shares.md).
<!-- /os -->

## Update

<!-- os: windows -->
- **Windows**: Microsoft Store updates WebLAV automatically.
<!-- /os -->
<!-- os: macos -->
- **macOS**: The App Store updates WebLAV automatically.
<!-- /os -->
<!-- os: linux -->
- **Ubuntu**: Updates arrive with your other apps in Software Updater.
- **Arch Linux**: Update it with your other packages using an AUR helper such as `yay` (`yay -Syu`).
<!-- /os -->

Settings and data are kept.

When an update changes how data is stored, WebLAV first saves your data as `weblav-before-update.zip` in the data location (→ “Where settings and data are stored” below). Only the latest copy is kept. If content or settings are wrong after an update, you can go back as follows.

1. Copy `weblav-before-update.zip` to another location, because a later update may replace it.
2. In “Back up and restore” above, select “Restore from a backup...” and choose the file you copied.

Changes made after the update are lost. If the problem comes back after restoring, keep the copied file and restore it again after the next update.

## Check the version

The version appears under “About WebLAV” at the bottom of the “Site settings” tab in the admin pages. When contacting us, include the number in parentheses as well.

## Uninstall

<!-- os: windows -->
- **Windows**: Uninstall WebLAV from Settings > Apps.
<!-- /os -->
<!-- os: macos -->
- **macOS**: Turn off “Start at Login” (on macOS 12 or earlier, remove WebLAV from Login Items), quit WebLAV, then move `WebLAV.app` to the Trash.
<!-- /os -->
<!-- os: linux -->
- **Ubuntu**: Turn off “Start at Login”, quit WebLAV, then enter `sudo apt remove weblav` in Terminal.
- **Arch Linux**: Turn off “Start at Login”, quit WebLAV, then enter `sudo pacman -R weblav-bin` in Terminal.
<!-- /os -->

Files inside shares are not deleted.

<!-- os: windows -->
**On Windows, settings and data are also deleted, including users and registered content.** If you will reinstall and continue using WebLAV, first make a backup as described in “Back up and restore” above. If you wrote settings by hand in `config.toml`, copy that file too.
<!-- /os -->

## Where settings and data are stored

<!-- os: windows -->
| OS | Settings | Data |
|---|---|---|
| Windows | `%LOCALAPPDATA%\Packages\amiiby.WebLAV_tv82n7df3ay6j\LocalCache\Roaming\amiiby\weblav\config` | `%LOCALAPPDATA%\Packages\amiiby.WebLAV_tv82n7df3ay6j\LocalCache\Local\amiiby\weblav\data` |
<!-- /os -->

<!-- os: macos -->
| OS | Settings | Data |
|---|---|---|
| macOS | `~/Library/Containers/com.amiiby.weblav/Data/Library/Application Support/com.amiiby.weblav` | Same as settings |
<!-- /os -->

<!-- os: linux -->
| OS | Settings | Data |
|---|---|---|
| Ubuntu | `~/.config/weblav` | `~/.local/share/weblav` |
<!-- /os -->

<!-- os: windows linux -->
Set the `WEBLAV_HOME` environment variable to store everything together in that location.
<!-- /os -->
