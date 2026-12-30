//! The storage contract: cases every [`Store`] must pass, run unchanged against
//! `MemoryStore` (cargo test) and D1 (the Worker). Each case starts from an empty store
//! (site version 1, no rows), creates its own data, never assumes id values and uses fixed
//! times. A case returns `Err` instead of panicking: a panic in wasm aborts the Worker.

mod accounts;
mod anonymity;
mod browser;
mod counts;
mod deliveries;
mod export;
mod find;
mod first_run;
mod folders;
mod groups;
mod kit;
mod library;
mod listing;
mod moves;
mod native;
mod posts;
mod reader;
mod reps;
mod reset;
mod sections;
mod signin;
mod site;
mod tag_order;
mod two_step;
mod uploads;
mod user_writes;

use crate::Store;

/// Lists every case once: the names in [`CASES`] and the dispatch in [`run_case`] come from
/// the same list, so they cannot drift apart.
macro_rules! cases {
    ($($module:ident :: $case:ident),* $(,)?) => {
        /// Every case name, in run order.
        pub const CASES: &[&str] = &[$(stringify!($case)),*];

        /// Runs one case on `store`, which must be empty. `Err` says which case, what was
        /// expected and what came back; an unknown name is `Err` too.
        ///
        /// # Errors
        /// When the store breaks the contract, or `name` is not in [`CASES`].
        pub async fn run_case<S: Store>(name: &str, store: &S) -> Result<(), String> {
            kit::start_case();
            let out = match name {
                $(stringify!($case) => $module::$case(store).await,)*
                _ => return Err(format!("unknown contract case {name:?}")),
            };
            out.map_err(|e| format!("{name}: {e}"))
        }
    };
}

