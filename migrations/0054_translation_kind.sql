-- #897: a translation was made a post whatever it translated, so a translated page showed up
-- in post lists and feeds. Each takes the kind of its group's first row (id = translation_group);
-- a group whose first row is gone is left as it is.
UPDATE posts SET kind = (SELECT r.kind FROM posts r WHERE r.id = posts.translation_group)
  WHERE translation_group <> id
    AND kind <> (SELECT r.kind FROM posts r WHERE r.id = posts.translation_group);
