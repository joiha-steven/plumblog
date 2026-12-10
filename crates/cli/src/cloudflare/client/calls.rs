//! Typed calls: one page, a decoded result, every page of a list.

use super::super::endpoint::Method;
use super::{ApiError, ApiErrorKind, Call, Client, MAX_PAGES, ResultInfo};
use serde::de::DeserializeOwned;
use serde_json::Value;

impl Client {
    /// Sends a call and returns the envelope's `result` and `result_info`.
    ///
    /// GETs are tried up to 3 times on 5xx or network errors; writes are sent once.
    ///
    /// # Errors
    /// [`ApiError`], classified by [`ApiErrorKind`], every text scrubbed of the token and
    /// the call's secrets.
    pub fn call_page(&self, call: &Call) -> Result<(Value, Option<ResultInfo>), ApiError> {
        self.send(call, &[])
    }

    /// [`Client::call_page`] without `result_info`.
    ///
    /// # Errors
    /// As [`Client::call_page`].
    pub fn call(&self, call: &Call) -> Result<Value, ApiError> {
        Ok(self.send(call, &[])?.0)
    }

    /// [`Client::call`], then the `result` read as `T`.
    ///
    /// # Errors
    /// As [`Client::call`], or `Malformed` if `result` does not fit `T`.
    pub fn call_as<T: DeserializeOwned>(&self, call: &Call) -> Result<T, ApiError> {
        let value = self.call(call)?;
        self.decode(call, value)
    }

    pub(super) fn decode<T: DeserializeOwned>(
        &self,
        call: &Call,
        value: Value,
    ) -> Result<T, ApiError> {
        serde_json::from_value(value).map_err(|e| ApiError {
            kind: ApiErrorKind::Malformed,
            endpoint: Some(call.endpoint),
            status: None,
            errors: Vec::new(),
            detail: self.scrub(
                &format!("unexpected result shape: {e}"),
                &call.secret_refs(),
            ),
            tries: 1,
        })
    }

    /// Every item of a paged GET list, following `cursor` or `page` until the last page
    /// (`is_truncated: false` where the endpoint sends it).
    /// `list_field`: where the items are when `result` is an object (R2: `buckets`).
    ///
    /// # Errors
    /// As [`Client::call_page`]; `Usage` for a write; `Malformed` if a page has no list.
    pub fn call_all(
        &self,
        call: &Call,
        per_page: u32,
        list_field: Option<&str>,
    ) -> Result<Vec<Value>, ApiError> {
        if call.endpoint.spec().method != Method::Get {
            return Err(ApiError::usage(
                Some(call.endpoint),
                format!("paging a write: {}", call.endpoint.spec().path),
            ));
        }
        let mut items = Vec::new();
        let mut page = 1;
        let mut cursor: Option<String> = None;
        for _ in 0..MAX_PAGES {
            let mut q = vec![("per_page", per_page.to_string())];
            match &cursor {
                Some(c) => q.push(("cursor", c.clone())),
                None => q.push(("page", page.to_string())),
            }
            let (mut result, info) = self.send(call, &q)?;
            let list = match list_field {
                Some(f) => result.get_mut(f).map(Value::take),
                None => Some(result),
            };
            let Some(Value::Array(list)) = list else {
                return Err(Self::malformed(call, "a list page without a list"));
            };
            let got = list.len();
            items.extend(list);
            let info = info.unwrap_or_else(|| super::super::paging::bare_page(call.endpoint));
            // R2's object list may send a cursor on its last page too; only `is_truncated`
            // says whether to go on: "If true, use the cursor to retrieve the next page"
            // (https://developers.cloudflare.com/api/resources/r2/subresources/buckets/subresources/objects/methods/list/).
            if let Some(truncated) = info.is_truncated {
                if !truncated {
                    return Ok(items);
                }
                let Some(c) = info.cursor.filter(|c| !c.is_empty()) else {
                    return Err(Self::malformed(
                        call,
                        "a truncated list page without a cursor",
                    ));
                };
                cursor = Some(c);
                continue;
            }
            if let Some(c) = info.cursor.filter(|c| !c.is_empty()) {
                cursor = Some(c);
                continue;
            }
            let more = match info.total_pages {
                Some(total) => page < total,
                None => u32::try_from(got).is_ok_and(|g| g >= per_page) && cursor.is_none(),
            };
            if got == 0 || !more || cursor.is_some() {
                return Ok(items);
            }
            page += 1;
        }
        Err(Self::malformed(call, "more than 1000 pages"))
    }

    /// [`Client::call_all`] with every item read as `T`.
    ///
    /// # Errors
    /// As [`Client::call_all`], or `Malformed` if an item does not fit `T`.
    pub fn call_all_as<T: DeserializeOwned>(
        &self,
        call: &Call,
        per_page: u32,
        list_field: Option<&str>,
    ) -> Result<Vec<T>, ApiError> {
        let items = self.call_all(call, per_page, list_field)?;
        self.decode(call, Value::Array(items))
    }
}
