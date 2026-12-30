# HomeDrop

Share files, links and text between devices on your home network. Drop a photo into the browser on your laptop and download it on your desktop, or paste a snippet on one computer and copy it on the other.

One computer runs HomeDrop and stores the shared inbox. This computer is the **host**. Every device, including the host, uses the same browser page to send and receive items. Only the host needs Rust.

> **Use HomeDrop only on a trusted private network.** HTTP sends the access code and your content without encryption. Anyone who can reach the host and has the code can read, add and remove items. Keep the code private and never forward port 8787 on your router.

## 1. Set up one host

Choose a Windows, Linux or macOS computer that can stay awake while you share. Connect your devices to the same home network over Wi-Fi or Ethernet.

1. Install [Rust and Cargo](https://rustup.rs/) on the host. Follow the installer prompts for any build tools, then reopen your terminal.
2. [Download the ZIP](https://github.com/ssenoga/home-file-transfer/archive/refs/heads/main.zip), extract it and open a terminal in the folder containing `Cargo.toml`.

If you prefer Git, use these commands instead of downloading the ZIP.

```sh
git clone https://github.com/ssenoga/home-file-transfer.git
cd home-file-transfer
```

## 2. Start HomeDrop on the host

Run the commands for your operating system. The first build needs internet access to download dependencies and may take a few minutes.

### Windows · PowerShell

HomeDrop uses the `HOME` environment variable to locate its storage folder. Set it in the current PowerShell window each time you start a new session.

```powershell
$env:HOME = $env:USERPROFILE
cargo run --locked
```

### Linux and macOS · Terminal

```sh
cargo run --locked
```

On macOS, you can also double-click `HomeDrop.command` in the project folder.

## 3. Join the inbox from both devices

1. Look in the host terminal for a web address and a 10-character access code. Leave the terminal open.
2. Open the **exact address printed by the host**, including `http://` and `:8787`, in a browser on each device. The other device needs no installation.
3. Enter the **same code** on both devices and select **Connect**. Either device can send first.

## Share files and text

| To do this | On either device |
| --- | --- |
| Send files | Drag files onto **Drop files here** or click to choose one or more files. |
| Receive a file | Select **Download** beside the file in the shared inbox. |
| Send text or a link | Paste it into the text box and select **Send text**. |
| Receive text | Select **Copy text** and paste it where you need it. |
| Clean up | Select **Remove** to delete the shared copy for everyone. Originals and downloaded copies stay on their devices. |

The inbox refreshes every 2.5 seconds while the page is visible. Each file can be up to 8 GiB, with a filename of up to 216 UTF-8 bytes. Each text entry can be up to 1 MiB.

## Stop, restart and manage storage

Press **Ctrl+C** in the host terminal to stop sharing. Repeat step 2 to start again. Shared items stay on the host until you remove them, so keep an eye on free disk space.

| Host | Storage folder |
| --- | --- |
| Windows with the PowerShell setup above | `%USERPROFILE%\.home-file-transfer` |
| Linux or macOS | `~/.home-file-transfer` |

To revoke access, stop HomeDrop, delete only the file named `code` inside the storage folder and restart. Enter the new code on each device you want to reconnect.

## Troubleshooting

- **The other device cannot connect.** Check that the host is awake and the server is running. Guest Wi-Fi may block connections between devices. Allow incoming TCP connections on port 8787 from your private network in the host firewall.
- **The address changed or looks wrong.** Restart HomeDrop after changing networks. A VPN can affect which private IPv4 address HomeDrop selects. Use the newly printed address on both devices and update any bookmarks.
- **The terminal cannot find Cargo.** Reopen the terminal after installing Rust and check that `cargo --version` works. Return to the folder containing `Cargo.toml` before starting HomeDrop.
