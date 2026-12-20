//! Test-only helpers: an EAN/UPC encoder built from the GS1 tables, image
//! degradations, Corpus S (the decoder bench's synthetic frames), and a Y4M
//! writer for Chromium's fake camera.
//!
//! The encoder never uses a decoder: the tables are typed from the GS1 General
//! Specifications and pinned by hand-written golden module strings.

pub mod corpus;
pub mod degrade;
pub mod encode;
mod error;
pub mod render;
mod rng;
pub mod y4m;

pub use corpus::{CorpusS, Expected, Frame, FrameKind};
pub use degrade::Degradation;
pub use encode::{Encoded, Symbology, encode, encode_skipping_check_digit_validation};
pub use error::Error;
pub use render::{RenderOpts, render};
