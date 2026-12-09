//! wasm32 feasibility probe for the RGSS scene boundary.
//!
//! The cases drive the same records the engine's facade drives: an
//! [`Object`] of kind Sprite, its properties set by their raw ids, its
//! geometry pushed like the engine pushes it, and one frame resolved from
//! the host's side (`Resolved`, `Face`). The output is the quads' exact bits,
//! so the native build and the wasm build must print the same bytes.
//!
//! Not covered here: Ruby, the engine's facades and the host renderer — the
//! Ruby half is the sibling probe in `../wasm-rgss`, which reuses
//! [`host::sprite`] and [`host::format_item`] from this file rather than
//! copying the arithmetic or the text.

use std::fmt::Write as _;

use susanoo_scene::flashable::Face;
use susanoo_scene::refs::{Bitmap, Resolved};
use susanoo_scene::sprite::Prop;

/// The host's half of the boundary, factored out of the oracle below so a
/// second harness (the cross-process Ruby probe in `../wasm-rgss`) drives the
/// *same* records and prints the *same* text instead of copying either.
///
/// Nothing here is wasm-specific: it is the arithmetic an engine frame does.
pub mod host {
    use std::fmt::Write as _;

    use susanoo_scene::flashable::Face;
    use susanoo_scene::item::Item;
    use susanoo_scene::object::{Kind, Object, SCENE_GEOMETRY_BASE};
    use susanoo_scene::refs::Resolved;

    /// One sprite as the host describes it: the raw property values, the frame
    /// the host resolved for it, and its flash.
    pub struct SpriteFrame<'a> {
        pub props: &'a [(i32, f64)],
        pub resolved: &'a Resolved,
        pub face: Face,
    }

    /// The scene record for one sprite: the properties set by raw id, then the
    /// six geometry values, exactly the order the engine's facade uses
    /// (`Object::set`, `SCENE_GEOMETRY_BASE`).
    pub fn sprite(rgss_version: i32, geometry: &[f64; 6], props: &[(i32, f64)]) -> Object {
        let mut object = Object::new(Kind::Sprite);
        object.rgss_version = rgss_version;
        for (prop, value) in props {
            object.set(*prop, *value);
        }
        for (i, value) in geometry.iter().enumerate() {
            object.set(SCENE_GEOMETRY_BASE + i as i32, *value);
        }
        object
    }

    /// One item as text: every field, floats as exact bit patterns, so two
    /// builds can be compared byte for byte.
    pub fn format_item(out: &mut String, index: usize, item: &Item) {
        let q = &item.quad;
        let f = |v: &[f32]| {
            v.iter()
                .map(|x| format!("{:08x}", x.to_bits()))
                .collect::<Vec<_>>()
                .join(",")
        };
        let _ = writeln!(
            out,
            "  item {index}: op={} target={:?} dst=[{}] src=[{}] tint=[{}] rot={:08x} origin=[{}] tone=[{}] color=[{}] bush=[{}] clip={:?} texture={} blend={} effects={:#x}",
            item.op,
            item.target,
            f(&q.dst),
            f(&q.src),
            f(&q.tint),
            q.rotation.to_bits(),
            f(&q.origin),
            f(&q.tone),
            f(&q.color),
            f(&q.bush),
            q.clip,
            q.texture,
            q.blend,
            q.effects,
        );
    }
}

/// One case: the raw sprite properties, the geometry, the host's resolved
/// frame and the flash face.
struct Case {
    name: &'static str,
    props: &'static [(Prop, f64)],
    geometry: [f64; 6],
    resolved: Resolved,
    face: Face,
}

fn bitmap(size: [i32; 2]) -> Option<Bitmap> {
    Some(Bitmap { texture: 7, size })
}

fn screen() -> [f64; 6] {
    [0.0, 0.0, 640.0, 480.0, 0.0, 0.0]
}

fn no_flash() -> Face {
    Face::default()
}

