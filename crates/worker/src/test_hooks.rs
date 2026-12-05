//! Fault injection for worker-tests: a request can be held at a named step or made to fail
//! there, so a test can run another request in between or check what a failure leaves.
//! Compiled in only with the cargo feature `contract-tests`, and active only with
//! `PLUMBLOG_CONTRACT_TESTS=wipe-db` plus `PLUMBLOG_TEST_PAUSES`; otherwise both are no-ops.
//! The tables `test_pause (point, holder, released)` and `test_fail (point)` are made by the
//! test itself (tools/worker-test/plugin-marker.test.mjs, media-clean.test.mjs).

#[cfg(feature = "contract-tests")]
use plumblog_model::Error;
use plumblog_model::{ErrorCode, Result};

use crate::api::Ctx;

/// Whether `sql` (bound to `point` and this request's id) returns a row; a missing test table
/// returns none.
#[cfg(feature = "contract-tests")]
async fn test_row(ctx: &Ctx, sql: &str, point: &str) -> bool {
    let env = &ctx.env;
    let unlocked = env
        .var("PLUMBLOG_CONTRACT_TESTS")
        .is_ok_and(|v| v.to_string() == "wipe-db")
        && env.var("PLUMBLOG_TEST_PAUSES").is_ok();
    let Ok(db) = env.d1("DB") else { return false };
    if !unlocked {
        return false;
    }
    match db
        .prepare(sql)
        .bind(&[point.into(), ctx.request_id.as_str().into()])
    {
        Ok(q) => matches!(q.first::<i64>(Some("held")).await, Ok(Some(_))),
        Err(_) => false,
    }
}

/// The first request to reach `point` while `test_pause` names it claims the row and is held
/// there until the test sets `released`, so the test can run a whole other request in
/// between. Bounded at ~10 s.
#[cfg(feature = "contract-tests")]
pub(crate) async fn pause(ctx: &Ctx, point: &str) {
    let claim = "UPDATE test_pause SET holder = ?2 WHERE point = ?1 AND holder IS NULL \
                 RETURNING 1 AS held";
    if !test_row(ctx, claim, point).await {
        return;
    }
    let held = "SELECT 1 AS held FROM test_pause WHERE point = ?1 AND holder = ?2 AND released = 0";
    for _ in 0..400 {
        worker::Delay::from(std::time::Duration::from_millis(25)).await;
        if !test_row(ctx, held, point).await {
            return;
        }
    }
}

/// Fails this step with `code` while `test_fail` names `point`, for the request that claimed
/// a pause (or any request if none did).
#[cfg(feature = "contract-tests")]
pub(crate) async fn fail_at(ctx: &Ctx, point: &str, code: ErrorCode) -> Result<()> {
    let sql = "SELECT 1 AS held FROM test_fail WHERE point = ?1 AND \
               (NOT EXISTS (SELECT 1 FROM test_pause WHERE holder IS NOT NULL) \
                OR EXISTS (SELECT 1 FROM test_pause WHERE holder = ?2))";
    if test_row(ctx, sql, point).await {
        return Err(Error::new(
            code,
            format!("test: a failure injected at {point}"),
        ));
    }
    Ok(())
}

#[cfg(not(feature = "contract-tests"))]
pub(crate) fn pause(_: &Ctx, _: &str) -> std::future::Ready<()> {
    std::future::ready(())
}

#[cfg(not(feature = "contract-tests"))]
pub(crate) fn fail_at(_: &Ctx, _: &str, _: ErrorCode) -> std::future::Ready<Result<()>> {
    std::future::ready(Ok(()))
}
