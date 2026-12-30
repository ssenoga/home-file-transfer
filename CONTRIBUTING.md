# Contributing to HomeDrop

Start with the [setup guide](README.md). For a new feature, open an issue explaining the problem and which devices you use. For a bug, include steps to reproduce it using disposable sample files.

Keep access codes, QR links, private keys, device IDs, addresses and personal files out of public issues and pull requests. Report security concerns privately using [GitHub security advisories](https://github.com/ssenoga/home-file-transfer/security/advisories/new) if available.

Run these checks before opening a pull request.

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

Use a separate test account for manual transfer tests. Avoid enabling cleanup against an inbox with personal data. Check the change with two independent browser profiles. For transfer changes, interrupt Wi-Fi during a large sample upload and verify the resumed download against the original. For discovery changes on a private network, run `cargo test --locked discovers_local_host -- --ignored` while no other host is running.

Describe your changes, the tests you ran and any platforms you could not check. Include a screenshot with sample data for interface changes.
