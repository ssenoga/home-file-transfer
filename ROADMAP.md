# HomeDrop ideas

Brainstorm after [v0.6.0](README.md). The first three ideas are being tested on the development branch. The remaining ideas are open for discussion. The goal is to make moving something between devices as easy on the thousandth transfer as on the first.

## In development

| Idea | How it would work | What to watch for |
| --- | --- | --- |
| Paste a screenshot | Take a screenshot, paste it into Quick share, review the thumbnail and press Send. | Read only on an explicit paste. Keep existing text drafts and let the user cancel. |
| New since last visit | Show a badge on new arrivals and a **Show new** button when files arrive mid-scroll. | Track the last visit per browser. Keep the current page steady while browsing or selecting. |
| Download selected | Pick several photos or files across pages and download one ZIP. Show the count and total size before starting. | Handle duplicate filenames and missing items. The first version caps selection at 256 MiB. Explore streaming larger archives directly to disk. |

**First experiment** — Send three screenshots from a laptop to a second computer without saving or naming files first. Check that canceling one sends nothing, ordinary text paste still works, and the other two arrive at their original resolution. If this solves the daily friction, follow with batch download on the receiving side.

## Keep a busy inbox useful

- **Transfer bundles** — Give files sent together one expandable card, an optional caption and a Download all button. Keep individual files searchable.
- **Pins** — Keep a frequently copied link, note or document at the top. Decide whether pins belong to each browser or everyone. Make automatic cleanup rules visible before pinning.
- **Search full notes** — Find a phrase beyond the first 320 bytes. Search on the host so opening the inbox stays fast.
- **Recently deleted** — Offer Undo and a short recovery window for manual removals. Show how much space recoverable items use and offer permanent deletion. Keep scheduled expiry separate.

## Make sharing easier on more devices

- **Phone camera** — Take a photo directly from Quick share, review it, then send it. Keep the regular file picker available.
- **Desktop shortcuts** — Send a file from Finder, File Explorer or a Linux file manager. Show the destination inbox before sending.
- **Sender labels** — Add an optional friendly label such as “Kitchen laptop” to a transfer. Avoid exposing system hostnames or treating labels as proof of identity.
- **Guest drop box** — Let a visitor scan a temporary QR code and upload photos without seeing the inbox. Require separate upload-only permissions, a size limit, expiry and host revocation.

## Explore later

- **Host migration** — Move the inbox to a new computer with a verified export and a restore preview. Keep access credentials out of the export.
- **Media playback** — Preview supported audio and video on demand. Avoid autoplay and show a download option for unsupported formats.
- **Direct delivery** — Send to one paired device. First decide who can read stored files, what happens when the recipient is offline and when undelivered items expire.

## Questions for the next discussion

1. What gets shared most often now — screenshots, links, folders or documents?
2. When a transfer is complete, should it stay easy to find or disappear from the everyday view?
3. Would a guest ever need to send something without joining the shared inbox?
