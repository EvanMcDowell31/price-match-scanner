// Starts the app: the wasm-bindgen glue loads the hashed wasm (docs/PLAN.md 1.2).
import init from "./{{APP_JS}}";
init({ module_or_path: "./{{APP_WASM}}" });
