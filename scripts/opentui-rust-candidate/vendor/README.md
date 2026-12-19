# OpenTUI v0.9.19 no-video qualification inputs

This is a temporary qualification overlay, not an installer dependency.
`qualify-opentui-no-video.py --rust` constructs a disposable Product checkout
and obtains the original MIT Rust sources and both upstream `LICENSE` files
from the SHA-256-verified upstream source at
`56d37916b2f37f72271c2b557e18b9221ef5dabd`. The two distinct, nonpublishable
source-only path crates do not override upstream registry package metadata.

The compound license declared by the upstream stock FFI package includes the
stock native binary with FFmpeg. The generated test packages only use Rust
source here, plus the same job's verified native build with `-Dvideo=false`.
The qualification workflow does not alter the stock dependency or any Audit
rule. A successful run is not distribution or license approval. Final
platform-specific native notices, archives and installed-package verification
must be evaluated separately before replacing the shipping path.

Source and licensing provenance:
https://github.com/anomalyco/opentui/blob/56d37916b2f37f72271c2b557e18b9221ef5dabd/packages/rust/crates/opentui-sys/README.md
