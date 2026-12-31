//! The shape table: every named answer shape, in the order the TypeScript is generated.

use super::{
    COMMENT, COMMENT_COUNTS, COMMENT_PAGE, COMMENT_QUEUE_ITEM, COMMENT_QUEUE_PAGE, COMMENT_SETUP,
    COMMENTER, COMMENTER_CHANGE, CONFLICT, COUNTS, DECLARATIONS, FULL, INVITE, INVITE_CREATED,
    INVITE_LIST, LOG_ENTRY, LOG_FIELD, LOG_PAGE, MEDIA_UNCLEANED, MEDIA_UPLOAD, NOTICE,
    OPTION_CHOICE, OPTION_DECLARATION, OPTION_GROUP, PAGE, PLUGIN_INFO, PLUGIN_LIST, PLUGIN_SERVER,
    PLUGIN_SERVER_FACTS, POST_LANG, POST_TRANSLATION, READ, ROW, STATS_BREAKDOWNS, STATS_BUCKET,
    STATS_DAY, STATS_FEED, STATS_LIVE, STATS_POST_BREAKDOWNS, STATS_POST_REF, STATS_POST_REPORT,
    STATS_POST_ROW, STATS_REPORT, STATS_TOTALS, SUMMARY, Shape, TAG_TOP, TAG_USE, TAXON_USAGE,
    THEME_INFO, THEME_LIST, TIMEZONE_LIST, UPLOAD_USAGE, USER, USER_PAGE, WEBHOOK, WEBHOOK_CREATED,
    WEBHOOK_DELIVERY, WEBHOOK_ITEM, WEBHOOK_LIST, backup, packages, update,
};

