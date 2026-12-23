const MAX_ACTIVE_INVITES: usize = 16;
const MAX_INVITE_JOINS: usize = 64;
const MAX_REQUESTS_PER_INVITE: usize = 128;
const MAX_INVITE_LIFETIME_MS: i64 = 30 * 24 * 60 * 60 * 1000;

mod inbox;
mod replies;

pub(super) use replies::{end_joined_requests, invite_welcome_item};
