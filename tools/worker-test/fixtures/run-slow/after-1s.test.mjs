import { test } from "node:test";
test("slow but finishes", () => new Promise((ok) => setTimeout(ok, 1000)));
