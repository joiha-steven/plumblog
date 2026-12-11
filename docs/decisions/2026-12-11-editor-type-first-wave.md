# The editor's type sheet is requested with the page

Status: Accepted

`editor-type.css` was requested only after `app.js` had run, the type chunk had loaded and run: one dependent hop (+150 ms of simulated mobile LCP, #229). The Worker's page for an edit route (`/admin/posts/<id|new>`) now carries `<link rel="stylesheet" href="/admin/editor-type.css" media="not all" data-editor-type>`: the browser fetches it with `app.js`, and `media="not all"` keeps it off the render path. `editor/type.ts` adopts that link at the page's first open (no second request), sets `media` to `all`, and treats a sheet that already loaded (`link.sheet`) as loaded. Later opens in the same page still add their own link (one stable URL, ETag), as before. A preload instead would fetch the no-cache route twice. The simulated gain needs the frame and text chunks under one TCP window too (next PR).
