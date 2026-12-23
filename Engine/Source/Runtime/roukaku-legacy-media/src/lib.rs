//! Portable format readers extracted from kid-engine. No device or playback dependencies.
#![forbid(unsafe_code)]
pub mod cri;
pub mod gim;
pub mod psmf;
use std::io::{self, Result};
fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}
pub mod avi;
pub mod composite;
pub mod frames;
pub mod glyph;
pub mod playback;
pub mod raster_ops;
pub mod sampling;
pub mod tim2;
pub mod timing;
pub mod transition;
