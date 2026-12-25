#![forbid(unsafe_code)]
//! Project schema, pure edits, migrations and the document [`Store`] (pure, I/O-free).
pub mod demo;
pub mod factory;
pub mod history;
pub mod ids;
pub mod migrate;
pub mod ops;
pub mod schema;
pub mod store;
pub mod time;
pub use demo::create_demo_project;
pub use factory::{create_empty_project, create_track, fresh_id};
pub use history::History;
pub use ids::*;
pub use migrate::{ProjectLoadError, migrate_project, migrate_project_json, project_version};
pub use ops::*;
pub use schema::*;
pub use store::{EditCommand, Store};
pub use time::{now_iso8601, source_to_timeline, timeline_to_source};
