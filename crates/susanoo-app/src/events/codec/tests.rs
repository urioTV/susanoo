use super::*;

fn every_event() -> Vec<(Event, u32)> {
    vec![
        (Event::Quit, 0),
        (Event::Background(true), 0),
        (Event::Background(false), 0),
        (Event::Focus(true), 0),
        (Event::Focus(false), 0),
        (
            Event::Resized {
                width: 1080,
                height: 2400,
            },
            0,
        ),
        (
            Event::Key {
                scancode: 40,
                pressed: true,
                repeat: false,
            },
            0,
        ),
        (
            Event::Key {
                scancode: 40,
                pressed: true,
                repeat: true,
            },
            MODIFIER_LSHIFT | MODIFIER_LALT,
        ),
        (
            Event::Key {
                scancode: 511,
                pressed: false,
                repeat: false,
            },
            KNOWN_MODIFIERS,
        ),
        (Event::Text(String::new()), 0),
        (Event::Text("zażółć gęślą jaźń 🎮".to_string()), 0),
        (Event::Text("x".repeat(MAX_TEXT_BYTES)), 0),
        (
            Event::Touch {
                id: u64::MAX,
                phase: TouchPhase::Down,
                x: 0.25,
                y: -0.5,
            },
            0,
        ),
        (
            Event::Touch {
                id: 3,
                phase: TouchPhase::Motion,
                x: 1.0,
                y: 0.0,
            },
            0,
        ),
        (
            Event::Touch {
                id: 0,
                phase: TouchPhase::Up,
                x: f32::MIN_POSITIVE,
                y: f32::MAX,
            },
            0,
        ),
        (
            Event::PadButton {
                button: 255,
                pressed: true,
            },
            0,
        ),
        (
            Event::PadButton {
                button: 0,
                pressed: false,
            },
            0,
        ),
        (
            Event::PadAxis {
                axis: 1,
                value: i16::MIN,
            },
            0,
        ),
        (
            Event::PadAxis {
                axis: 0,
                value: i16::MAX,
            },
            0,
        ),
        (
            Event::PadAdded {
                name: "Xbox Wireless Controller".to_string(),
            },
            0,
        ),
        (
            Event::PadAdded {
                name: String::new(),
            },
            0,
        ),
        (Event::PadRemoved, 0),
        (Event::Back, 0),
    ]
}

const MODIFIER_LSHIFT: u32 = 0x1;
const MODIFIER_LALT: u32 = 0x10;

#[test]
fn every_event_roundtrips_with_its_modifiers() {
    for (event, modifiers) in every_event() {
        let bytes = encode(&event, modifiers).expect("encodes");
        assert_eq!(bytes[0], VERSION, "{event:?}");
        let decoded = decode(&bytes).unwrap_or_else(|error| panic!("{event:?}: {error}"));
        assert_eq!(decoded.event, event);
        assert_eq!(decoded.modifiers, modifiers, "{event:?}");
    }
}

#[test]
fn the_layout_is_pinned() {
    // The bytes a host writes, for the events whose layout matters most.
    assert_eq!(encode(&Event::Quit, 0).unwrap(), [1, 0x01]);
    assert_eq!(encode(&Event::Background(true), 0).unwrap(), [1, 0x02, 1]);
    assert_eq!(
        encode(
            &Event::Key {
                scancode: 0x0102,
                pressed: true,
                repeat: true,
            },
            0x20,
        )
        .unwrap(),
        [1, 0x05, 0x02, 0x01, 0, 0, 0x03, 0x20, 0, 0, 0]
    );
    assert_eq!(
        encode(
            &Event::Resized {
                width: 2,
                height: 3
            },
            0
        )
        .unwrap(),
        [1, 0x04, 2, 0, 0, 0, 3, 0, 0, 0]
    );
    assert_eq!(
        encode(&Event::PadAxis { axis: 2, value: -1 }, 0).unwrap(),
        [1, 0x09, 2, 0xff, 0xff]
    );
}

