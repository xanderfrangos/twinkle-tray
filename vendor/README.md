# Vendored crates

Published crates with a small patch, used through `[patch.crates-io]` in the
workspace `Cargo.toml`.

- `gpui_renderer_d3d11` 0.3.0 plus `gpui_renderer_d3d11.patch`: GPUI's Direct3D 11
  renderer can hand its swap chain to the app (`SWAP_CHAIN_HOST`), so the flyout
  draws inside its composition card instead of straight on the window
  (`RUST_REWRITE_PLAN.md` section 4.5). Offer the hook upstream; drop the copy
  once a release has it.

To upgrade: unpack the new published version here, apply the patch, and update
the exact versions in the workspace `Cargo.toml`.
