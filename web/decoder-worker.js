// The decoder's module worker: load the wasm, then Rust's start() sets onmessage (docs/PLAN.md 1.2).
import init, { start } from "./{{DECODER_JS}}";
init({ module_or_path: "./{{DECODER_WASM}}" }).then(() => start());
