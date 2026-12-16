import { GUIDES } from "./guides-text.mjs";

const BASE = "plumblog://guides/";
const mimeType = "text/markdown";

export function handle({ method, uri }) {
  if (method === "resources/list") {
    const resources = GUIDES.map(([name, description, title]) => ({ uri: BASE + name, name, title, description, mimeType }));
    return { result: JSON.stringify({ resources }) };
  }
  const guide = GUIDES.find(([name]) => BASE + name === uri);
  return guide ? { result: JSON.stringify({ contents: [{ uri, mimeType, text: guide[3] }] }) } : {};
}
