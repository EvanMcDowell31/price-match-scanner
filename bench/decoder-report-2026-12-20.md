# Decoder gate G1, 2026-12-20

**Verdict: PASS.** rxing 0.9.4 (oned, decoders, encoding_rs, wasm_support), Corpus S seed 2026, 5500 frames, CPU Apple M5 Max. Reference decoder: none: no reference decoder was run (the lead's call: nothing fetched from npm), so G1 gates on the absolute thresholds only.

| Check | Threshold | Result | |
|---|---|---|---|
| clean frames (TryHarder off, on and alternate) | 100% read, 0 misreads | off: 100.00% read, 0 misread; on: 100.00% read, 0 misread; alternate: 100.00% read, 0 misread | pass |
| degraded read rate (TryHarder alternate) | >= 90% | 94.90% | pass |
| misreads per 1,000 frames (TryHarder alternate, every frame) | <= 1 | 0.7273 (4 in 5500; 3 of them in the 4500 frames with a code) | pass |
| wrong accepts in the bursts, two-read rule (both readings) | 0 | consecutive reads: 0; consecutive frames: 0 | pass |
| negative set accepts, two-read rule (both readings) | 0 | consecutive reads: 0 clutter, 0 wrong digit; consecutive frames: 0 clutter, 0 wrong digit | pass |
| median frames-to-accept (consecutive frames, the slower reading) | <= 6 | 2 | pass |
| wasm in headless Chromium, median per frame (round trip, TryHarder alternate) | <= 30 ms | 0.7 ms | pass |
| wasm in headless Chromium, p95 per frame (round trip, TryHarder alternate) | <= 80 ms | 1.4 ms | pass |
| wasm worker replies match the native decoder | every reply, no errors | 1000 of 1000, 0 errors | pass |

## Read rates by TryHarder mode

| TryHarder | Clean | Degraded | Misreads / 1,000 | Native median | Native p95 |
|---|---|---|---|---|---|
| off | 100.00% | 92.75% | 0.3636 | 0.021 ms | 0.189 ms |
| on | 100.00% | 96.90% | 0.9091 | 0.021 ms | 2.293 ms |
| alternate | 100.00% | 94.90% | 0.7273 | 0.026 ms | 1.908 ms |

## Degraded read rate, TryHarder alternate

| Degradation | Read | | Symbology | Read |
|---|---|---|---|---|
| blur | 65.00% | | ean13 | 94.20% |
| noise | 100.00% | | ean8 | 96.30% |
| contrast | 100.00% | | upca | 95.50% |
| rotate | 100.00% | | upce | 93.60% |
| perspective | 100.00% | |  |  |
| glare | 99.60% | |  |  |
| downscale | 94.60% | |  |  |
| jpeg | 100.00% | |  |  |

## Two-read rule

| Reading | Bursts accepted | Median / p90 / max frames | Wrong accepts | Clutter accepts | Wrong-digit accepts |
|---|---|---|---|---|---|
| consecutive reads | 500 of 500 | 2 / 2 / 3 | 0 | 0 | 0 |
| consecutive frames | 500 of 500 | 2 / 2 / 4 | 0 | 0 | 0 |

TryHarder: on alternate frames, as the scan loop does (docs/PLAN.md 2.3); single frames get it on odd corpus indices, streams on odd positions. Bursts: each code's clean and 8 degraded renders in 3 seeded shuffles back to back (27 frames), TryHarder from the second frame on alternate frames. Negative set: the 500 clutter frames as one stream in a seeded order, and each of the 500 wrong-check-digit codes held for 12 frames.

## Wasm in headless Chromium

HeadlessChrome/159.0.8154.6, decoder `pms_decoder_bg.62df9cd8ed8c08cf.wasm` (132128 bytes raw). Sample: every 11th Corpus S frame from frame 0, each sent with TryHarder off and on (the alternate schedule's value first), after 5 warm-up frames sent both ways and not counted (500 frames, 1000 timed requests through the worker protocol). Round trip: from just before `postMessage` of the bitmap to the reply, timed in the page with `performance.now()`, which steps by 0.1 ms in a page that isn't cross-origin isolated; worker: the reply's `ms`. Replies equal to the native decoder's: 1000 of 1000; errors: 0. Protocol: "ready" came; "ping" came back as "ping"; another string got the error reply "the request has no numeric id" with id NaN.

| TryHarder | Round-trip median | p95 | max | Worker median | p95 |
|---|---|---|---|---|---|
| off | 0.6 ms | 0.9 ms | 1.5 ms | 0.6 ms | 0.7 ms |
| on | 0.7 ms | 1.5 ms | 2.1 ms | 0.6 ms | 1.4 ms |
| alternate | 0.7 ms | 1.4 ms | 2.1 ms | 0.6 ms | 1.3 ms |

## Tuning

TryHarder scans tried while tuning, with seed 2026 and TryHarder on alternate frames: measured during development, not re-run by this gate. Each kept the clean frames at 100% read with 0 misreads, and had 0 wrong accepts in the bursts and the negative set under both readings. In these 360-row frames a middle band's rows are the first rows of the full scan, in the same order and binarised the same way, so a band can only lose reads and misreads against the full scan, never gain one.

| TryHarder scan | Degraded | Blur | Misreads | In frames with a code | |
|---|---|---|---|---|---|
| rxing's own: every row, then the frame turned by 90 degrees | 94.90% | 65.00% | 7 | 3 |  |
| every row, no turned retry | 94.90% | 65.00% | 7 | 3 |  |
| every row of the middle half, no turned retry | 93.00% | 49.80% | 3 | 3 |  |
| every row of the middle three fifths, no turned retry | 94.90% | 65.00% | 4 | 3 | chosen |
| every row of the middle 70%, no turned retry | 94.90% | 65.00% | 5 | 3 |  |
| rxing's own, on every 4th frame instead of every 2nd | 93.68% | 55.20% | 4 | 3 |  |

Every number is in the JSON report next to this file.
