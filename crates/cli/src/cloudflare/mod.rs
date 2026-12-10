//! Cloudflare REST API access for `blog setup` and `blog deploy` (issue #7). No wrangler.
//!
//! - [`endpoint`]: the table of every call, its permission and doc page.
//! - [`client`]: HTTP, the Cloudflare envelope, retries, errors.
//! - [`s3`]: R2's S3 API, only for an object too big for one REST PUT.
//! - [`envfile`]: warnings about the `.env` file that holds the token.
//! - [`token`]: the API token, `.env`, verifying it and choosing the account.

pub mod client;
pub mod endpoint;
pub mod envfile;
mod paging;
pub mod s3;
pub mod token;

pub use client::{ApiError, ApiErrorKind, Call, Client, CloudflareMessage, ObjectError};
pub use endpoint::{Endpoint, Permission};
pub use token::{Account, ApiToken, Credentials, TokenError, TokenKind, Verified};
