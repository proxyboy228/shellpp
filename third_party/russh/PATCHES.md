# russh 0.67.1, patched for Shell++

This directory is russh 0.67.1 as published on crates.io (Apache-2.0,
<https://github.com/warp-tech/russh>), used through `[patch.crates-io]` in the
root `Cargo.toml` (D100, item 3). `LICENSE` is the Apache License 2.0 that
russh is distributed under. The SHA-256 of the published .crate archive is
`40833aaf5f9a97e05238fc541e7439389c61588b5b9249bc74bf93e13821b50f`.

Changes to the published crate (each code change is marked "Shell++ patch"):

1. **The channel leak** (D98, D100). `src/client/encrypted.rs`, the
   `CHANNEL_CLOSE` handler: when the server's `CHANNEL_CLOSE` arrives for a
   channel the client already closed, the handler returned before removing
   the channel's sender from the session's `channels` map, so every channel
   the client closed first stayed in memory until the connection ended. The
   patch removes it before returning. Upstream text:
   `docs/upstream/russh-channel-leak.md`; tests:
   `crates/ssh/tests/channel_close.rs`.
   The patch leaves the sender in place for an unconfirmed channel open.
2. `Cargo.toml` omits the example, test and benchmark targets because
   their files are not copied here. A trailing space in README.md is removed.

## Upstream fixes and removal

In 0.67.1, the queue (`src/channels/queue.rs`) discards empty data and
extended data before a channel reader can observe them. The D191 change
to `ChannelRx` is no longer needed. Upstream also supports stable `rsa`.

Retain `crates/ssh/tests/channel_close.rs` and
`crates/ssh/tests/empty_channel_data.rs` across updates. Once both pass
with an unmodified release, remove the russh directory, its Cargo patch
entry, its gitleaks allowlist and the corresponding notices in
`THIRD_PARTY_NOTICES.md` and `CLAUDE.md`.
