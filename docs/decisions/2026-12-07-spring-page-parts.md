# spring: page parts the owner can hide, and a credit line

Date: 2026-12-07

## Decision

spring gains four options. All defaults keep a site's current look, except one new footer line.

- `show_description` (toggle, on): the site description under the site name on the home page.
  Off hides only that line; the meta description keeps it.
- `show_author` (toggle, on): the byline on posts. Off hides it; JSON-LD still names the author.
- `credit` (toggle, on): a last footer line "Powered by plumblog" linking
  https://plumblog.stevensdesk.com, on every page.
- `credit_text` (short text, empty): the owner's own words for that line.

## Why a switch plus a text, not one text where empty hides

An option's default is one literal value, the same for every reader. The credit must follow the
page language (`footer.credit` in each locale), so its default cannot be a literal string. An empty
text therefore means "the theme's words in the reader's language", and hiding is a separate switch.
Reset then always brings back the translated line, and an owner who clears the field by accident
does not lose the line silently.

## Why the link target is fixed

The line credits the project; an editable target would make it a general footer link, which
already exists: the site's footer text and the `custom-html` plugin's footer slot. One fewer
field to explain.
