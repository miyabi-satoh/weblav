# Troubleshooting

## Cannot open from another device

Check these in order.

1. Check that WebLAV is running and that its computer is not asleep.
2. Check that the device is on the same network as the computer running WebLAV.
   - On a smartphone, use Wi-Fi instead of mobile data.
   - Guest Wi-Fi may block connections to other devices. Use your regular Wi-Fi.
   - If you use a VPN, turn it off.
3. Check that you are opening the current address. To see it, select the share icon at the top right of the WebLAV window, then choose “Show QR code...”.

   ![The Share this page screen](images/share-qr.webp)

   If there is no share icon, `bind` in the config file is not `"0.0.0.0"`.
   - If you use HTTPS, open the HTTPS address. The share icon also appears on pages opened with that address.
   - Otherwise, set `bind` to `"0.0.0.0"` and restart WebLAV (→ [Advanced settings](14-advanced.md)).
4. If the name address (such as `http://my-pc.local:8370`) does not open, select the address on the Share this page screen and switch to the numeric address (such as `http://192.168.1.13:8370`). The QR code changes to that address too.
5. Check the settings of the computer running WebLAV.
<!-- os: windows -->
   - **Windows**: In Settings > Network & internet > the network you use, set “Network profile type” to “Private network”. On Windows 10, go to Settings > Network & Internet > Status, select “Properties” for the network you use, and select “Private”.
<!-- /os -->
<!-- os: macos -->
   - **macOS**: On macOS 13 or later, go to System Settings > Network > Firewall > Options. On macOS 12 or earlier, go to System Preferences > Security & Privacy > Firewall. Allow incoming connections for WebLAV.
<!-- /os -->
<!-- os: linux -->
   - **Ubuntu**: If you have turned on the firewall (ufw), enter `sudo ufw allow 8370/tcp` in Terminal (if the number after `:` in the address from step 3 is not 8370, use that number).
   - **Arch Linux**: If you have turned on a firewall (such as firewalld or nftables), allow connections to 8370/tcp (the number after `:` in the address from step 3).
<!-- /os -->
<!-- os: windows macos -->
   - If you use security software from another company, allow connections to WebLAV in that software.
<!-- /os -->
6. Check the device settings, if only that device or browser cannot open it.
   - **iPhone and iPad**: In Settings > Privacy & Security > Local Network, turn on the browser.
   - **Mac** (macOS 15 or later): In System Settings > Privacy & Security > Local Network, turn on the browser.
   - If your smartphone or tablet asks for “Nearby devices” permission, allow it for the browser.
7. Reconnect to Wi-Fi or restart the router.

## The port number changed

This applies when the top of the WebLAV window says something like “Port 8370 is unavailable, so WebLAV is running on 8371.” Bookmarks on other devices and QR codes you already shared won't open.
Open the current address. To see it, select the share icon at the top right, then choose “Show QR code...”.

If it changes often, change the port.

1. Select the “Site settings” tab in the admin pages.

   ![The Site settings tab](images/settings-page.webp)

2. Set “Port” to a different number, such as 8390, then select “Save”.

   ![The Port section in Site settings](images/settings-port.webp)

<!-- os: windows macos -->
3. On other devices, open the new address from the shared QR code.
<!-- /os -->
<!-- os: linux -->
3. On other devices, open the new address from the shared QR code (on Ubuntu with ufw, also allow the new number, for example with `sudo ufw allow 8390/tcp`).
<!-- /os -->

## It stops opening after a while

Set your computer so that it does not sleep.

<!-- os: windows -->
- **Windows**: Settings > System > Power
<!-- /os -->
<!-- os: macos -->
- **macOS**: On macOS 13 or later, System Settings > Energy; on macOS 12 or earlier, System Preferences > Energy Saver (Battery on a laptop for both).
<!-- /os -->
<!-- os: linux -->
- **Ubuntu**: In Settings > Power, turn off Automatic Suspend
<!-- /os -->

## “Can't reach the NAS or disk this folder is on” appears

The computer running WebLAV cannot read the NAS or external disk that the folder is on.

1. Check that the NAS or disk is turned on and connected to the same network.
2. On the computer running WebLAV, check that you can open the NAS shared folder or disk. If you are asked for a password, save it and connect.
3. Open the folder again on the viewer's screen.

A NAS that was asleep takes a moment to wake up. Wait a little, then open it again.

## Link titles and cards do not appear

On a network that needs a proxy to reach the internet, WebLAV cannot fetch titles and cards from linked sites, because it connects to them without a proxy. You can fix the title on the edit page (→ [Register content](06-register-content.md)).

<!-- os: windows -->
## The WebLAV window does not open

If a message says that WebLAV needs the Microsoft Edge WebView2 Runtime, select “OK”, install the runtime from the Microsoft page, then open WebLAV again.
<!-- /os -->

<!-- os: linux -->
## Video or audio does not play in the WebLAV window

Run this command in a terminal, then restart WebLAV.

- Ubuntu and Debian: `sudo apt install gstreamer1.0-libav`
- Arch Linux: `sudo pacman -S gst-plugins-base gst-plugins-good gst-libav`
<!-- /os -->

## WebLAV does not start

Send the logs in the `logs` folder at the data location (→ [Maintain WebLAV](10-maintenance.md)) to the person who prepared WebLAV, and ask them for help.

## Forgot the administrator password

On the computer running WebLAV, you can still manage WebLAV in the WebLAV window even if you forget the password. Set the new password in the window too.

1. On the computer running WebLAV, open the WebLAV window.
2. Look at the username at the top right.
   - If you forgot that user's password, select the username, choose “Access from other devices”, and set a new one with “Change password...”.
   - If you forgot another administrator's password, reset it under “Users” in the admin pages (→ [Manage users](09-users.md)).

Other administrators can also reset their own password if they have their recovery code (→ “Forgot your password” in [Log in and display](03-account.md)).