cases! {
    site::site_starts_at_version_1,
    accounts::users_round_trip,
    accounts::user_errors,
    accounts::user_delete_effects,
    accounts::sessions,
    accounts::other_sessions,
    user_writes::user_narrow_writes,
    user_writes::upgrade_password_hash_only_over_the_same_hash,
    user_writes::change_password_rotates_sessions,
    user_writes::change_password_revokes_tokens,
    user_writes::change_login_passkey_only,
    user_writes::user_writes_do_not_undo_each_other,
    user_writes::disable_ends_sessions,
    user_writes::last_owner_is_kept,
    user_writes::second_owner_can_be_demoted,
    user_writes::disabled_user_credentials_do_not_resolve,
    user_writes::disable_revokes_tokens,
    user_writes::demote_revokes_owner_tokens,
    user_writes::disable_drops_owner_reset,
    user_writes::demote_drops_owner_reset,
    user_writes::stale_admin_writes_nothing,
    user_writes::disabled_admin_writes_nothing,
    user_writes::revoke_keeps_used_invites,
    user_writes::invites_die_with_their_owner,
    accounts::passkeys,
    accounts::passkey_sign_count,
    accounts::delete_own_passkey,
    accounts::tokens,
    accounts::token_scopes_round_trip,
    accounts::invites,
    accounts::unused_invites_listed,
    anonymity::anonymity_off_keeps_everything,
    anonymity::anonymity_on_stores_nothing_forbidden,
    anonymity::anonymity_drops_plugin_log_detail,
    anonymity::anonymity_sweep_clears_and_off_keeps_it_cleared,
    accounts::accept_invite_conflict_is_atomic,
    signin::login_failures_count_and_restart,
    signin::login_failures_multi_key_read,
    signin::login_failures_stop_at_the_cap,
    signin::login_failures_count_capped,
    signin::login_failures_sweep_is_bounded,
    signin::challenges_are_single_use,
    signin::challenges_expire,
    signin::challenges_cascade_on_user_delete,
    signin::setup_refuses_bad_codes,
    signin::setup_creates_first_owner_once,
    signin::site_id_is_set_once,
    signin::owner_reset_is_single_use,
    reset::proof_is_for_its_own_user,
    reset::stale_proof_creates_nothing,
    reset::owner_reset_redeem_replaces_credentials,
    reset::owner_reset_redeem_revokes_all_tokens,
    reset::owner_reset_needs_an_active_owner,
    signin::session_renewal,
    two_step::two_step_start_is_pending,
    two_step::two_step_enable_rotates_sessions,
    two_step::two_step_on_refuses_setup,
    two_step::two_step_enable_refusals_change_nothing,
    two_step::two_step_steps_are_single_use,
    two_step::two_step_recovery_codes,
    two_step::two_step_disable_removes_everything,
    two_step::two_step_challenges_are_single_use,
    two_step::two_step_goes_with_its_user,
    library::tags_by_ids,
    library::media_round_trip,
    library::media_paging,
    library::media_kind_filter,
    library::media_sha256_per_uploader,
    library::media_sha256_stripped_twin,
    library::media_variants_swap,
    library::upload_usage_reserve_and_release,
    uploads::media_uploads_round_trip,
    uploads::media_uploads_complete_and_stale,
    uploads::media_uploads_delete_and_cascade,
    library::media_usage_tracks_saves,
    library::media_in_use_cannot_be_deleted,
    library::media_named_by_a_setting_cannot_be_deleted,
    library::public_media_follows_live_posts,
    library::reader_post_media_lists_body_media,
    library::taxonomy_paging,
    library::top_tags_counts,
    library::top_tags_ties,
    library::tags_by_name,
    library::tags_round_trip,
    library::tag_links_and_versions,
    library::tag_delete_stales_editors,
    library::series_round_trip,
    library::series_links_and_versions,
    library::series_delete_stales_editors,
    library::word_goal_round_trip,
    moves::taxon_usage_counts,
    moves::taxon_post_counts,
    moves::tag_usage_is_not_capped,
    moves::tag_merge_moves_links,
    tag_order::tag_order_kept_on_save,
    tag_order::tag_reorder_is_a_change,
    tag_order::tag_merge_and_delete_keep_order,
    sections::sections_flag_and_order,
    sections::sections_set_replaces,
    sections::sections_cap,
    sections::sections_bump_the_version,
    sections::sections_survive_rename_delete_merge,
    moves::series_merge_appends_in_order,
    moves::taxon_slug_change_redirects,
    moves::taxon_rename_refusals_write_nothing,
    moves::taxon_rename_with_a_stale_slug_retries,
    moves::redirects_page_keyset,
    moves::redirect_replace_same_row,
    moves::redirect_replace_moves,
    moves::redirect_reversal,
    posts::post_insert_and_update,
    posts::post_save_errors,
    posts::post_save_is_atomic,
    posts::post_save_versions,
    posts::post_version_rules,
    posts::post_version_conflict,
    posts::post_version_status_changes,
    posts::trash_restore_delete,
    posts::post_delete_cascades,
    posts::publish_due,
    posts::publish_due_limit,
    posts::revisions,
    posts::translations,
    posts::post_client_id_replays,
    posts::post_client_id_concurrent,
    posts::post_stale_equal_save,
    posts::post_decide_excerpt_auto,
    listing::post_paging_published_desc,
    listing::post_paging_updated_desc,
    listing::post_paging_series_asc,
    listing::post_filters,
    listing::post_counts_by_status,
    listing::post_list_groups,
    listing::probe_row_past_max_page,
    listing::limits_cap_at_max_page,
    reader::reader_posts_published_only,
    reader::reader_posts_offset_and_count,
    reader::reader_rows_carry_their_author,
    reader::reader_tags_and_tag_filter,
    reader::reader_tag_filter_per_language,
    reader::reader_series_filter_and_pages,
    reader::reader_author_filter_and_lookup,
    reader::reader_author_pages_ignore_the_sitemap_window,
    reader::reader_years_at_the_edges,
    reader::reader_years_in_a_zone,
    reader::reader_years_range_ends_in_a_zone,
    reader::reader_translations_published_only,
    reader::reader_versions_of_a_page_of_posts,
    reader::reader_neighbours_by_date,
    reader::reader_feed_and_sitemap,
    reader::reader_indexes_and_related,
    reader::reader_related_is_bounded,
    counts::reader_counts_follow_post_status,
    counts::reader_counts_follow_post_edits,
    counts::reader_counts_follow_taxonomy_writes,
    counts::reader_presence_is_exact,
    counts::reader_counts_follow_random_writes,
    groups::reader_lists_each_translation_group_once,
    groups::a_kind_change_takes_the_whole_group,
    groups::a_refused_kind_change_changes_nothing,
    groups::a_translation_with_a_stale_kind_is_refused,
    reps::reader_representatives_for_one_language,
    reps::reader_lists_the_representatives,
    reps::reader_archive_neighbours_related_reps,
    reps::reader_taxa_of_representatives,
    native::reader_native_listings_hold_only_the_pages_language,
    find::search_vietnamese,
    find::search_scope_and_order,
    find::search_hostile_input,
    find::redirects_round_trip,
    find::redirect_chains_and_loops,
    find::redirect_paths_are_canonical,
    find::redirect_owner_row_rename_trash_no_loop,
    folders::folder_redirects_round_trip,
    folders::literal_star_row_is_a_plain_redirect,
    first_run::generated_keys_round_trip,
    first_run::setup_by_secret_creates_first_owner_once,
    first_run::setup_by_secret_keeps_a_stored_origin,
    find::redirect_rows_survive_a_site_language_change,
    find::redirect_lookup_follows_chains,
    find::redirect_post_and_author_rows_are_independent,
    find::redirect_exact_spelling_wins,
    find::author_rename_with_a_stale_slug_retries,
    find::redirect_from_a_live_post_is_refused,
    find::redirect_rows_follow_a_posts_trash_and_delete,
    find::redirect_write_collapses_chains_across_spellings,
    find::post_rename_redirects,
    find::author_slug_change_redirects,
    find::redirect_kept_until_live,
    find::restore_removes_redirect,
    site::comments_round_trip,
    site::comment_delete_cascades,
    site::comment_versions,
    site::commenters_and_links,
    browser::browser_flow,
    site::comment_moderation,
    site::comment_submit_and_latest,
    export::comments_by_id_pages_every_status,
    export::users_by_id_pages,
    export::export_pages_past_max_page,
    site::reader_metadata_versions,
    site::settings_round_trip,
    site::options_round_trip,
    site::plugins_round_trip,
    site::render_options_per_plugin,
    site::webhooks_round_trip,
    site::webhook_secret_set,
    deliveries::deliveries_round_trip,
    deliveries::deliveries_claim_and_lease,
    deliveries::deliveries_finish,
    deliveries::deliveries_cascade_and_prune,
    deliveries::webhooks_with_last_delivery,
    deliveries::comment_notices_move_cursors_once,
    export::pending_after_reads_only_pending,
    site::log_query_and_cursor,
    site::log_filters,
    site::log_filters_combined_and_paged,
    site::log_prune,
    site::log_claim_once_a_minute,
    site::rate_count_per_minute,
    site::rate_count_daily_rows,
    site::rate_count_reserve,
    site::log_detail_redacted,
    site::log_retention_job,
    site::log_retention_job_passes,
    site::log_retention_job_record_failure,
}

#[cfg(test)]
mod tests {
    use std::pin::pin;
    use std::task::{Context, Poll, Waker};

    use super::{CASES, run_case};
    use crate::memory::MemoryStore;

    /// The memory store never awaits anything, so one poll finishes it; avoids an executor
    /// dependency just for tests.
    fn run<F: Future>(f: F) -> F::Output {
        match pin!(f).poll(&mut Context::from_waker(Waker::noop())) {
            Poll::Ready(v) => v,
            Poll::Pending => panic!("memory store future was pending"),
        }
    }

    /// Every case on a fresh store; reports all failures at once.
    #[test]
    fn memory_store_passes_the_contract() {
        let failures: Vec<String> = CASES
            .iter()
            .filter_map(|name| run(run_case(name, &MemoryStore::default())).err())
            .collect();
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    #[test]
    fn unknown_case_is_an_error() {
        assert!(run(run_case("no_such_case", &MemoryStore::default())).is_err());
    }

    #[test]
    fn case_names_are_unique() {
        let mut names = CASES.to_vec();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), CASES.len());
    }
}
