//! Media library and chunked upload routes.

use super::super::{
    Access, Body, Dedupe, ID, MAX_MEDIA_BODY, MAX_VARIANT_BODY, MEDIA, MEDIA_FILTERS,
    MEDIA_UNCLEANED_NOTE, MEDIA_UPLOAD, MEDIA_UPLOAD_ABORT_NOTE, MEDIA_UPLOAD_COMPLETE_NOTE,
    MEDIA_UPLOAD_PART_NOTE, MEDIA_UPLOAD_START, MEDIA_UPLOAD_START_NOTE, MEDIA_VARIANT, Method,
    ORIGINAL, Permission, Route, RouteId, SETTINGS, Type, UPLOAD_PART_BYTES, Variants, path, req,
    route,
};

pub(super) const ROUTES: &[Route] = &[
    route(
        RouteId::MediaList,
        Method::Get,
        "/api/v1/media",
        Access::Read,
        MEDIA_FILTERS,
        200,
        "media_page",
    ),
    // Before `{id}`, which would take "usage". Today's upload cap and use. Whoever may upload may see how much room is left (the admin
    // shows it next to the setting); a read token has no use for it.
    route(
        RouteId::MediaUsage,
        Method::Get,
        "/api/v1/media/usage",
        MEDIA,
        &[],
        200,
        "upload_usage",
    ),
    // Before `{id}`, which would take "uncleaned".
    Route {
        note: MEDIA_UNCLEANED_NOTE,
        ..route(
            RouteId::MediaUncleaned,
            Method::Get,
            "/api/v1/media/uncleaned",
            SETTINGS,
            &[],
            200,
            "media_uncleaned",
        )
    },
    // A file over the single upload's cap, in parts (decision 2026-12-07-chunked-upload). Only
    // the uploader sees or touches its upload: anyone else gets 404.
    Route {
        note: MEDIA_UPLOAD_START_NOTE,
        ..route(
            RouteId::MediaUploadStart,
            Method::Post,
            "/api/v1/media/uploads",
            MEDIA,
            MEDIA_UPLOAD_START,
            201,
            "media_upload",
        )
    },
    route(
        RouteId::MediaUploadGet,
        Method::Get,
        "/api/v1/media/uploads/{id}",
        MEDIA,
        ID,
        200,
        "media_upload",
    ),
    Route {
        max_body: UPLOAD_PART_BYTES,
        body: Body::Part,
        note: MEDIA_UPLOAD_PART_NOTE,
        ..route(
            RouteId::MediaUploadPart,
            Method::Put,
            "/api/v1/media/uploads/{id}/parts/{n}",
            MEDIA,
            &[path("id"), path("n")],
            200,
            "media_upload",
        )
    },
    Route {
        note: MEDIA_UPLOAD_COMPLETE_NOTE,
        ..route(
            RouteId::MediaUploadComplete,
            Method::Post,
            "/api/v1/media/uploads/{id}/complete",
            MEDIA,
            ID,
            201,
            "media",
        )
    },
    Route {
        note: MEDIA_UPLOAD_ABORT_NOTE,
        ..route(
            RouteId::MediaUploadAbort,
            Method::Delete,
            "/api/v1/media/uploads/{id}",
            MEDIA,
            ID,
            204,
            "none",
        )
    },
    route(
        RouteId::MediaGet,
        Method::Get,
        "/api/v1/media/{id}",
        Access::Read,
        ID,
        200,
        "media",
    ),
    Route {
        max_body: MAX_MEDIA_BODY,
        body: Body::Original,
        variants: Some(Variants::AdminEncoder),
        dedupe: Some(Dedupe::UploaderSha256),
        ..route(
            RouteId::MediaUpload,
            Method::Post,
            "/api/v1/media",
            MEDIA,
            MEDIA_UPLOAD,
            201,
            "media",
        )
    },
    route(
        RouteId::MediaUpdate,
        Method::Patch,
        "/api/v1/media/{id}",
        MEDIA,
        &[path("id"), req("alt", Type::Str)],
        200,
        "media",
    ),
    Route {
        also: &[Permission::DeleteAnyMedia],
        ..route(
            RouteId::MediaDelete,
            Method::Delete,
            "/api/v1/media/{id}",
            MEDIA,
            ID,
            204,
            "none",
        )
    },
    // A read token sees drafts and the media list already, so it may read originals too.
    route(
        RouteId::MediaOriginal,
        Method::Get,
        "/api/v1/media/{id}/original",
        Access::Read,
        ID,
        200,
        ORIGINAL,
    ),
    // Same ownership rule as delete: the caller's own upload, else `media.delete_any`.
    Route {
        also: &[Permission::DeleteAnyMedia],
        max_body: MAX_VARIANT_BODY,
        body: Body::Original,
        ..route(
            RouteId::MediaVariant,
            Method::Post,
            "/api/v1/media/{id}/variants",
            MEDIA,
            MEDIA_VARIANT,
            201,
            "media",
        )
    },
];
