# iso7816 0.1.4 for Shell++

Source: the library in iso7816 0.1.4 from crates.io, archive SHA-256
`cd3c7e91da489667bb054f9cd2f1c60cc2ac4478a899f403d11dbc62189215b0`.
The original MIT and Apache-2.0 licenses are included.

The RDP dependency winscard 0.5 requires iso7816 0.1. In Cargo.toml the
heapless requirement moves from 0.7 to 0.9.4 (D230). In src/command.rs
the slice extension error maps to the existing unit error and as_view
spells out the borrowed lifetime. One test vector loses a trailing space.
The application uses the default features.

Remove the patch entry, directory and notice when the upstream RDP graph
resolves to a maintained version with a fixed heapless. Run cargo deny
for all targets and the RDP tests again.
