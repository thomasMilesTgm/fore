//! `fore`: a distributed digital twin for networked robots, with no central coordinator.
//!
//! Each robot runs a twin daemon that publishes where the robot is, where it plans to be, and
//! where it could be. Neighbors turn that into a cone: every place the robot could have reached
//! since the update was sent.

pub mod ballistic;
pub mod bounds;
#[cfg(feature = "bridge")]
pub mod bridge;
pub mod cells;
pub mod cli;
pub mod clock;
pub mod controller;
pub mod dodge;
pub mod environment;
pub mod fore_scene;
pub mod jobs;
pub mod joints;
pub mod local;
pub mod model;
pub mod motion;
pub mod net;
pub mod os;
#[cfg(target_os = "qnx")]
mod qnx_sys;
pub mod rt;
pub mod time;
pub mod twin;
pub mod wire;