fn cases() -> Vec<Case> {
    let plain = Resolved {
        bitmap: bitmap([64, 48]),
        src_rect: [0, 0, 64, 48],
        ..Resolved::default()
    };
    vec![
        Case {
            name: "plain",
            props: &[(Prop::X, 10.0), (Prop::Y, 20.0)],
            geometry: screen(),
            resolved: plain.clone(),
            face: no_flash(),
        },
        Case {
            name: "zoom-mirror-opacity",
            props: &[
                (Prop::X, 100.0),
                (Prop::Y, 60.0),
                (Prop::Ox, 4.0),
                (Prop::Oy, 8.0),
                (Prop::ZoomX, 2.0),
                (Prop::ZoomY, 1.5),
                (Prop::Mirror, 1.0),
                (Prop::Opacity, 200.0),
                (Prop::BlendType, 1.0),
            ],
            geometry: screen(),
            resolved: Resolved {
                src_rect: [8, 4, 32, 20],
                ..plain.clone()
            },
            face: no_flash(),
        },
        Case {
            name: "color-tone-flash",
            props: &[(Prop::X, 30.0), (Prop::Y, 30.0)],
            geometry: screen(),
            resolved: Resolved {
                color: [255.0, 0.0, 0.0, 128.0],
                tone: [-50.0, 20.0, 30.0, 128.0],
                ..plain.clone()
            },
            face: Face {
                flashing: true,
                color: [0.0, 1.0, 0.0, 0.5],
                hides: false,
            },
        },
        Case {
            name: "bush-invert",
            props: &[
                (Prop::X, 200.0),
                (Prop::Y, 200.0),
                (Prop::BushDepth, 12.0),
                (Prop::BushOpacity, 100.0),
                (Prop::Invert, 1.0),
            ],
            geometry: screen(),
            resolved: plain.clone(),
            face: no_flash(),
        },
        Case {
            name: "smooth-down-shrink",
            props: &[
                (Prop::X, 50.0),
                (Prop::Y, 50.0),
                (Prop::ZoomX, 0.5),
                (Prop::ZoomY, 0.5),
            ],
            geometry: screen(),
            resolved: Resolved {
                smooth: [0, 1],
                ..plain.clone()
            },
            face: no_flash(),
        },
        Case {
            name: "culled-offscreen",
            props: &[(Prop::X, -500.0), (Prop::Y, 0.0)],
            geometry: screen(),
            resolved: plain.clone(),
            face: no_flash(),
        },
        Case {
            name: "flash-hides",
            props: &[(Prop::X, 10.0), (Prop::Y, 10.0)],
            geometry: screen(),
            resolved: plain.clone(),
            face: Face {
                flashing: true,
                color: [1.0; 4],
                hides: true,
            },
        },
        Case {
            name: "zero-zoom",
            props: &[(Prop::X, 10.0), (Prop::ZoomX, 0.0)],
            geometry: screen(),
            resolved: plain.clone(),
            face: no_flash(),
        },
        Case {
            name: "no-bitmap",
            props: &[(Prop::X, 10.0)],
            geometry: screen(),
            resolved: Resolved::default(),
            face: no_flash(),
        },
    ]
}

/// The oracle text: every case's items, bit for bit.
pub fn oracle() -> String {
    let mut out = String::new();
    for case in cases() {
        let props: Vec<(i32, f64)> = case.props.iter().map(|(p, v)| (*p as i32, *v)).collect();
        let mut sprite = host::sprite(3, &case.geometry, &props);
        let items = sprite.own_items(&case.resolved, case.face);
        let _ = writeln!(out, "case {} items={}", case.name, items.len());
        for (i, item) in items.iter().enumerate() {
            host::format_item(&mut out, i, item);
        }
    }
    out
}

#[cfg(target_arch = "wasm32")]
mod wasm {
    use std::cell::RefCell;

    // The output buffer lives in the module's linear memory; JS reads it
    // through `probe_ptr`/`probe_len` right after `probe_run`.
    thread_local! {
        static OUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    }

    /// Runs the oracle and keeps its text; returns its length in bytes.
    /// A panic aborts the module (wasm32-unknown-unknown has no unwinding
    /// here), so the JS side sees a trap, never a silent wrong result.
    #[unsafe(no_mangle)]
    pub extern "C" fn probe_run() -> usize {
        OUT.with(|out| {
            let mut out = out.borrow_mut();
            *out = super::oracle().into_bytes();
            out.len()
        })
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn probe_ptr() -> *const u8 {
        OUT.with(|out| out.borrow().as_ptr())
    }
}
