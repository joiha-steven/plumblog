//! The Cloudflare API about this Worker, with the owner's token. The token is only ever put in
//! the `authorization` header (and, for the secret it is stored as, the request body); every
//! error text is scrubbed of it before it reaches an answer or the log.

use plumblog_release::update::{ACCOUNT_BINDING, SCRIPT_BINDING};
use serde_json::Value;
use worker::Env;
use worker::wasm_bindgen::JsValue;

use super::fetch;

/// The Worker secret a remembered token is kept in.
pub const TOKEN_SECRET: &str = "UPDATE_TOKEN";
/// An answer worth reading is a few KB; a version's bindings maybe tens.
const MAX_BODY: usize = 1024 * 1024;
/// Error text kept for the log.
const DETAIL_MAX: usize = 300;
/// Cloudflare's error codes for a token that is not valid at all (as opposed to one that
/// cannot reach this account or script): 1000 invalid token, 6003/6111 malformed
/// `Authorization`, 9106/9109 missing or unusable credentials. (10000, "Authentication
/// error", is a valid token without access here: a mismatch.) To be confirmed on a real
/// account: the codes come from Cloudflare's docs and forum answers.
const REJECTED_CODES: [i64; 5] = [1000, 6003, 6111, 9106, 9109];

/// This Worker's account and script, from the plain-text bindings `blog deploy` adds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Site {
    pub account: String,
    pub script: String,
}

/// The site, or `None` for a Worker deployed before the bindings existed (or with values
/// that could not be an account id or script name, which go into URLs).
#[must_use]
pub fn site(env: &Env) -> Option<Site> {
    let var = |n: &str| env.var(n).ok().map(|v| v.to_string());
    site_from(var(ACCOUNT_BINDING)?.trim(), var(SCRIPT_BINDING)?.trim())
}

fn site_from(account: &str, script: &str) -> Option<Site> {
    let account_ok = account.len() == 32 && account.bytes().all(|b| b.is_ascii_hexdigit());
    let script_ok = (1..=63).contains(&script.len())
        && script
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_');
    (account_ok && script_ok).then(|| Site {
        account: account.to_owned(),
        script: script.to_owned(),
    })
}

/// A token the owner pasted: printable ASCII without spaces, of a sane length. Anything else
/// would be refused by Cloudflare anyway, or could break the header.
#[must_use]
pub fn token_shaped(t: &str) -> bool {
    (20..=512).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_graphic())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CfError {
    /// The token is not valid (`token_rejected`).
    Rejected(String),
    /// Valid, but not for this account or script (`account_mismatch`).
    Mismatch(String),
    /// Anything else (`cloudflare_error`); scrubbed text.
    Failed(String),
}

impl CfError {
    #[must_use]
    pub fn code(&self) -> plumblog_release::update::Code {
        use plumblog_release::update::Code;
        match self {
            Self::Rejected(_) => Code::TokenRejected,
            Self::Mismatch(_) => Code::AccountMismatch,
            Self::Failed(_) => Code::CloudflareError,
        }
    }

    #[must_use]
    pub fn detail(&self) -> &str {
        match self {
            Self::Rejected(d) | Self::Mismatch(d) | Self::Failed(d) => d,
        }
    }
}

/// `text` without `token` anywhere in it, cut to [`DETAIL_MAX`].
#[must_use]
pub fn scrub(text: &str, token: &str) -> String {
    let clean = if token.is_empty() {
        text.to_owned()
    } else {
        text.replace(token, "[token]")
    };
    let mut cut = clean.len().min(DETAIL_MAX);
    while !clean.is_char_boundary(cut) {
        cut -= 1;
    }
    clean[..cut].to_owned()
}

/// Sorts a refused answer: an invalid token, a token for another account, or anything else.
fn classify(status: u16, body: &Value, token: &str) -> CfError {
    let errors: Vec<(i64, String)> = body
        .get("errors")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|e| {
                    let code = e.get("code").and_then(Value::as_i64).unwrap_or(0);
                    let msg = e.get("message").and_then(Value::as_str).unwrap_or("");
                    (code, msg.to_owned())
                })
                .collect()
        })
        .unwrap_or_default();
    let text: Vec<String> = errors.iter().map(|(c, m)| format!("{c}: {m}")).collect();
    let detail = scrub(&format!("HTTP {status}: {}", text.join("; ")), token);
    let invalid = status == 401 || errors.iter().any(|(c, _)| REJECTED_CODES.contains(c));
    match status {
        _ if invalid => CfError::Rejected(detail),
        403 | 404 => CfError::Mismatch(detail),
        _ => CfError::Failed(detail),
    }
}

/// Calls about one Worker with one token.
pub struct Api<'a> {
    pub base: &'a str,
    pub site: &'a Site,
    pub token: &'a str,
}

