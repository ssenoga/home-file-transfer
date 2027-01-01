# HomeDrop

[Website and interactive demo](https://ssenoga.github.io/home-file-transfer/) · [Downloads](https://github.com/ssenoga/home-file-transfer/releases/latest) · [Contributing](CONTRIBUTING.md)

Share files, links and text between devices on your home network. Drop a photo into the browser on your laptop and download it on your desktop, or paste a snippet on one computer and copy it on the other.

One computer runs HomeDrop and stores the shared inbox. This computer is the **host**. Every device, including the host, uses the same browser page to send and receive items. Only the host needs HomeDrop. Install the desktop app on another computer too if you want it to find nearby hosts automatically.

**Upgrading from HTTP?** Restart the host and update bookmarks to the printed `https://` address. Existing shared files stay in place. Consider rotating your old code using the instructions below.

> Use a trusted private network. HTTPS encrypts transfers. Verify the host certificate before joining. Full access allows reading, adding and removing items. Keep the code and QR private. Never forward port 8787 on your router.

![Sample inbox with image thumbnails, documents and a note](docs/inbox.png)

Sample photography from [Unsplash](https://unsplash.com/license).

## 1. Start one host

Choose a computer that can stay awake. Connect your devices to the same home network over Wi-Fi or Ethernet.

### Download an installer

Get the [latest release](https://github.com/ssenoga/home-file-transfer/releases/latest) on the host. These community builds are unsigned and macOS packages are not notarized. If your operating system blocks a package, use the source instructions below. Compare the file's SHA-256 hash with the release checksums to check for download corruption.

| Platform | Install and start |
| --- | --- |
| Windows x64 | Run the setup EXE and open HomeDrop from the Start menu. |
| macOS, Intel or Apple silicon | Install the PKG and open HomeDrop in Applications. |
| Ubuntu 22.04+ or Debian 12+, x86-64 | In the download directory, run `sudo apt install ./HomeDrop-Linux-amd64.deb`, then open HomeDrop in your applications menu. |

Open HomeDrop on the computer you want to host from. Choose **Start an inbox**. Keep the desktop window running while sharing. Select **Show** to reveal the access code or **Copy code** to copy it. Choose **Open inbox** to use your browser for transfers.

On another computer, launch HomeDrop and select **Join** under **Nearby inboxes**. Only start a new inbox if you want a separate collection of files. If the list stays empty, open the host's HTTPS link directly in a browser. No desktop app is required on receiving devices.

### Build from source instead

1. Install [Rust and Cargo](https://rustup.rs/) on the host. Follow the installer prompts for any build tools, then reopen your terminal.
2. [Download the ZIP](https://github.com/ssenoga/home-file-transfer/archive/refs/heads/main.zip), extract it and open a terminal in the folder containing `Cargo.toml`.

If you prefer Git, use these commands instead of downloading the ZIP.

```sh
git clone https://github.com/ssenoga/home-file-transfer.git
cd home-file-transfer
```

#### Run from the project folder

The first build needs internet access to download dependencies and may take a few minutes.

In Windows PowerShell, Linux Terminal or macOS Terminal, run the same command.

```sh
cargo run --locked -- --desktop
```

For terminal hosting on Linux and macOS, use `cargo run --locked` or the installed `homedrop` command. On macOS you can also double-click `HomeDrop.command` in the project folder. Pass `--desktop --host` to start the desktop app with hosting enabled immediately.

For always-on hosting, see [Linux, Raspberry Pi and NAS setup](SERVER.md). The server-only build omits the desktop interface. When output goes to a pipe or service log, HomeDrop keeps the access code in the private data directory and prints only its location.

## 2. Join the inbox

1. Look in the host window or terminal for a web address and a 10-character access code. Keep the host running.
2. Open the **exact address printed by the host**, including `https://` and `:8787`, in a browser on each device. The other device needs no installation.
3. HomeDrop creates a self-signed certificate for each host IP. If your browser warns, inspect the certificate details and compare its full SHA-256 fingerprint with the one in the host window or terminal. Stop if you cannot verify a match. The certificate can change when the IP changes.
4. Enter the **same code** on both devices and select **Connect**. On the development branch, give the browser an optional name and approve new connections in the desktop host window.

### Pair with a camera

Select **Pair a device** in a browser with full access. Scan the QR code on another device and verify the certificate as above. On the development branch, choose **Join verified host** only after the fingerprints match. Each QR works once for two minutes. Generating another invalidates the previous one. Closing the dialog hides the code but does not revoke it. If scanning fails, use the address and access code.

## Remember or revoke a browser

Open **Device settings** beside **Pair a device** to see the eight-character browser ID, manage alerts or sign out. On a private computer, select **Remember browser** and give it a name to keep access for 30 days at the same host address. Temporary sessions expire after 24 hours or when the host restarts. Choose **Sign out** to forget this browser immediately.

In the host desktop window, open **Manage devices**. Match the ID, select **Revoke**, then **Confirm revoke**. HomeDrop rejects future requests from that session, changes the shared access code and invalidates the regular pairing QR. Other sessions stay connected. Use **Show** to see the new code. Revocation cannot erase previously received copies. If a computer has multiple browser profiles, revoke each affected ID.

### Device management on the development branch

In the desktop host window, open **Manage devices**. For a new code or pairing request, compare the eight-character ID on the waiting screen, choose permissions and select **Approve** or **Deny** within five minutes. Browser names are self-chosen. Check the ID even when you recognize the name. Terminal hosting still accepts the code or pairing QR immediately with full access. Use `--desktop --host` for approval and guest controls.

- **Browse** shows filenames, captions, sender labels, sizes and timestamps. Switch it off to allow uploads alone or pause all access.
- **Upload** allows sending files and notes. Upload-only sessions send files individually without pause or resume.
- **Download** adds file contents, media and document previews, note text, full-note search and ZIP downloads.
- **Delete** allows removal, recovery and permanent deletion. Both Download and Delete require Browse.

Adjust permissions at any time. Remembered browsers keep their permissions across restarts. Changes apply to future requests. **Online** means an authenticated request arrived within the last 15 seconds. Background tabs may appear offline. **Access history** shows up to 100 recent events since hosting started. New items retain the sender’s name and browser ID at upload time. HomeDrop does not collect system hostnames for these labels.

### Invite a guest

Under **Manage devices → Upload-only guest QR**, set a total allowance in MiB and a lifetime in minutes, then choose **Create new QR**. The defaults are 100 MiB and 15 minutes. Verify the certificate before joining. Each QR works once and grants upload access immediately. The deadline starts at creation and includes upload time. Creating a replacement cancels the unused invitation. Use **Cancel invitation** before scanning or **Revoke** beside a connected guest afterward. Guest revocation leaves the shared access code unchanged.

The [guest upload page](docs/guest-upload.png) shows the remaining allowance and deadline. Guests cannot browse the inbox, retrieve uploads, delete items, remember a session or pair another browser. Restarting the host ends guest access. Completed uploads stay in the inbox.

### Personal delivery on the development branch

Choose **Send to** in Quick share before sending a file, folder, photo or note. **Everyone** is the default shared inbox. For a personal transfer, choose an approved browser with Browse and Download permissions. Check its eight-character ID with the recipient, especially when two names match. Guests can upload to Everyone only.

Only the sending and receiving browser sessions can access a personal copy through HomeDrop, including in search, previews and Recently deleted. Their host permissions still apply. The host stores the content locally and can read it on disk. Personal delivery does not provide end-to-end encryption.

- **Offline recipients** can return in the same session. Remember both browsers before restarting the host. A new login with the same name cannot retrieve the old transfer. Personal copies expire within 24 hours of upload, including after confirmation or restore. A one-hour note expires sooner. Revoking a session blocks its access immediately.
- **Transfer history** beside storage usage shows active uploads and items still in your inbox. Resumable file uploads show speed and estimated time remaining after a block completes. Select **Resume** or **Retry** after an interruption. Across reloads, choose the same recipient and reselect the same file in the original browser session.
- **On host** means the host has stored the copy. Once the recipient has received the item, they can open its status and choose **Confirm receipt**. The sender sees the confirmation time. This is a manual acknowledgment. HomeDrop cannot verify that a file was saved to disk.

[View a sample transfer history](docs/personal-delivery.png)

## Desktop controls on the development branch

Use the HomeDrop icon in the macOS menu bar or the Windows or Linux system tray to **Minimize**, **Show HomeDrop** or **Quit HomeDrop**. Minimizing keeps the host running. Quitting or closing the window stops sharing. If your Linux desktop does not display tray icons, use the window controls.

Choose **English** or **Kiswahili** in the desktop window. HomeDrop saves that choice on this computer. The web inbox follows each browser’s preferred language and uses English when Swahili is not selected. Some diagnostic messages and activity records remain in English. Shared content and device names are never translated.

### Verified installer updates

Automatic checks are off by default. Install a recent [GitHub CLI](https://cli.github.com/) with attestation support and sign in with `gh auth login` to use this feature. Under **Software updates**, choose **Check for updates** once or enable checks on startup and every 24 hours while the desktop app is running. This contacts GitHub over the internet. Sharing on the local network does not require GitHub access.

HomeDrop downloads a newer stable installer for your platform and verifies its [GitHub build attestation](https://docs.github.com/en/actions/how-tos/secure-your-work/use-artifact-attestations/use-artifact-attestations) against this repository, the installer workflow and the release tag. A missing or invalid attestation blocks the update. Verified installers are saved under `~/.home-file-transfer/updates` and open in the system installer. Wait for transfers to finish before approving installation. Operating system signing and approval requirements still apply.

### Automatic folders and photo backups

Start an inbox and open **Automatic folders** in the desktop host window. Enter one absolute path per line and select **Save folders**. Each list starts empty.

- **Share all files with everyone** copies new and changed files into the shared inbox with the sender **Host**. Everyone with inbox access can see these copies. Choose a dedicated folder containing only files you intend to share.
- **Back up photos privately on this computer** copies photos into the host’s private `photos` directory, grouped by the source file’s UTC modification date. These copies stay outside the web inbox. They count toward the storage limit. Inbox cleanup does not remove them.

HomeDrop scans subfolders at startup and about once a minute. It uses SHA-256 to skip duplicate content within each list, including renamed copies. It never writes to the source folders. Removing a source file leaves the imported copy intact. Deleting an automatically shared copy from the inbox prevents the same content from returning on the next scan.

Clear a list and save to stop future imports. See [server folder settings](SERVER.md#automatic-folders) for supported formats, recovery and setup on a headless host.

## Optional startup and alerts

- **Start hosting at login** — Check **Open HomeDrop and host this inbox at login** in the desktop window. This applies to your user account. Enable it only on a computer that stays on trusted networks. Uncheck it before moving or uninstalling HomeDrop. If the network is unavailable at login, connect and choose **Start an inbox**.
- **Desktop alerts** — In a supported desktop browser, select **Enable alerts** and allow notifications. Leave that tab open. Alerts omit filenames and message text, and skip uploads sent from the same tab. Background tabs may receive alerts late. Select **Disable alerts**, reload the tab or sign out to stop them.

Both features start off. Startup uses your desktop session, so you do not need to leave a terminal open.

## Share files and text

### On the development branch

Quick share stays visible beside the inbox as you scroll on desktop. On smaller screens it scrolls with the page.

- **Open Notes** for shared clipboard history. Only text and links someone sends to the inbox appear here. Choose **Paste** to review clipboard text, then **Send text** to share it with the selected destination. Search, copy or pin entries from Notes.
- **Delete after** applies to the next text you send. Choose one hour, one day or one week. The selector resets to **Host default** after sending. With the default, only the host's optional cleanup schedule applies. A shorter host limit takes precedence.
- **Search full notes** in All or Notes. Filenames and previews filter immediately. After a short pause, the host checks longer notes and returns matching IDs. Open a note to jump to the first highlighted match. Search skips file contents and Recently deleted. If the host search fails, you can still search filenames and previews.
- **Pin a file, link or note** with the pushpin beside its actions. Select it again to unpin. Pins appear first in this browser profile at the same host address, including in search results. Pinning a file inside a bundle moves the bundle up and puts that file first inside it. Pins do not prevent deletion or scheduled cleanup.
- **Send a bundle** by choosing or dropping several files together. Add an optional caption and select **Send files**. In **All** with newest first, expand the card to see the files or choose **Download all** for a ZIP up to 256 MiB. Search, filters and other sort orders show individual files. Folders still upload as a single ZIP.
- Files appear as they finish uploading. A bundle becomes a card once it has two files in the inbox. **Resume** in the same tab keeps the group and caption. Selecting files again after a reload starts a new group.
- **Take a photo** with the camera button in Quick share on a phone. Depending on your browser, this opens the camera or an image picker. Review the photo and select **Send image** or **Cancel**. Both keep your text draft. Use **Choose files** for images your browser can't preview.
- **Paste an image** with Ctrl+V or Command+V in the inbox. Review the image and choose **Send image** or **Cancel**. Your text draft stays in place. The **Paste** button in the note editor is for text.
- **Select** files across pages, then choose **Download ZIP**. The browser prepares one archive for up to 256 MiB of selected files. Duplicate names get a numeric prefix. If someone removes a selected file, the selection summary shows how many were removed. Download larger files individually.
- **New** marks arrivals since the last visit in this browser. When you are further down the page, selecting files or filtering, choose **Show new items** to return to the latest items. The browser saves the latest item timestamp locally.

### Sharing basics

| To do this | On either device |
| --- | --- |
| Send files | Drag files onto **Drop files here** or click to choose one or more files. |
| Send a folder | Choose **Folder** and select a folder. Nested file paths are preserved. The browser omits empty directories. |
| Receive a file | Select the download arrow beside the file in the shared inbox. |
| Send text or a link | Paste it into the text box and select **Send text**. |
| Share clipboard text | Select **Paste**, review the draft, then press Ctrl+Enter or Command+Enter to send. If browser permissions prevent reading, paste manually. HomeDrop never reads the clipboard in the background. |
| Receive text | Select **Copy text** and paste it where you need it. |
| Clean up | Select the trash icon and confirm to remove the shared copy from the inbox for everyone. Originals and downloaded copies stay on their devices. |

Watch the progress bar for each file in a batch. Use the search box to filter filenames and text previews as you type. For longer notes, open the note to read beyond the first 320 bytes.

The inbox refreshes every 2.5 seconds while the page is visible or alerts are enabled. Each file can be up to 8 GiB, with a filename of up to 216 UTF-8 bytes. Each text entry can be up to 1 MiB.

### Install HomeDrop and share from other apps

Open the verified inbox in a supported browser. Choose **Device settings → Install HomeDrop** when offered, or use your browser’s install menu. The installed app opens this host address and still needs a connection to it.

Installation and incoming shares depend on browser and operating system support. The browser must trust the host certificate for the share worker to run. Proceeding past a self-signed certificate warning alone may leave these features unavailable. Keep using **Choose files** or paste into Quick share in that case. Never copy the host’s PEM file to a client because it contains the private key.

- On desktop, select supported photos, videos, audio, PDFs, ZIPs or text files in your file manager and choose **Open with → HomeDrop**.
- On mobile, select **Share → HomeDrop** for a file, text or a link if the installed app appears in the share sheet.
- Connect if prompted. Check the host, the listed files and any text, then choose **Everyone** or a paired device. **Send** uploads the selection. **Cancel** discards it. Shared text arrives as a separate note. Closing or reloading the window clears an unsent share.

HomeDrop follows your system’s light or dark theme. Outside input fields, press `/` to search or `N` to write a note. Use `Ctrl+Enter` or `Command+Enter` to send the note.

### Find and preview items

Use **Images** for a gallery, **Files** for all attachments or **Notes** for shared text. Search covers every page. Sort by date, size or name, and switch between grid and list views. The browser remembers the view. Each page holds up to 24 items.

Select an image for a larger view. Select **Full screen** to fill the display. The viewer shows the original pixel dimensions. Move through matching images with the arrows or your keyboard, press Escape to close, or select **Download** for the original. HomeDrop generates still previews on the host for JPEG, PNG, GIF and WebP files up to 32 MiB, 48 megapixels and 16,384 pixels per side, subject to decoder memory limits. Thumbnails are up to 420 pixels on the long side and larger previews up to 1,920. The host caches thumbnails in memory. Unsupported files remain downloadable.

Open a note or a UTF-8 TXT, Markdown, CSV or log file up to 256 KiB to read it as plain text. HTML and SVG files remain download-only.

Open an audio or video file and press **Play** to stream it from the host. Use the player controls to seek. Closing the preview stops playback. HomeDrop supports MP3, M4A, WAV, Ogg, Opus, FLAC, MP4, M4V, MOV and WebM when your browser supports the codec.

PDFs open in the browser’s built-in viewer in a separate frame with a restrictive content security policy. If the viewer is disabled, the file looks blank or playback fails, select **Download** to open the original locally.

If your session expires with an unsent draft, reconnect in the same tab to recover it. Closing or reloading the tab clears the draft. Signing out also clears it.

### Resume a transfer

Uploads use 4 MiB blocks. Choose **Pause**, then **Resume**, or reconnect after an interruption. If you closed the page or restarted the host, sign in at the same address in the same browser profile and select the unchanged file or folder again within 24 hours. HomeDrop checks the contents locally before reusing the saved position. Allow browser storage for recovery across reloads. Larger folders can take time to check. Each ZIP, including its headers, must fit the 8 GiB limit.

Completed downloads support HTTP byte ranges. Use your browser’s download manager to resume where supported. The host must still have the file and your browser must be signed in.

### Recover removed items on the development branch

After removing a file or note, select **Undo** or open **Recently deleted** beside storage usage. Browsers with delete permission can see the list, restore items or choose **Delete forever**. Recoverable items still count toward the storage limit. Permanent deletion cannot be undone.

The host keeps manually removed items for seven days by default and checks for expiry at startup and hourly. Set `HOMEDROP_TRASH_DAYS` to a positive whole number before starting the host to change this period. Shortening it can permanently delete existing recoverable items on startup.

Scheduled inbox cleanup bypasses Recently deleted. Restored files retain their original modification time, so scheduled cleanup may remove them on the next check.

Timed notes keep their original deadline through restarts, pinning, removal and restore. The host stops serving expired notes and checks for permanent deletion at startup and every minute while running. Expiry cannot erase copies already received by another device.

### Control storage use

The inbox shows the total size of shared files, notes and unfinished transfers. In the host app expand **Storage**, set a limit in whole GiB and choose **Save limit**. Zero means unlimited and is the default. The limit applies to shared data, separate from available disk space. Lowering it leaves existing items intact. To free space on the development branch, permanently delete unneeded items from **Recently deleted**. You can also increase the limit.

Unfinished transfers are hidden from the inbox and cleared on startup or hourly after 24 hours of inactivity. **Discard unfinished uploads** removes all partial copies immediately after confirmation, including active transfers. Completed items are unaffected.

## Move or protect an inbox

On the development branch, use [recovery and migration](MIGRATION.md) to plan an offline export, encrypt it with a separate recovery key, preview it and restore it into a new directory. The new host issues fresh credentials. Personal deliveries and deleted items stay on the old host. For live data at rest, select a directory on a mounted encrypted volume.

## Stop, restart and manage storage

Quit HomeDrop or press **Ctrl+C** in the host terminal to stop sharing. Start the host again as in step 1. Each restart signs out temporary browsers. Shared items stay on the host until you remove them, so keep an eye on free disk space.

| Host | Storage folder |
| --- | --- |
| Windows | `%USERPROFILE%\.home-file-transfer` |
| Linux or macOS | `~/.home-file-transfer` |

Keep the storage folder private. It includes the access code and TLS private keys. Files on disk are not encrypted by HomeDrop. To revoke **all** access, stop HomeDrop, delete only the file named `code` inside the storage folder and restart. Enter the new code on each device you want to reconnect.

## Optional automatic cleanup

Scheduled cleanup of the active inbox is **off by default**. To permanently delete shared copies older than seven days, including existing items, start the host from a terminal with the setting below. Back up any items you want to keep first. HomeDrop checks at startup and hourly, using each item's last modification time. Originals outside the inbox are unaffected.

- Linux or macOS installed version — `HOMEDROP_KEEP_DAYS=7 homedrop`
- Windows installed version in PowerShell — run `$env:HOMEDROP_KEEP_DAYS = "7"` then `& "$env:LOCALAPPDATA\Programs\HomeDrop\HomeDrop.exe"`
- From source — use `HOMEDROP_KEEP_DAYS=7 cargo run --locked` on Linux or macOS. In PowerShell set the variable as above and run `cargo run --locked`.

Use any positive whole number of days. To disable cleanup, stop the host and start it from a fresh terminal without the variable.

## Troubleshooting

- **No nearby inboxes.** Allow local network access on both computers. Discovery sends a UDP broadcast every five seconds on port 48787. Hosts respond with a fixed HomeDrop message. Discovery does not share your access code or files. Treat results as unverified until you compare the certificate fingerprint. Networks that block broadcast may still support direct HTTPS links.

- **The other device cannot connect.** Check that the host is awake and the server is running. Guest Wi-Fi may block connections between devices. Allow incoming TCP connections on port 8787 from your private network in the host firewall.
- **The address changed or looks wrong.** Restart HomeDrop after changing networks. A VPN can affect which private IPv4 address HomeDrop selects. Use the newly printed address on both devices and update any bookmarks.
- **The terminal cannot find Cargo.** Reopen the terminal after installing Rust and check that `cargo --version` works. Return to the folder containing `Cargo.toml` before starting HomeDrop.


## License

HomeDrop uses the [MIT license](LICENSE). Folder uploads use a local copy of [client-zip 2.6.0](https://github.com/Touffy/client-zip) under its [MIT license](src/vendor/client-zip.LICENSE).
