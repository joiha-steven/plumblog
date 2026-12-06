// Runs in a Web Worker: removes location from a picture with the same code the Worker uses
// (crates/strip-wasm, a tiny wasm module). Started by scrub/index.ts for one picture at a time.
// Its own small file, not the encoder's: no AVIF codec is loaded for it.
import type { Answer, Ask } from "./protocol.ts";

interface Exports {
  memory: WebAssembly.Memory;
  pb_alloc(len: number): number;
  pb_free(ptr: number, len: number): void;
  pb_scrub(ptr: number, len: number, mime: number, width: number, height: number): number;
  pb_out_ptr(): number;
  pb_out_len(): number;
}

const scope = self as unknown as { onmessage: ((e: MessageEvent<Ask>) => void) | null; postMessage(m: Answer, transfer?: Transferable[]): void };
let module: Promise<WebAssembly.Module> | undefined;

async function run({ file, wasmUrl, mime, width, height }: Ask): Promise<Answer> {
  module ??= WebAssembly.compileStreaming(fetch(wasmUrl));
  const x = (await WebAssembly.instantiate(await module, {})).exports as unknown as Exports;
  const input = new Uint8Array(await file.arrayBuffer());
  const ptr = x.pb_alloc(input.length);
  try {
    // Taken after the allocation: it may have grown (and replaced) the memory.
    new Uint8Array(x.memory.buffer, ptr, input.length).set(input);
    const code = x.pb_scrub(ptr, input.length, mime, width, height);
    if (code === 0) return { type: "clean" };
    if (code === 2) return { type: "unreadable" };
    if (code !== 1) return { type: "error", message: `strip answered ${code}` };
    const out = new Uint8Array(x.memory.buffer, x.pb_out_ptr(), x.pb_out_len()).slice();
    return { type: "scrubbed", bytes: out.buffer };
  } finally {
    x.pb_free(ptr, input.length);
  }
}

scope.onmessage = (e) => {
  run(e.data).then(
    (a) => scope.postMessage(a, a.type === "scrubbed" ? [a.bytes] : []),
    (err: unknown) => scope.postMessage({ type: "error", message: String(err) }),
  );
};
