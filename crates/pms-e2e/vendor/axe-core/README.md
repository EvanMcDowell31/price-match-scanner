# axe-core (test only)

The accessibility checker the phone-width tests inject into the page
(`tests/it/widths.rs`). It is used only by the tests and never shipped in the
app, so it is not in `THIRD_PARTY.md` or the About screen.

| | |
| --- | --- |
| Version | 4.14.1 |
| Published | 16 November 2026 (npm) |
| Tarball | `https://registry.npmjs.org/axe-core/-/axe-core-4.14.1.tgz` |
| Integrity | `sha512-FHfa+lmNjQZfJz1q8wKqIDwC6DExcHt/pkjNQb09a3NPjCKg2rhu5qb2S4r76ASyFNNtuFooJpZe37OgudVGtQ==` |
| `axe.min.js` SHA-256 | `29348999450cdf2849a8e70b7912fc2da85a849da39c0d0d5394f51d4a9ed95c` |
| `axe.min.js` size | 653,780 bytes |
| Licence | MPL-2.0 (`LICENSE`; bundled third-party notices in `LICENSE-3RD-PARTY.txt`) |

`axe.min.js`, `LICENSE` and `LICENSE-3RD-PARTY.txt` are copied unchanged from
the tarball's `package/` folder. pms-e2e has no hash crate, so a native test
(`widths::the_vendored_axe_is_the_pinned_file`) checks the file's length and
its first line (`/*! axe v4.14.1`).