#[test]
fn a_message_is_refused_at_every_cut() {
    for (event, modifiers) in every_event() {
        let bytes = encode(&event, modifiers).expect("encodes");
        for cut in 0..bytes.len() {
            let result = decode(&bytes[..cut]);
            assert!(
                result.is_err(),
                "{event:?} decoded from its first {cut} of {} bytes",
                bytes.len()
            );
        }
    }
}

#[test]
fn trailing_bytes_are_refused() {
    for (event, modifiers) in every_event() {
        let mut bytes = encode(&event, modifiers).expect("encodes");
        bytes.push(0);
        assert_eq!(
            decode(&bytes),
            Err(CodecError::Malformed("bytes after the payload")),
            "{event:?}"
        );
    }
}

#[test]
fn the_version_is_checked_first() {
    assert_eq!(decode(&[]), Err(CodecError::Malformed("missing version")));
    assert_eq!(decode(&[0]), Err(CodecError::UnsupportedVersion(0)));
    assert_eq!(decode(&[2, 0x01]), Err(CodecError::UnsupportedVersion(2)));
    assert_eq!(
        decode(&[0xff, 0x01]),
        Err(CodecError::UnsupportedVersion(0xff))
    );
}

#[test]
fn an_unknown_kind_is_refused() {
    assert_eq!(decode(&[1]), Err(CodecError::Malformed("missing kind")));
    for kind in [0x00, 0x0D, 0x7f, 0xff] {
        assert_eq!(decode(&[1, kind]), Err(CodecError::UnknownKind(kind)));
    }
}

#[test]
fn bad_field_values_are_refused() {
    // Background and Focus are booleans: 2 is nobody's.
    assert!(decode(&[1, 0x02, 2]).is_err());
    assert!(decode(&[1, 0x03, 7]).is_err());
    // Pad button state too.
    assert!(decode(&[1, 0x08, 0, 2]).is_err());
    // A touch phase past Up.
    let mut touch = encode(
        &Event::Touch {
            id: 1,
            phase: TouchPhase::Down,
            x: 0.0,
            y: 0.0,
        },
        0,
    )
    .unwrap();
    touch[10] = 3;
    assert_eq!(
        decode(&touch),
        Err(CodecError::Malformed("unknown touch phase"))
    );
}

#[test]
fn key_fields_are_checked() {
    // Scancode 0 and the first value past the key latch.
    let key = |scancode: i32, flags: u8, modifiers: u32| {
        let mut bytes = vec![1, 0x05];
        bytes.extend(scancode.to_le_bytes());
        bytes.push(flags);
        bytes.extend(modifiers.to_le_bytes());
        bytes
    };
    assert!(decode(&key(0, 1, 0)).is_err());
    assert!(decode(&key(-1, 1, 0)).is_err());
    assert!(decode(&key(susanoo_core::key_latch::KEY_COUNT as i32, 1, 0)).is_err());
    assert!(decode(&key(i32::MIN, 1, 0)).is_err());
    assert!(decode(&key(1, 1, 0)).is_ok());
    // Undefined flag bits, undefined modifier bits.
    assert_eq!(
        decode(&key(4, 0x04, 0)),
        Err(CodecError::Malformed("unknown key flag"))
    );
    assert_eq!(
        decode(&key(4, 0, 0x8)),
        Err(CodecError::Malformed("unknown modifier bit"))
    );
    assert_eq!(
        decode(&key(4, 0, 0x8000_0000)),
        Err(CodecError::Malformed("unknown modifier bit"))
    );
}

#[test]
fn text_must_be_utf8_and_bounded() {
    assert_eq!(
        decode(&[1, 0x06, 1, 0, 0xff]),
        Err(CodecError::Malformed("text"))
    );
    // A two-byte character cut in half.
    assert_eq!(
        decode(&[1, 0x06, 1, 0, 0xc5]),
        Err(CodecError::Malformed("text"))
    );
    let mut long = vec![1, 0x06];
    long.extend(((MAX_TEXT_BYTES + 1) as u16).to_le_bytes());
    long.extend(std::iter::repeat_n(b'a', MAX_TEXT_BYTES + 1));
    assert_eq!(decode(&long), Err(CodecError::Malformed("text too long")));
    assert_eq!(
        encode(&Event::Text("a".repeat(MAX_TEXT_BYTES + 1)), 0),
        Err(CodecError::Unencodable("text too long"))
    );
}

