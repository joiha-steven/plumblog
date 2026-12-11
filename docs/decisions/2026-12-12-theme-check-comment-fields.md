# `blog theme check` rejects unknown comments fields

Status: Accepted

A template that reads `comments.X` or a comment field (`c.X`, where `c` loops `comments.items` or `c.replies`) that the view model does not have is an error (`theme.comments_field`): it renders empty and was always a typo. The check names the file, the line, the field and the nearest real one. The real names are read off the serialized view model (`plumblog_render::comments_fields`), so a new field is allowed the moment it exists.

Only names the view model never had are errors. The v0.1.1 view model only grew since (its fields all remain), so no field a v0.1.1 theme could read is flagged; the `client compatibility with v0.1.1` tests stay as they are. If a field is ever removed, reading it is a warning for one release first (the contract rule: deprecations warn, breaking changes are announced a release ahead).

The scan follows `{% for %}` scopes and ignores text in quotes, so a `c` over another list and a locale key like `t("comments.title")` are not comment reads.
