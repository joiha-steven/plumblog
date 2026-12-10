# Admin page sheets load with their screen

Status: Accepted

`app.css` carried every page's rules, so the editor and the posts list paid for Settings, Media, Stats, the system log and Comments (issue #587). Six sheets (media, comments, settings, syslog, stats, users) are now separate files that a screen loads next to its chunk and text, and waits for, so there is no unstyled flash; a failed sheet is the same "could not load" state as a failed chunk. Rules shared with other screens moved to `rows.css`, which stays in `app.css`. The split is mechanical: all 1241 rules before and after are identical. `app.css` fell from 24076 to 21368 B gzip; each sheet is 0.5-1.3 KB, under one TCP window, and rides in the same wave as the screen's chunk, so no Lighthouse score changed. Small sheets (options, webhooks, update, redirects, taxonomy, tokens) and the editor's sheet stay in `app.css`: a request would cost more than they save, or the screen is the one people open first.
