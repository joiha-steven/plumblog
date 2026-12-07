# The tag, series and archive indexes can be a cloud

Date: 2026-12-07. The owner approved it from screenshots on his own blog's 37 tags.

spring gets a second theme option, `index_layout` (list, cloud), default list.

Not a value of `list_layout`: that one lays out lists of posts, and a grid of posts with a cloud
of tags must be possible.

Sizes: four steps from the type scale, by the log of the post count, so one huge tag does not
flatten the rest. A count range under 5 to 1 is not stretched, so 16 and 17 posts look alike.

Order: tags and series are scattered by a hash of the name, the same on every render. Years stay
newest first (the owner's choice: a reader looks for a year on a timeline).

The step and the order are a template filter (`cloud`) in `crates/render`: Jinja has no logarithm
or hash. It returns data; markup and sizes stay in the theme.

Rejected: rank-based steps (4, 5 and 6 posts would look as far apart as 1, 3 and 20), random order
(cached copies would disagree), weights by CSS `order` (screen readers would hear another order).
