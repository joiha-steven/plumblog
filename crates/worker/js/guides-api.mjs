// The guides over MCP (docs/ARCHITECTURE.md, Lazy JS modules): the `result` of resources/list
// and resources/read, as JSON text. guides-text.mjs is written by scripts/worker-entry from the
// same source `blog guide` prints, so the text is not part of the wasm.
import { GUIDES } from "./guides-text.mjs";

const BASE = "plumblog://guides/";
const mimeType = "text/markdown";

// No `result` means no guide has this uri; the wasm answers the protocol error.
export function handle({ method, uri }) {
  if (method === "resources/list") {
    const resources = GUIDES.map(([name, description, title]) => ({ uri: BASE + name, name, title, description, mimeType }));
    return { result: JSON.stringify({ resources }) };
  }
  const guide = GUIDES.find(([name]) => BASE + name === uri);
  return guide ? { result: JSON.stringify({ contents: [{ uri, mimeType, text: guide[3] }] }) } : {};
}
