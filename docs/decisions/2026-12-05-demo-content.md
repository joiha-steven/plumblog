# Demo content is a seed in the repo

The public demo is a fictional two-person workshop blog ("Marrow & Quill"), written in English
with ten posts in 2 to 3 languages and eight written natively in other languages, so visitors
and testers see every formatting feature, the language labels and long or CJK scripts.

- The content lives in `demo-content/` (Markdown with front matter, tags and series, own-made
  images as SVG sources plus webp) and is loaded through the API by `scripts/demo-import`, so a
  throwaway site is filled the same way as the demo. Re-running it adds nothing.
- Images are drawn for the project and CC0: no photo licences, no downloads, about 0.5 MB.
- `tools/worker-test/demo-content.test.mjs` imports the whole seed into a local Worker.
- The demo swap (backup, old posts to the trash, import, checks) follows the `deploy-demo` skill.
