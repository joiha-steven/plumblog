# custom-html

The owner's own HTML, scripts included, in three places on every reader page.

- **Slots:** `head` (inside `<head>`, after the theme's CSS), `body_start` (right after `<body>` opens), `body_end` (just before `</body>`).
- **Options:** `head`, `start`, `tail` (for the slots in that order) (`long_text`, `format = "html"`, up to 65,536 characters each), output as-is.
- **Trust:** code here runs for every visitor on the site's own origin, including a signed-in owner or writer, so it can do what they can (docs/ARCHITECTURE.md, Plugins and options). Only the owner can read or change it.
- **Never in the admin:** the admin shows the values only as text in their fields. The draft preview leaves them out and says so in one line.
- **Off or empty:** nothing is added; the page is byte for byte the same.
- **Undo a mistake:** the admin is never affected, so clear the field or switch the plugin off in Settings > Plugins; without the admin, `PUT /api/v1/plugins/custom-html` `{"enabled": false}` with an owner token (guides/plugin.md).
