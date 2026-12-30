# HomeDrop

On this Mac, double-click HomeDrop.command or run `cargo run --locked` with Rust installed. Leave the terminal open. Open the printed HTTP address on both computers and enter the same code. Bookmark the page. If the Mac's address changes, restart HomeDrop and use the new address.

Drop files or paste text and click Send text. The other browser checks for updates every 2.5 seconds while visible. Download or copy what you need. Remove deletes the shared copy for everyone. Originals and downloaded copies stay put.

- Keep the host awake. Press Control+C in its terminal to stop. Shared copies stay in ~/.home-file-transfer until removed. Watch disk space. Each file can be up to 8 GiB with a name up to 216 UTF-8 bytes. Each note can be up to 1 MiB.
- Use only on trusted home Wi-Fi. HTTP carries the code and content unencrypted. Anyone with the code and network access can read, add or remove items. Do not forward TCP port 8787 on the router. To revoke access, stop the server, delete only ~/.home-file-transfer/code and restart.
- If the second computer cannot connect, check both devices are on the same non-guest network, allow incoming connections for home-file-transfer in the Mac firewall, and disconnect any VPN that changes the default route.
