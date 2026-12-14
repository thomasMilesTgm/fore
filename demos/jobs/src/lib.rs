extern crate self as fore_jobs;
pub const PLATFORM_HEIGHT: f32 = 1.1;
pub const ARM: fore::model::Sizes = fore::model::Sizes {
    base_height: PLATFORM_HEIGHT,
    ..fore::model::REBOT_ARM
};
#[cfg(feature = "bridge")]
pub mod bridge;
pub mod cells;
pub mod environment;
pub mod jobs;
#[cfg(feature = "bridge")]
pub mod scene;
#[cfg(feature = "bridge")]
pub mod sim;
