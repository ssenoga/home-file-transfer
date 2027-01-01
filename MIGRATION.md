# Recovery and moving a HomeDrop inbox

## Prepare recovery first

Keep two separate recovery paths.

- **Live storage** uses your operating system’s volume encryption. Save its recovery key offline, away from the host and its backups. Check that the designated owner can unlock a test volume before moving real data. Follow your platform’s recovery procedure for [FileVault](https://support.apple.com/guide/mac-help/protect-data-on-your-mac-with-filevault-mh11785/mac), [BitLocker](https://support.microsoft.com/en-us/windows/find-your-bitlocker-recovery-key-6b71ad27-0b89-ea08-f143-056f5ab347d6) or your Linux or NAS volume manager.
- **Migration archives** use a separate age identity file. Keep two protected copies in different locations. Never put that file inside an inbox, automatically shared folder, photo source, or beside the archive. Anyone with the key and archive can read them. The inbox access code cannot recover either key.

Test a restore to a fresh, private location before retiring the old host. If the archive key is lost while the source still works, generate a new key and export again. If a key is exposed, replace it, create a fresh export and retire old copies securely. A new key cannot revoke access to an existing archive. Without the key or another surviving copy, HomeDrop cannot recover the data.

## Choose what to move

Stop the host and any process modifying its files. Use a current HomeDrop command-line binary on both machines. On Windows, use the server-only build for console output. From the repository root, build it with `cargo build --release --locked --no-default-features`. The examples use `homedrop` for that executable.

| Included | Left on the original host |
| --- | --- |
| Shared files and notes, bundle IDs and captions, modification times and note deadlines | Personal deliveries, expired notes, Recently deleted and unfinished uploads |
| Private photo originals and date folders, automatic sharing duplicate records | Access code, TLS keys and certificates, device and sender identities, session data |
| | Watched folder paths, storage limits, update preferences and other host settings |

The export contains the actual shared content, including any secrets people put in notes, photos, captions or files. The credential exclusion applies to HomeDrop’s own access data. Complete outstanding personal deliveries before retiring the host. Restore anything you want to keep from Recently deleted before exporting.

## Export from the old host

Run as the account that owns the inbox. The default location is `~/.home-file-transfer`. For the supplied systemd service, stop it and use `sudo env HOME=/var/lib/homedrop /usr/local/bin/homedrop migrate plan` and the same prefix for export. For Docker, the container sees its data under `/data/.home-file-transfer`. Stop the running service before using the same mount for a one-off migration command.

Choose a private location for the archive and a separate, protected location for the recovery key. Replace the example paths with paths on your machine. Keep both outside any folders that upload or share automatically.

```sh
homedrop migrate plan
homedrop migrate keygen /media/recovery/homedrop.key
homedrop migrate export /media/recovery/homedrop.key /media/transfer/inbox.age
```

**Plan** reports counts and bytes without copying content. **Keygen** creates a new key. Skip it when reusing an existing HomeDrop migration key. **Export** streams content through [age](https://docs.rs/age/latest/age/), decrypts the result and verifies the entries before publishing the archive. Neither the key nor archive command replaces an existing file.

Keep the printed 64-character SHA-256 digest separately from the archive, for example in a trusted password manager. Transfer the archive and recovery key separately. Preserve the old inbox until you have tested the new one.

## Preview and restore on the new host

Unlock the destination volume first. Use a private parent directory with enough space for the full uncompressed data. Keep it outside all automatically shared folders.

```sh
homedrop migrate preview /media/recovery/homedrop.key /media/transfer/inbox.age
```

Preview reads and verifies the encrypted archive without extracting files. Compare the counts, bytes and digest with the old host’s output. A note that expired in transit is skipped. Stop on any unexplained mismatch. Restore requires the digest recorded at export and a destination that does not already exist.

```sh
digest='replace-with-the-original-64-character-SHA-256'
homedrop migrate restore /media/recovery/homedrop.key /media/transfer/inbox.age "$digest" /mnt/private/homedrop
```

HomeDrop restores into a private temporary directory beside the destination. It verifies content before moving the directory into place. A failed restore leaves the previous host untouched. If the process is forcibly interrupted, check for leftover `.homedrop-restore-*` directories on the destination volume. Treat them as private plaintext.

## Run from encrypted storage

HomeDrop encrypts migration archives itself. **Live storage relies on the operating system’s volume encryption.** The application can read files while the volume is unlocked. A marker checks that the selected directory is present, but cannot attest that the disk is encrypted.

For a restored host, the marker already exists. For a brand-new inbox, confirm the encrypted volume is mounted, create a dedicated private directory on it and create an empty file named `.homedrop-volume` inside. Never create the marker on the underlying unmounted filesystem. On Unix, HomeDrop sets the directory mode to 0700.

```sh
HOMEDROP_DATA_DIR=/mnt/private/homedrop homedrop
```

Keep the same absolute path configured on every launch. With this variable set, a missing directory or marker blocks startup. Without it, HomeDrop uses its default directory. For systemd, set the variable in `/etc/homedrop.conf` and give the service account write access to the mounted directory under the unit’s filesystem restrictions. For Docker Compose, bind the restored directory with `HOMEDROP_DATA` and ensure UID 65532 owns it. If using the mount check inside the container, also set `HOMEDROP_DATA_DIR=/data/.home-file-transfer` in the service environment.

Verify the new certificate fingerprint, enter the newly generated access code and reconnect each device. Check representative files, notes and private photos. Reconfigure storage limits, cleanup and automatic folders only after checking the restored data. Existing modification times are preserved, so enabling scheduled cleanup may immediately expire older items.
