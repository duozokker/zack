//! The caps an operation's schema applies to everyone, a person as much as an agent, copied
//! from `fieldLimits` in packages/core/src/text-limits.ts. The desktop signs in as a person,
//! and the server never refuses a person's own text (a title, a description, a comment) for
//! its length, so those fields have no cap here. A web test compares these numbers with the
//! table, so the two cannot drift.

pub const DISPLAY_NAME: usize = 120;
pub const PROJECT_NAME: usize = 120;
pub const CLIENT_NAME: usize = 120;
pub const INVOICE_REF: usize = 120;
pub const ANSWER_OPTION: usize = 120;
pub const CREDENTIAL: usize = 8192;
pub const KEY_PURPOSE: usize = 160;
pub const KEY_QUERY: usize = 200;
pub const SLUG: usize = 80;
pub const REQUEST_REPLY: usize = 240;
pub const REQUEST_STOP_REASON: usize = 240;
pub const TIME_DESCRIPTION: usize = 600;
pub const TIME_REJECT_NOTE: usize = 600;
pub const SOURCE_INSTRUCTION: usize = 4000;
pub const FACT_SOURCE: usize = 200;
pub const RUN_ANSWER: usize = 500;
pub const CONNECTION_NAME: usize = 60;
pub const WIN_SENTENCE: usize = 400;
pub const LINK_LABEL: usize = 60;
pub const LINK_NOTE: usize = 800;
pub const ASSET_TITLE: usize = 120;
pub const ASSET_SUMMARY: usize = 240;
pub const ASSET_LINE: usize = 500;
pub const ASSET_NOTES: usize = 8000;
pub const ASSET_QUERY: usize = 200;
pub const METRIC_LABEL: usize = 60;

/// The two caps `textLimits` sets for a person too: an idea's title and its short pitch.
pub const IDEA_TITLE: usize = 140;
pub const IDEA_SHORT: usize = 600;

pub const STAND_LINE: usize = 300;
pub const AGENT_PROFILE: usize = 200;
