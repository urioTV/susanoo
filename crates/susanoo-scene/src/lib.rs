//! RGSS objects in Rust.
//!
//! The engine's Ruby bindings (`runtime/mkxp-z/binding`) stay in C++; the
//! classes they wrap become thin C++ facades over the objects here, reached
//! through the host ABI (the old host ABI). Rust never calls Ruby, so a Ruby
//! exception can never unwind through Rust frames.

pub mod autotiles;
pub mod autotiles_vx;
pub mod bitmap;
pub mod bitmap_child;
pub mod cut;
pub mod disposable;
pub mod element;
pub mod flashable;
pub mod item;
pub mod object;
pub mod plane;
pub mod quad;
pub mod refs;
pub mod scene;
pub mod sprite;
pub mod table;
pub mod tileatlas;
pub mod tilemap;
pub mod tilemap_vx;
pub mod values;
pub mod viewport;
pub mod window;
pub mod window_vx;

pub use plane::Plane;
pub use quad::RenderQuad;
pub use sprite::Sprite;
pub use table::Table;
