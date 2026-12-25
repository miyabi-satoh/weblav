# Advanced settings

## Write the configuration file (config.toml)

Create `config.toml` at the settings location (→ [Maintain WebLAV](10-maintenance.md)) and add settings to it.
If you have saved the “Server” section in Site settings, the file already exists, so add to it. Do not write the same section heading, such as `[server]`, twice.
After saving, restart WebLAV.

If saving Site settings shows “The settings file (config.toml) cannot be read.”, what you wrote has a mistake (an unclosed quote, the same section heading written twice, and so on). Fix `config.toml`, then save again.

<!-- os: windows -->
- **Windows**: Write it in Notepad, then save it as `config.toml` at the settings location with “All Files” selected as the file type.
<!-- /os -->

<!-- os: macos -->
- **macOS**: Enter the following in Terminal to open it in TextEdit.

  ```
  cd ~/Library/Containers/com.amiiby.weblav/Data/Library/Application\ Support/com.amiiby.weblav && touch config.toml && open -e config.toml
  ```

  TextEdit can turn a typed `"` into a curly quote, which prevents WebLAV from starting, so copy and paste the examples from this page.
<!-- /os -->

<!-- os: linux -->
- **Ubuntu**: Enter the following in Terminal to open it in Text Editor.

  ```
  mkdir -p ~/.config/weblav && touch ~/.config/weblav/config.toml && xdg-open ~/.config/weblav/config.toml
  ```
<!-- /os -->

## Configuration reference

Items you do not write use their default values.

| Section | Item | Default | Meaning |
|---|---|---|---|
| `[server]` | `bind` | `"0.0.0.0"` | The address to listen on. Set it to `"127.0.0.1"` to allow connections only from the computer running WebLAV. |
| | `port` | `8370` | The port to listen on. |
| `[log]` | `filter` | `"info"` | Log detail. Set to `"debug"` for more detail. |
| | `output` | `"file"` | Where logs go. `"file"` writes files; `"stdout"` writes to the screen when starting from a terminal. |
| `[session]` | `secret` | `""` | The key used to sign logins. It is generated automatically when blank. Usually, do not write this. |
| | `secure_cookie` | `false` | Set to `true` when using HTTPS (→ “Use HTTPS” below). |
| | `expiry_days` | `14` | Days to stay logged in. 0 means no time limit. |
| `[upload]` | `max_size_mb` | none (no limit) | Maximum size in MB of each file uploaded to a share. No limit when omitted or 0. |
| `[tray]` | `open_window_on_launch` | `true` | Open the WebLAV window when WebLAV starts. It does not open on an automatic start, even when set to `true`. |
| | `language` | `"system"` | Language of the WebLAV icon menu. `"system"` follows the OS. `"ja"` or `"en"` fixes it. |
| | `on_close` | `"ask"` | What happens when you close the WebLAV window. `"ask"` asks whether to quit, `"keep"` keeps WebLAV running, and `"quit"` quits it. |

- You can also change `port`, `expiry_days`, `max_size_mb`, `language`, and `on_close` in Site settings in the admin pages. `language` and `on_close` appear only in the WebLAV window.
- Even if you turn on “Detailed logs” in the pages, it returns to the `filter` value after WebLAV restarts.
- A typo in `secret` prevents WebLAV from starting. Changing it logs everyone out.

## Use HTTPS

Run a reverse proxy such as nginx or Caddy on the same computer as WebLAV. Let it receive HTTPS traffic and pass it to WebLAV.

1. Write the following in `config.toml`.

   ```
   [server]
   bind = "127.0.0.1"

   [session]
   secure_cookie = true
   ```

2. Make the proxy pass `X-Forwarded-For`. Add these two lines in nginx; Caddy does not need them.

   ```
   proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
   proxy_set_header Host $host;
   ```

**If you forget step 2, someone who knows an administrator password can also add “Shares” from other devices on the network.**

To add “Shares”, use the WebLAV window on the computer running WebLAV.
