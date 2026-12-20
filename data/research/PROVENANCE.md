# Research data provenance

Each JSON file here is the last JSON code block of one file of the research
notes, copied byte for byte by `cargo xtask policies extract <md> <name>`.
That command writes this table too: re-run it to refresh a file, and never
edit either by hand. A row keeps its date while the bytes stay the same.

| File | Source | Source SHA-256 | File SHA-256 | Extracted (UTC) |
| --- | --- | --- | --- | --- |
| general_electronics.json | policies_general_electronics.md | 616b3bddd56cfd0f35f2b080b832c60bbdce70a51e111730287aeba063002bd3 | b1d15453cb1f5c8381ac9959c6493a960fb574cca601ae99653956e0fb6d981e | 2026-12-20 |
| home_sporting_grocery.json | policies_home_sporting_grocery.md | e152ac30a9c1382bd354f8593853a8ed2653b85d94549a34df7ff5bffc309a32 | fe173bec6641f6db330b71a78b00992c05ee2e7443ea8941f69181628d393168 | 2026-12-20 |