impl Api<'_> {
    fn script_url(&self, rest: &str) -> String {
        format!(
            "{}/accounts/{}/workers/scripts/{}{rest}",
            self.base, self.site.account, self.site.script
        )
    }

    /// One JSON call; the answer's `result` on success.
    ///
    /// # Errors
    /// [`CfError`].
    pub async fn call(
        &self,
        method: &str,
        url: &str,
        body: Option<&Value>,
    ) -> Result<Value, CfError> {
        let auth = format!("Bearer {}", self.token);
        let mut headers = vec![("authorization", auth.as_str())];
        let body = body.map(|b| JsValue::from_str(&b.to_string()));
        if body.is_some() {
            headers.push(("content-type", "application/json"));
        }
        let res = fetch::send(method, url, &headers, body.as_ref())
            .await
            .map_err(|e| CfError::Failed(scrub(&e.to_string(), self.token)))?;
        let status = res.status();
        let bytes = fetch::bytes(&res, MAX_BODY)
            .await
            .map_err(|e| CfError::Failed(scrub(&e.to_string(), self.token)))?;
        let doc: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        if (200..300).contains(&status) && doc.get("success") != Some(&Value::Bool(false)) {
            return Ok(doc.get("result").cloned().unwrap_or(Value::Null));
        }
        Err(classify(status, &doc, self.token))
    }

    /// Whether the token reaches this account and script: lists the script's secrets (names
    /// only; Workers Scripts read, which Edit includes).
    ///
    /// # Errors
    /// [`CfError`].
    pub async fn check(&self) -> Result<(), CfError> {
        self.call("GET", &self.script_url("/secrets"), None)
            .await
            .map(drop)
    }

    /// Stores `text` as secret `name` (Cloudflare deploys the running version again with it).
    ///
    /// # Errors
    /// [`CfError`].
    pub async fn put_secret(&self, name: &str, text: &str) -> Result<(), CfError> {
        let body = serde_json::json!({"name": name, "text": text, "type": "secret_text"});
        self.call("PUT", &self.script_url("/secrets"), Some(&body))
            .await
            .map(drop)
    }

    /// Deletes secret `name`; one already gone counts as deleted. Checks the script first,
    /// so a 404 afterwards can only be the secret.
    ///
    /// # Errors
    /// [`CfError`].
    pub async fn delete_secret(&self, name: &str) -> Result<(), CfError> {
        self.check().await?;
        match self
            .call(
                "DELETE",
                &self.script_url(&format!("/secrets/{name}")),
                None,
            )
            .await
        {
            Ok(_) => Ok(()),
            Err(CfError::Mismatch(d)) if d.starts_with("HTTP 404") => Ok(()),
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn site_values_must_be_url_safe() {
        let acct = "0123456789abcdef0123456789abcdef";
        assert!(site_from(acct, "plumblog").is_some());
        assert!(site_from("", "plumblog").is_none());
        assert!(site_from(acct, "").is_none());
        assert!(site_from("0123456789abcdef0123456789abcde/", "x").is_none());
        assert!(site_from(acct, "../evil").is_none());
        assert!(site_from(acct, "a?b").is_none());
    }

    #[test]
    fn the_token_never_survives_in_error_text() {
        let tok = "cfut_secret_token_value_123456";
        let body =
            json!({"success": false, "errors": [{"code": 7003, "message": format!("bad {tok}")}]});
        let e = classify(500, &body, tok);
        assert!(!e.detail().contains(tok), "{e:?}");
        assert!(e.detail().contains("[token]"));
        assert!(matches!(e, CfError::Failed(_)));
    }

    #[test]
    fn refusals_are_sorted() {
        let t = "x";
        let invalid = json!({"errors": [{"code": 1000, "message": "Invalid API Token"}]});
        assert!(matches!(classify(400, &invalid, t), CfError::Rejected(_)));
        assert!(matches!(
            classify(401, &Value::Null, t),
            CfError::Rejected(_)
        ));
        let other =
            json!({"errors": [{"code": 10007, "message": "workers.api.error.script_not_found"}]});
        assert!(matches!(classify(404, &other, t), CfError::Mismatch(_)));
        assert!(matches!(
            classify(403, &Value::Null, t),
            CfError::Mismatch(_)
        ));
        assert!(matches!(classify(502, &Value::Null, t), CfError::Failed(_)));
    }

    #[test]
    fn token_shape() {
        assert!(token_shaped(&"a".repeat(40)));
        assert!(!token_shaped("short"));
        assert!(!token_shaped(&format!("{} x", "a".repeat(30))));
        assert!(!token_shaped(&format!("{}\n", "a".repeat(30))));
    }
}
