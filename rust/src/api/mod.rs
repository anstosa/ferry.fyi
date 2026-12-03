//! allocation-free lookup over generated canonical operation metadata
//!
//! callers retain raw request syntax, decoding, and middleware validation ownership

pub mod camera_frames;
pub mod camera_line_detection;
pub mod current_schedule;
pub mod fares;
pub mod leaderboards;
pub mod public_features;
pub mod sailing_recommendations;
pub mod terminals;
pub mod vessels;

pub mod operation_match;
pub use operation_match::{
    MatchedOperation, match_health_operation, match_operation, match_public_operation,
};
