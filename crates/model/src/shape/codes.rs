//! The code lists the shapes name (`Ty::Code`), and `code_list` to look one up.

use super::{
    COMMENT_STATUSES, COMMENTER_STATUSES, DELIVERY_STATES, LOG_KINDS, LOG_LEVELS, NOTICE_CODES,
    OPTION_FORMATS, OPTION_TYPES, POST_KINDS, POST_STATUSES, RENDER_WARNINGS, THEME_SOURCES,
    WEBHOOK_EVENTS,
};

/// A named list of string codes and the TypeScript names it is emitted under.
#[derive(Clone, Copy, Debug)]
pub struct CodeList {
    /// The TS constant, e.g. `POST_STATUSES`; also what shape descriptors say (`code:<it>`).
    pub constant: &'static str,
    /// The TS union type, e.g. `PostStatus`.
    pub ty: &'static str,
    pub values: &'static [&'static str],
}

pub const CODE_LISTS: &[CodeList] = &[
    CodeList {
        constant: "POST_STATUSES",
        ty: "PostStatus",
        values: POST_STATUSES,
    },
    CodeList {
        constant: "POST_KINDS",
        ty: "PostKind",
        values: POST_KINDS,
    },
    CodeList {
        constant: "COMMENT_STATUSES",
        ty: "CommentStatus",
        values: COMMENT_STATUSES,
    },
    CodeList {
        constant: "COMMENTER_STATUSES",
        ty: "CommenterStatus",
        values: COMMENTER_STATUSES,
    },
    CodeList {
        constant: "WEBHOOK_EVENTS",
        ty: "WebhookEvent",
        values: WEBHOOK_EVENTS,
    },
    CodeList {
        constant: "DELIVERY_STATES",
        ty: "DeliveryState",
        values: DELIVERY_STATES,
    },
    CodeList {
        constant: "RENDER_WARNINGS",
        ty: "RenderWarning",
        values: RENDER_WARNINGS,
    },
    CodeList {
        constant: "NOTICE_CODES",
        ty: "NoticeCode",
        values: NOTICE_CODES,
    },
    CodeList {
        constant: "OPTION_TYPES",
        ty: "OptionType",
        values: OPTION_TYPES,
    },
    CodeList {
        constant: "OPTION_FORMATS",
        ty: "OptionFormat",
        values: OPTION_FORMATS,
    },
    CodeList {
        constant: "THEME_SOURCES",
        ty: "ThemeSource",
        values: THEME_SOURCES,
    },
    CodeList {
        constant: "LOG_KINDS",
        ty: "LogKind",
        values: LOG_KINDS,
    },
    CodeList {
        constant: "LOG_LEVELS",
        ty: "LogLevel",
        values: LOG_LEVELS,
    },
];

/// `ErrorCode::ALL`: its constant is emitted by `ts.rs` on its own, so `values` stays empty
/// here and this entry only names it for shapes.
pub(super) const ERROR_CODES: CodeList = CodeList {
    constant: "ERROR_CODES",
    ty: "ErrorCode",
    values: &[],
};

/// The code list named `constant`.
#[must_use]
pub fn code_list(constant: &str) -> Option<&'static CodeList> {
    CODE_LISTS
        .iter()
        .find(|l| l.constant == constant)
        .or((constant == ERROR_CODES.constant).then_some(&ERROR_CODES))
}
