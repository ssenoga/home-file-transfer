# Always-on HomeDrop

Choose **systemd** for a Linux server or a Raspberry Pi running a 64-bit Linux distribution. Choose **Docker Compose** on a Linux server or NAS with host networking and a private writable directory. Both run the same server without a desktop. Run only one host per data directory.

Use a trusted home network. Reserve a private IPv4 address for the server and replace `192.168.1.20` below with that address. Allow TCP 8787 from your LAN only. Nearby inbox discovery uses UDP 48787 and is optional. Do not forward these ports on your router.

**Anyone with the access code can join immediately with full permissions, including deletion.** For per-device approval and guest QR controls, use the desktop host instead. Keep the data directory out of public NAS shares. It contains files, notes, remembered sessions, the access code and TLS private keys.

## Linux and Raspberry Pi with systemd

Start from the repository root with [Rust and Cargo](https://rustup.rs/) and a C compiler installed. On Debian or Raspberry Pi OS, install the compiler with `sudo apt install build-essential`. On a small Pi, add `-j 1` to the build to reduce peak memory use.

```sh
cargo build --release --locked --no-default-features
sudo install -m 755 target/release/home-file-transfer /usr/local/bin/homedrop
sudo install -m 644 packaging/homedrop.service /etc/systemd/system/homedrop.service
sudoedit /etc/homedrop.conf
```

Add the following line to the configuration file.

```ini
HOMEDROP_IP=192.168.1.20
```

Start the service and retrieve its connection details from a private terminal.

```sh
sudo systemctl daemon-reload
sudo systemctl enable --now homedrop
sudo journalctl -u homedrop -n 15 --no-pager
sudo cat /var/lib/homedrop/.home-file-transfer/code
printf '\n'
```

The unit uses a dynamic service account and a persistent [systemd state directory](https://www.freedesktop.org/software/systemd/man/latest/systemd.exec.html#StateDirectory=). Restart after changing the configuration with `sudo systemctl restart homedrop`. To stop serving and disable startup, run `sudo systemctl disable --now homedrop`.

Without systemd, run `HOMEDROP_IP=192.168.1.20 target/release/home-file-transfer` as a dedicated unprivileged user. Its data lives in that user's `~/.home-file-transfer`. An interactive terminal shows the code. Redirected output shows only its location.

## Docker Compose on Linux or a NAS

Run these commands from the repository root on the server. Use a new directory on persistent storage. On a NAS, replace `/srv/homedrop` with an absolute path on the data volume. The container runs as UID and GID 65532 and needs ownership of this directory, including permission to set its mode to 0700.

```sh
export HOMEDROP_IP=192.168.1.20
export HOMEDROP_DATA=/srv/homedrop
sudo install -d -m 700 -o 65532 -g 65532 "$HOMEDROP_DATA"
docker compose config --quiet
docker compose up -d --build
docker compose logs --tail=15 homedrop
sudo cat "$HOMEDROP_DATA/code"
printf '\n'
```

The [host network driver](https://docs.docker.com/engine/network/drivers/host/) lets HomeDrop bind directly to the selected LAN address. The same address appears in the certificate, browser URL and HTTP host check. Leave port mapping off. If the NAS cannot use host networking, use the native Linux build. Compose builds for the host architecture. The supplied setup targets x86-64 and ARM64.

Keep the two exported variables available for future Compose commands, or set them in the NAS project settings. The container restarts unless stopped. Use `docker compose down` to remove the container while retaining the bind-mounted data. To update, check out the desired version and run `docker compose up -d --build` again. Leave TTY allocation off so the code stays out of container logs.

## Connect and maintain

1. Open the exact HTTPS URL in the startup log. Compare the full SHA-256 fingerprint in the browser with the server log before accepting the certificate. Stop if they differ.
2. Enter the 10-character code from the private terminal. Send a test note and check it from a second browser.
3. Restart the service or container. Reconnect and verify the note remains. A new code or fingerprint at the same IP can indicate a missing data mount. Check that before sharing more files.

If the host cannot bind, check that the configured address belongs to this machine and that port 8787 is free. Without `HOMEDROP_IP`, HomeDrop selects the private IPv4 address on the default route. A VPN can change that choice.

For a new host, follow [the encrypted migration guide](MIGRATION.md) to exclude old credentials. Stop the service before backing up its complete private data directory. Protect the backup like the live host. To rotate access, stop hosting, remove only the `code` file, then restart. Remembered sessions tied to the old code lose access.

Scheduled cleanup is off by default. For optional retention settings, see [the cleanup instructions](README.md#optional-automatic-cleanup). Set variables in `/etc/homedrop.conf` or the Compose service's `environment` section. Scheduled cleanup permanently deletes existing items that exceed the chosen age.

## Automatic folders

The host reads `folders.json` from its private data directory. Both lists default to empty. To enable imports, create this file next to `code`. Use absolute paths as seen by the server process.

```json
{
  "share": ["/srv/outgoing"],
  "photos": ["/srv/camera"]
}
```

**Every eligible file in a share folder goes to everyone in the inbox.** Use trusted, dedicated folders. Keep the two sets of sources separate from each other and from the data directory. Do not expose the same directory under alternative paths or mount private data inside a shared source.

- **systemd** uses `/var/lib/homedrop/.home-file-transfer/folders.json`. Keep the file readable by the service. Source directories must allow the service to traverse them and read the files. The supplied unit protects home directories. For sources outside its reach, use a service drop-in with `BindReadOnlyPaths=` or choose accessible paths under `/srv`.
- **Docker** uses `$HOMEDROP_DATA/folders.json`. Give UID 65532 read access to the file and sources. Add the following `compose.override.yaml` beside `compose.yaml`, adjust the host paths on the left and run `docker compose up -d`. The container paths on the right must match the JSON.

```yaml
services:
  homedrop:
    volumes:
      - /srv/outgoing:/srv/outgoing:ro
      - /srv/camera:/srv/camera:ro
```

HomeDrop scans at startup and waits a minute between passes. It skips dot-prefixed entries, symbolic links and, on Unix, files with multiple hard links. Files must be at least ten seconds old and fit the 8 GiB per-file limit and available storage. Finish large writes outside the source, then move them in. A missing or overlapping root prevents a scan. Check the service logs or the desktop panel if imports stall.

During a run, the scanner skips paths whose size and modification time have stayed the same. Restart to force a fresh content check if a tool preserved both while editing. SHA-256 distinguishes changed bytes from duplicates, including across restarts. Automatic sharing keeps a record of imported hashes in `auto-shared`. Leave this directory intact to avoid reposting expired or removed copies. Manual uploads are independent.

Private backups accept JPG, JPEG, PNG, GIF, WebP, HEIC, HEIF, AVIF and DNG by extension. The archive stores original bytes in `photos/YYYY-MM-DD/<sha256>-<filename>` under the private data directory. Dates use the file modification time in UTC. Long names may be shortened. Changes create new copies and preserve earlier versions. To recover an image, copy it out of the archive and remove the hash prefix from the copy. Keep a separate backup on another disk to protect against host failure.

To stop imports, set both lists to empty or remove `folders.json`. Existing copies remain. No phone or browser camera roll is scanned remotely. For mobile backups, first sync the photos to a folder available on the host.
