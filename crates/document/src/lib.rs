//! Document model and PDF save/load for the DTP app.
//! No window or UI code belongs in this crate.

pub mod aids;
pub mod bounds;
pub mod clear;
pub mod describe;
pub mod edit;
pub mod file;
pub mod flow;
pub mod fonts;
pub mod geometry;
pub mod grow;
pub mod history;
pub mod image;
pub mod items;
pub mod jpeg_cut;
pub mod layers;
pub mod layout;
mod light;
pub mod load;
pub mod model;
pub mod numbers;
pub mod pages;
pub mod pdf;
pub mod scale;
pub mod picture_file;
pub mod print_pictures;
mod pdf_text;
mod whole_font;
pub mod spill;
pub mod styles;
pub mod text;
pub mod turn;
pub mod units;
pub mod update;
pub mod versions;
pub mod wrap;
