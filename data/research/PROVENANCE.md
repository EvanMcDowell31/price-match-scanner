# Research data provenance

Each JSON file here is the last JSON code block of one file of the research
notes, copied byte for byte by `cargo xtask policies extract <md> <name>`.
That command writes this table too: re-run it to refresh a file, and never
edit either by hand. A row keeps its date while the bytes stay the same.

| File | Source | Source SHA-256 | File SHA-256 | Extracted (UTC) |
| --- | --- | --- | --- | --- |
| general_electronics.json | policies_general_electronics.md | 616b3bddd56cfd0f35f2b080b832c60bbdce70a51e111730287aeba063002bd3 | b1d15453cb1f5c8381ac9959c6493a960fb574cca601ae99653956e0fb6d981e | 2026-12-20 |
| home_sporting_grocery.json | policies_home_sporting_grocery.md | ea70948133cdd5a1a0e4469512091154ee8c25848eaed22463d07a233566d4cf | 2fe1396928746f065b21853b9bfb18582c68d4d4765f47670a6826f19d17fc5a | 2026-12-20 |