#[test]
fn touch_and_pad_name_limits_hold() {
    let mut touch = encode(
        &Event::Touch {
            id: 1,
            phase: TouchPhase::Motion,
            x: 0.5,
            y: 0.5,
        },
        0,
    )
    .unwrap();
    let x = 2 + 8 + 1;
    touch[x..x + 4].copy_from_slice(&f32::NAN.to_le_bytes());
    assert_eq!(
        decode(&touch),
        Err(CodecError::Malformed("touch position is not finite"))
    );
    assert_eq!(
        encode(
            &Event::Touch {
                id: 1,
                phase: TouchPhase::Up,
                x: f32::INFINITY,
                y: 0.0,
            },
            0,
        ),
        Err(CodecError::Unencodable("touch position is not finite"))
    );
    assert_eq!(
        encode(
            &Event::PadAdded {
                name: "n".repeat(MAX_PAD_NAME_BYTES + 1),
            },
            0,
        ),
        Err(CodecError::Unencodable("pad name too long"))
    );
    let mut name = vec![1, 0x0A, (MAX_PAD_NAME_BYTES + 1) as u8];
    name.extend(std::iter::repeat_n(b'n', MAX_PAD_NAME_BYTES + 1));
    assert_eq!(
        decode(&name),
        Err(CodecError::Malformed("pad name too long"))
    );
}

#[test]
fn modifiers_and_scancodes_are_checked_on_encode() {
    let key = Event::Key {
        scancode: 4,
        pressed: true,
        repeat: false,
    };
    assert_eq!(
        encode(&key, 0x8),
        Err(CodecError::Unencodable("unknown modifier bit"))
    );
    assert_eq!(
        encode(
            &Event::Key {
                scancode: 0,
                pressed: true,
                repeat: false,
            },
            0,
        ),
        Err(CodecError::Unencodable("scancode out of the key latch"))
    );
    assert_eq!(
        encode(&Event::Focus(true), 0x1),
        Err(CodecError::Unencodable("modifiers belong to keys only"))
    );
}

#[test]
fn no_single_byte_change_panics_the_decoder() {
    for (event, modifiers) in every_event() {
        let bytes = encode(&event, modifiers).expect("encodes");
        for index in 0..bytes.len() {
            for value in [0x00, 0x01, 0x7f, 0x80, 0xff] {
                let mut changed = bytes.clone();
                changed[index] = value;
                // Accepted or refused, never a panic; an accepted message
                // must encode back to exactly the bytes it came from.
                if let Ok(decoded) = decode(&changed) {
                    assert_eq!(
                        encode(&decoded.event, decoded.modifiers).unwrap(),
                        changed,
                        "{event:?} byte {index}"
                    );
                }
            }
        }
    }
}

#[test]
fn text_is_split_on_character_boundaries() {
    let text = "ażółć🎮ab";
    for limit in 1..=12 {
        let pieces = split_text(text, limit);
        assert_eq!(pieces.concat(), text, "limit {limit}");
        for piece in &pieces {
            // A piece holds whole characters, and is within the limit unless
            // it is one character longer than the limit.
            assert!(
                piece.len() <= limit || piece.chars().count() == 1,
                "{piece:?} at limit {limit}"
            );
        }
    }
    assert_eq!(split_text("", 31), Vec::<&str>::new());
    assert_eq!(split_text("abc", 31), vec!["abc"]);
    assert_eq!(split_text("abcd", 2), vec!["ab", "cd"]);
    assert_eq!(split_text("🎮🎮", 4), vec!["🎮", "🎮"]);
}