pub const SHAPES: &[Shape] = &[
    Shape {
        name: "post_summary",
        extends: None,
        props: SUMMARY,
    },
    Shape {
        name: "post",
        extends: Some("post_summary"),
        props: FULL,
    },
    Shape {
        name: "post_saved",
        extends: Some("post_summary"),
        props: FULL,
    },
    Shape {
        name: "post_row",
        extends: Some("post_summary"),
        props: ROW,
    },
    Shape {
        name: "post_lang",
        extends: None,
        props: POST_LANG,
    },
    Shape {
        name: "post_read",
        extends: Some("post"),
        props: READ,
    },
    Shape {
        name: "post_translation",
        extends: None,
        props: POST_TRANSLATION,
    },
    Shape {
        name: "notice",
        extends: None,
        props: NOTICE,
    },
    Shape {
        name: "post_page",
        extends: None,
        props: PAGE,
    },
    Shape {
        name: "post_counts",
        extends: None,
        props: COUNTS,
    },
    Shape {
        name: "tag_top",
        extends: None,
        props: TAG_TOP,
    },
    Shape {
        name: "tag_use",
        extends: None,
        props: TAG_USE,
    },
    Shape {
        name: "taxon_usage",
        extends: None,
        props: TAXON_USAGE,
    },
    Shape {
        name: "comment",
        extends: None,
        props: COMMENT,
    },
    Shape {
        name: "comment_page",
        extends: None,
        props: COMMENT_PAGE,
    },
    Shape {
        name: "comment_queue_item",
        extends: None,
        props: COMMENT_QUEUE_ITEM,
    },
    Shape {
        name: "comment_queue_page",
        extends: None,
        props: COMMENT_QUEUE_PAGE,
    },
    Shape {
        name: "comment_setup",
        extends: None,
        props: COMMENT_SETUP,
    },
    Shape {
        name: "commenter",
        extends: None,
        props: COMMENTER,
    },
    Shape {
        name: "commenter_change",
        extends: None,
        props: COMMENTER_CHANGE,
    },
    Shape {
        name: "comment_counts",
        extends: None,
        props: COMMENT_COUNTS,
    },
    Shape {
        name: "upload_usage",
        extends: None,
        props: UPLOAD_USAGE,
    },
    Shape {
        name: "media_upload",
        extends: None,
        props: MEDIA_UPLOAD,
    },
    Shape {
        name: "media_uncleaned",
        extends: None,
        props: MEDIA_UNCLEANED,
    },
    Shape {
        name: "webhook",
        extends: None,
        props: WEBHOOK,
    },
    Shape {
        name: "webhook_created",
        extends: Some("webhook"),
        props: WEBHOOK_CREATED,
    },
    Shape {
        name: "webhook_delivery",
        extends: None,
        props: WEBHOOK_DELIVERY,
    },
    Shape {
        name: "webhook_item",
        extends: Some("webhook"),
        props: WEBHOOK_ITEM,
    },
    Shape {
        name: "webhook_list",
        extends: None,
        props: WEBHOOK_LIST,
    },
    Shape {
        name: "user",
        extends: None,
        props: USER,
    },
    Shape {
        name: "user_page",
        extends: None,
        props: USER_PAGE,
    },
    Shape {
        name: "log_field",
        extends: None,
        props: LOG_FIELD,
    },
    Shape {
        name: "log_entry",
        extends: None,
        props: LOG_ENTRY,
    },
    Shape {
        name: "log_page",
        extends: None,
        props: LOG_PAGE,
    },
    Shape {
        name: "stats_totals",
        extends: None,
        props: STATS_TOTALS,
    },
    Shape {
        name: "stats_day",
        extends: None,
        props: STATS_DAY,
    },
    Shape {
        name: "stats_post_row",
        extends: None,
        props: STATS_POST_ROW,
    },
    Shape {
        name: "stats_bucket",
        extends: None,
        props: STATS_BUCKET,
    },
    Shape {
        name: "stats_feed",
        extends: None,
        props: STATS_FEED,
    },
    Shape {
        name: "stats_breakdowns",
        extends: None,
        props: STATS_BREAKDOWNS,
    },
    Shape {
        name: "stats_post_breakdowns",
        extends: None,
        props: STATS_POST_BREAKDOWNS,
    },
    Shape {
        name: "stats_live",
        extends: None,
        props: STATS_LIVE,
    },
    Shape {
        name: "stats_report",
        extends: None,
        props: STATS_REPORT,
    },
    Shape {
        name: "stats_post_ref",
        extends: None,
        props: STATS_POST_REF,
    },
    Shape {
        name: "stats_post_report",
        extends: None,
        props: STATS_POST_REPORT,
    },
    Shape {
        name: "invite",
        extends: None,
        props: INVITE,
    },
    Shape {
        name: "invite_created",
        extends: Some("invite"),
        props: INVITE_CREATED,
    },
    Shape {
        name: "invite_list",
        extends: None,
        props: INVITE_LIST,
    },
    Shape {
        name: "conflict",
        extends: None,
        props: CONFLICT,
    },
    Shape {
        name: "timezone_list",
        extends: None,
        props: TIMEZONE_LIST,
    },
    Shape {
        name: "theme_list",
        extends: None,
        props: THEME_LIST,
    },
    Shape {
        name: "theme_info",
        extends: None,
        props: THEME_INFO,
    },
    Shape {
        name: "plugin_list",
        extends: None,
        props: PLUGIN_LIST,
    },
    Shape {
        name: "plugin_info",
        extends: None,
        props: PLUGIN_INFO,
    },
    Shape {
        name: "plugin_server_facts",
        extends: None,
        props: PLUGIN_SERVER_FACTS,
    },
    Shape {
        name: "plugin_server",
        extends: Some("plugin_server_facts"),
        props: PLUGIN_SERVER,
    },
    Shape {
        name: "option_declarations",
        extends: None,
        props: DECLARATIONS,
    },
    Shape {
        name: "option_group",
        extends: None,
        props: OPTION_GROUP,
    },
    Shape {
        name: "option_declaration",
        extends: None,
        props: OPTION_DECLARATION,
    },
    Shape {
        name: "option_choice",
        extends: None,
        props: OPTION_CHOICE,
    },
    update::STATUS,
    update::RUNNING,
    update::LATEST,
    update::TOKEN,
    update::TOKEN_VIEW,
    update::TOKEN_NEED,
    update::TURNSTILE,
    backup::STATUS,
    backup::PROGRESS,
    backup::OK,
    backup::ERROR,
    packages::PACKAGE,
    packages::UPDATE,
    packages::THEME_API,
    packages::LIST,
    packages::UPDATED,
    packages::REVERTED,
    packages::USED,
    packages::USE_REVERTED,
    packages::JOBS_DEPLOY,
    packages::JOBS_PART,
    packages::JOBS_SKIPPED,
];
