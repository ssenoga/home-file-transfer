# HomeDrop release milestones

[HomeDrop](README.md) is at v0.6.0. The v0.7.0 through v1.2.0 features are on the development branch. Track progress in [GitHub milestones](https://github.com/ssenoga/home-file-transfer/milestones). No release dates have been set.

## v0.7.0 — Everyday sharing

Test the four sharing flows across devices before release.

| Idea | How it would work | What to watch for |
| --- | --- | --- |
| Take a photo | Open the camera from Quick share, review a photo and send or cancel. | Check the native camera on iOS and Android. Verify the regular file picker remains available and drafts survive both actions. |
| Paste a screenshot | Take a screenshot, paste it into Quick share, review the thumbnail and press Send. | Read only on an explicit paste. Keep existing text drafts and let the user cancel. |
| New since last visit | Show a badge on new arrivals and a **Show new** button when files arrive mid-scroll. | Track the last visit per browser. Keep the current page steady while browsing or selecting. |
| Download selected | Pick several photos or files across pages and download one ZIP. Show the count and total size before starting. | Handle duplicate filenames and missing items. The first version caps selection at 256 MiB. Explore streaming larger archives directly to disk. |

**First experiment** — Send three screenshots from a laptop to a second computer without saving or naming files first. Check that canceling one sends nothing, ordinary text paste still works, and the other two arrive at their original resolution. If this solves the daily friction, follow with batch download on the receiving side.

## v0.8.0 — Inbox management

Recover accidentally deleted items, group related files and make saved content easier to find.

- [x] Add Undo, restore and permanent deletion for manual removals. Show storage use and allow a configurable recovery period. Keep scheduled expiry separate.
- [x] Group files sent together in one expandable card with an optional caption and Download all. Keep individual files searchable.
- [x] Pin links, notes and documents per browser profile. Show the host's scheduled cleanup period when enabled. Pins still expire with the original items.
- [x] Search full notes on the host, including matches beyond the first 320 bytes.
- [x] Use Notes as shared clipboard history for explicitly sent text and links, with search, copy, personal pins and optional expiry.

## v0.9.0 — Device management

Let hosts control who can join and what each device can do. Give guests a way to contribute without exposing the inbox.

- [x] Issue temporary upload-only guest QR codes with size limits, expiry and host revocation. Verify guests cannot list, read or remove items.
- [x] Show friendly device names, sender labels and online status. Keep system hostnames private and use authenticated sessions to identify devices.
- [x] Add host approval, per-device permissions for browsing, uploading, downloading and deleting, and a history of access.

## v1.0.0 — Personal delivery

Send to a paired device or everyone, track delivery and simplify first-time pairing.

- [x] Enforce recipient access on the host. Limit personal copies to the sender and recipient and expire them within 24 hours, including offline transfers.
- [x] Show delivery confirmations and transfer history with sender, recipient, speed, time remaining and retry controls. Distinguish an upload to the host from receipt by a device.
- [x] Guide users through certificate verification when connecting for the first time.

## v1.1.0 — Media previews

Play supported audio and video on demand, preview PDFs and add a fullscreen photo slideshow with image details.

- [x] Keep playback user-initiated and offer downloads for unsupported formats.
- [x] Isolate PDF previews from the inbox and let users download the original.
- [x] Add slideshow navigation and optional image metadata.

## v1.2.0 — System integration

Make HomeDrop accessible from the desktop tray or menu bar, file managers and mobile share sheets.

- [x] Open supported files from desktop file managers in the installed web app and confirm the host and recipient.
- [x] Support installation as a web app and mobile sharing where the platform allows it.
- [x] Add keyboard shortcuts for search and notes and follow the system light or dark theme.
- [x] Add desktop tray or menu bar access.
- [x] Add English and Swahili to the desktop and web interfaces.
- [x] Automatically check for updates, download and verify tagged installers, and open the system installer for approval.

## v2.0.0 — Personal home server

Support always-on hosting, automated transfers, photo backup and optional encryption at rest.

- [x] Document [headless and Docker deployments](SERVER.md) for Linux servers, Raspberry Pi and NAS devices.
- [x] Let users choose folders to share automatically. Add incremental photo backup with duplicate detection and date-based organization.
- [ ] Define key recovery before offering encrypted storage. Support host migration with verified export and restore previews that exclude access credentials.

## Open ideas

- Explore private folders, per-item expiry and one-time downloads once recipient permissions are in place.
- Decide which shared items should remain visible after delivery and which should leave the everyday inbox.
