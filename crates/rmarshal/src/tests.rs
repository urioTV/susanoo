//! Unit tests: Marshal bytes built by hand, with no external fixtures.

use crate::{Error, MAX_DEPTH, MAX_INPUT_SIZE, MAX_NODES, Value, game_title, parse};

/// Joins the fragments into a single buffer.
fn concat(parts: &[&[u8]]) -> Vec<u8> {
    let mut out = Vec::new();
    for part in parts {
        out.extend_from_slice(part);
    }
    out
}

/// Prefixes the content with the 4.8 version header.
fn marshal(parts: &[&[u8]]) -> Vec<u8> {
    concat(&[&[0x04, 0x08], &concat(parts)])
}

/// Encodes a `long` exactly the way `Marshal.dump` does.
fn w_long(value: i64) -> Vec<u8> {
    if value == 0 {
        return vec![0];
    }
    // Per `w_long` in marshal.c: 0 < x < 123 and -124 < x < 0.
    if (1..123).contains(&value) {
        return vec![u8::try_from(value + 5).expect("range 6..=127")];
    }
    if (-123..0).contains(&value) {
        return vec![u8::try_from((value - 5).rem_euclid(256)).expect("negative byte")];
    }
    let negative = value < 0;
    let mut rest = value;
    let mut payload = Vec::new();
    loop {
        payload.push(u8::try_from(rest.rem_euclid(256)).expect("value byte"));
        rest >>= 8;
        if (!negative && rest == 0) || (negative && rest == -1) {
            break;
        }
    }
    let prefix = i8::try_from(payload.len()).expect("short long");
    let prefix = if negative { -prefix } else { prefix };
    let mut out = vec![prefix as u8];
    out.extend_from_slice(&payload);
    out
}

/// Encodes bytes with a length prefix (`String`/`Symbol`).
fn w_bytes(bytes: &[u8]) -> Vec<u8> {
    concat(&[
        &w_long(i64::try_from(bytes.len()).expect("short text")),
        bytes,
    ])
}

/// Symbol definition.
fn sym(name: &str) -> Vec<u8> {
    concat(&[b":", &w_bytes(name.as_bytes())])
}

/// String definition.
fn string(text: &str) -> Vec<u8> {
    concat(&[b"\"", &w_bytes(text.as_bytes())])
}

/// Parses a buffer that must be valid.
fn parse_ok(bytes: &[u8]) -> Value {
    parse(bytes).expect("data should be valid")
}

/// Parses content prefixed with the header.
fn parsed(parts: &[&[u8]]) -> Value {
    parse_ok(&marshal(parts))
}

/// Parses content and expects an error.
fn parsed_err(parts: &[&[u8]]) -> Error {
    parse(&marshal(parts)).expect_err("data should be rejected")
}

#[test]
fn decodes_nil_true_false() {
    assert_eq!(parsed(&[b"0"]), Value::Nil);
    assert_eq!(parsed(&[b"T"]), Value::Bool(true));
    assert_eq!(parsed(&[b"F"]), Value::Bool(false));
}

#[test]
fn decodes_integers() {
    // Values in 0..=122 and -123..=-1 fit in a single byte.
    assert_eq!(parsed(&[b"i", &[0x00]]), Value::Integer(0));
    assert_eq!(parsed(&[b"i", &[0x06]]), Value::Integer(1));
    assert_eq!(parsed(&[b"i", &[0x7f]]), Value::Integer(122));
    assert_eq!(parsed(&[b"i", &[0xfa]]), Value::Integer(-1));
    assert_eq!(parsed(&[b"i", &[0x80]]), Value::Integer(-123));

    // Multi-byte values: a length byte, then little-endian bytes.
    assert_eq!(parsed(&[b"i", &w_long(123)]), Value::Integer(123));
    assert_eq!(parsed(&[b"i", &w_long(255)]), Value::Integer(255));
    assert_eq!(parsed(&[b"i", &w_long(256)]), Value::Integer(256));
    assert_eq!(parsed(&[b"i", &w_long(300)]), Value::Integer(300));
    assert_eq!(parsed(&[b"i", &w_long(-124)]), Value::Integer(-124));
    assert_eq!(parsed(&[b"i", &w_long(-300)]), Value::Integer(-300));
    assert_eq!(
        parsed(&[b"i", &w_long(i64::from(i32::MAX))]),
        Value::Integer(i64::from(i32::MAX))
    );
    assert_eq!(
        parsed(&[b"i", &w_long(-i64::from(i32::MAX))]),
        Value::Integer(-i64::from(i32::MAX))
    );
}

#[test]
fn decodes_floats() {
    let jeden_i_pol = parsed(&[b"f", &w_bytes(b"1.5")]);
    assert_eq!(jeden_i_pol.as_f64(), Some(1.5));

    assert_eq!(
        parsed(&[b"f", &w_bytes(b"inf")]).as_f64(),
        Some(f64::INFINITY)
    );
    assert_eq!(
        parsed(&[b"f", &w_bytes(b"-inf")]).as_f64(),
        Some(f64::NEG_INFINITY)
    );
    assert!(
        parsed(&[b"f", &w_bytes(b"nan")])
            .as_f64()
            .is_some_and(f64::is_nan)
    );
    assert!(matches!(
        parsed_err(&[b"f", &w_bytes(b"1,5")]),
        Error::InvalidFloat(_)
    ));
}

#[test]
fn decodes_bignum() {
    // '+' means a non-negative number; the length is given in 16-bit groups.
    // Groups: 0x0001 and 0x0002 => 1 + (2 << 16) = 131073.
    let dodatnia = concat(&[b"l+", &w_long(2), &[0x01, 0x00, 0x02, 0x00]]);
    assert_eq!(parsed(&[&dodatnia]), Value::Integer(131_073));

    let ujemna = concat(&[b"l-", &w_long(2), &[0x01, 0x00, 0x02, 0x00]]);
    assert_eq!(parsed(&[&ujemna]), Value::Integer(-131_073));

    let jeden = concat(&[b"l-", &w_long(1), &[0x01, 0x00]]);
    assert_eq!(parsed(&[&jeden]), Value::Integer(-1));

    let za_duza = concat(&[b"l+", &w_long(5), &[0xff; 10]]);
    assert!(matches!(parsed_err(&[&za_duza]), Error::IntegerOutOfRange));
}

#[test]
fn decodes_text_and_symbol() {
    assert_eq!(
        parsed(&[b"\"", &w_bytes(b"tekst")]),
        Value::String("tekst".to_string())
    );
    assert_eq!(parsed(&[&sym("nazwa")]), Value::Symbol("nazwa".to_string()));
    assert_eq!(parsed(&[&sym("")]), Value::Symbol(String::new()));
    // Empty string: length 0 fits in a single byte.
    assert_eq!(parsed(&[b"\"", &[0x00]]), Value::String(String::new()));
}

#[test]
fn decodes_invalid_utf8_as_replacement_character() {
    let value = parsed(&[b"\"", &w_bytes(&[0xff, 0x41])]);
    assert_eq!(value, Value::String("\u{fffd}A".to_string()));
}

#[test]
fn decodes_array_and_hash() {
    assert_eq!(parsed(&[b"[", &w_long(0)]), Value::Array(Vec::new()));

    let tablica = parsed(&[b"[", &w_long(3), b"i\x06", b"T", &string("x")]);
    assert_eq!(
        tablica,
        Value::Array(vec![
            Value::Integer(1),
            Value::Bool(true),
            Value::String("x".to_string()),
        ])
    );
    assert_eq!(tablica.as_array().map(<[Value]>::len), Some(3));

    let hasz = parsed(&[
        b"{",
        &w_long(2),
        &sym("a"),
        b"i\x06",
        &sym("b"),
        &string("dwa"),
    ]);
    assert_eq!(
        hasz,
        Value::Hash(vec![
            (Value::Symbol("a".to_string()), Value::Integer(1)),
            (
                Value::Symbol("b".to_string()),
                Value::String("dwa".to_string())
            ),
        ])
    );
    assert_eq!(hasz.as_hash().map(<[(Value, Value)]>::len), Some(2));
}

#[test]
fn decodes_hash_with_default_value() {
    // '}' is a hash with a default value — the default is read but discarded
    // (`Value::Hash` does not store it).
    let value = parsed(&[
        b"}",
        &w_long(1),
        &string("klucz"),
        &string("wartosc"),
        &string("domyslna"),
    ]);
    assert_eq!(
        value,
        Value::Hash(vec![(
            Value::String("klucz".to_string()),
            Value::String("wartosc".to_string())
        )])
    );
}

#[test]
fn decodes_object_with_ivars() {
    let value = parsed(&[
        b"o",
        &sym("RPG::System"),
        &w_long(2),
        &sym("@game_title"),
        &string("Moja gra"),
        &sym("@version_id"),
        b"i\x0d",
    ]);
    assert_eq!(value.class_name(), Some("RPG::System"));
    assert_eq!(
        value.ivar("@game_title").and_then(Value::as_str),
        Some("Moja gra")
    );
    assert_eq!(value.ivar("version_id").and_then(Value::as_i64), Some(8));
    assert_eq!(value.ivar("nie_ma"), None);
    // ivar() only works on objects.
    assert_eq!(Value::Integer(1).ivar("@game_title"), None);
}

#[test]
fn decodes_struct() {
    let value = parsed(&[
        b"S",
        &sym("Punkt"),
        &w_long(2),
        &sym("x"),
        b"i\x06",
        &sym("y"),
        b"i\x07",
    ]);
    assert_eq!(value.class_name(), Some("Punkt"));
    assert_eq!(value.ivar("x").and_then(Value::as_i64), Some(1));
    assert_eq!(value.ivar("y").and_then(Value::as_i64), Some(2));
}

#[test]
fn decodes_object_extended_with_ivars() {
    // 'I' wraps an object and appends extra instance variables.
    let value = parsed(&[
        b"I",
        b"o",
        &sym("X"),
        &w_long(1),
        &sym("@a"),
        b"i\x06",
        &w_long(1),
        &sym("@b"),
        b"i\x07",
    ]);
    assert_eq!(value.class_name(), Some("X"));
    assert_eq!(value.ivar("@a").and_then(Value::as_i64), Some(1));
    assert_eq!(value.ivar("b").and_then(Value::as_i64), Some(2));
}

#[test]
fn decodes_text_with_encoding_ivar() {
    // The exact bytes of `Marshal.dump("Test")` from Ruby: 'I', string, ivar
    // count = 1, symbol :E, value true.
    let ruby = b"\x04\x08I\"\x09Test\x06:\x06ET";
    assert_eq!(parse_ok(ruby), Value::String("Test".to_string()));
    // The same result from our encoder — confirms the `long` encoding matches.
    assert_eq!(
        marshal(&[
            b"I",
            b"\"",
            &w_long(4),
            b"Test",
            &w_long(1),
            &sym("E"),
            b"T",
        ]),
        ruby.to_vec()
    );
}

#[test]
fn decodes_user_subtypes() {
    // 'u' — object serialised by `_dump`.
    let user_defined = parsed(&[b"u", &sym("Walizka"), &w_bytes(b"surowe")]);
    assert_eq!(user_defined.class_name(), Some("Walizka"));
    assert_eq!(
        user_defined.ivar("_dump").and_then(Value::as_str),
        Some("surowe")
    );

    // 'U' — object serialised by `marshal_dump`.
    let user_marshal = parsed(&[b"U", &sym("Walizka"), &string("dane")]);
    assert_eq!(
        user_marshal.ivar("data").and_then(Value::as_str),
        Some("dane")
    );

    // 'd' — `T_DATA` object.
    let user_data = parsed(&[b"d", &sym("Bitmapa"), b"i\x06"]);
    assert_eq!(user_data.class_name(), Some("Bitmapa"));
    assert_eq!(user_data.ivar("data").and_then(Value::as_i64), Some(1));
}

#[test]
fn decodes_regexp_class_and_module() {
    let regexp = parsed(&[b"/", &w_bytes(b"\\d+"), &[0x00]]);
    assert_eq!(regexp.class_name(), Some("Regexp"));
    assert_eq!(regexp.ivar("source").and_then(Value::as_str), Some("\\d+"));
    assert_eq!(regexp.ivar("options").and_then(Value::as_i64), Some(0));

    let klasa = parsed(&[b"c", &w_bytes(b"RPG::System")]);
    assert_eq!(klasa.class_name(), Some("Class"));
    assert_eq!(
        klasa.ivar("name").and_then(Value::as_str),
        Some("RPG::System")
    );

    let modul = parsed(&[b"M", &w_bytes(b"Kernel")]);
    assert_eq!(modul.class_name(), Some("Module"));
    assert_eq!(modul.ivar("name").and_then(Value::as_str), Some("Kernel"));

    // 'e' extends an object with a module — we read the value and skip the name.
    assert_eq!(parsed(&[b"e", &sym("Modul"), b"i\x06"]), Value::Integer(1));

    // 'C' replaces the object's class with the one given in the symbol.
    let z_klasa = parsed(&[b"C", &sym("Moja"), b"o", &sym("Bazowa"), &w_long(0)]);
    assert_eq!(z_klasa.class_name(), Some("Moja"));
}

#[test]
fn resolves_symbol_references() {
    // Array [:a, :a] — the second element is a reference to the symbol at index 0.
    let value = parsed(&[b"[", &w_long(2), &sym("a"), b";", &w_long(0)]);
    assert_eq!(
        value,
        Value::Array(vec![
            Value::Symbol("a".to_string()),
            Value::Symbol("a".to_string())
        ])
    );

    // Symbols used as a class name and an ivar name also go into the symbol
    // table: :Klasa has index 0, :@a index 1, and :a index 2. That is why the
    // reference in the array points at 2.
    let z_klasa = parsed(&[
        b"o",
        &sym("Klasa"),
        &w_long(1),
        &sym("@a"),
        &concat(&[b"[", &w_long(2), &sym("a"), b";", &w_long(2)]),
    ]);
    assert_eq!(
        z_klasa.ivar("@a"),
        Some(&Value::Array(vec![
            Value::Symbol("a".to_string()),
            Value::Symbol("a".to_string())
        ]))
    );
}

#[test]
fn resolves_object_references() {
    // Array [String("x"), <the same>]. The array reserves index 0, so the
    // string has index 1 and that is what the reference points at.
    let value = parsed(&[b"[", &w_long(2), &string("x"), b"@", &w_long(1)]);
    assert_eq!(
        value,
        Value::Array(vec![
            Value::String("x".to_string()),
            Value::String("x".to_string())
        ])
    );
}

#[test]
fn extracts_the_game_title() {
    let bytes = marshal(&[
        b"o",
        &sym("RPG::System"),
        &w_long(3),
        &sym("@game_title"),
        b"I\"",
        &w_long(8),
        b"Moja gra",
        &w_long(1),
        &sym("E"),
        b"T",
        &sym("@version_id"),
        b"i\x0d",
        &sym("@switches"),
        &concat(&[b"[", &w_long(0)]),
    ]);
    assert_eq!(
        game_title(&bytes).expect("valid data"),
        Some("Moja gra".to_string())
    );

    // Valid data without a title.
    assert_eq!(game_title(b"\x04\x08i\x00").expect("valid data"), None);
    assert_eq!(game_title(b"\x04\x08[\x00").expect("valid data"), None);
    // The ivar exists but is not text.
    let inne = marshal(&[b"o", &sym("X"), &w_long(1), &sym("@game_title"), b"i\x06"]);
    assert_eq!(game_title(&inne).expect("valid data"), None);
    // Corrupted data returns an error.
    assert!(matches!(
        game_title(b"\x04\x08o"),
        Err(Error::UnexpectedEof { .. })
    ));
}

#[test]
fn rejects_depth_overflow() {
    let mut body = Vec::new();
    for _ in 0..MAX_DEPTH + 10 {
        body.extend_from_slice(b"[");
        body.extend_from_slice(&w_long(1));
    }
    body.extend_from_slice(b"0");
    assert!(matches!(
        parse(&marshal(&[&body])),
        Err(Error::DepthLimit { limit: MAX_DEPTH })
    ));

    // Shallow nesting must still work.
    let mut ok = Vec::new();
    for _ in 0..16 {
        ok.extend_from_slice(b"[");
        ok.extend_from_slice(&w_long(1));
    }
    ok.extend_from_slice(b"0");
    assert!(parse(&marshal(&[&ok])).is_ok());
}

#[test]
fn rejects_truncated_data() {
    assert!(matches!(
        parse(b"\x04\x08"),
        Err(Error::UnexpectedEof { .. })
    ));
    assert!(matches!(
        parse(&marshal(&[b"["])),
        Err(Error::UnexpectedEof { .. })
    ));
    assert!(matches!(
        parse(&marshal(&[b"i"])),
        Err(Error::UnexpectedEof { .. })
    ));
    // The string declares 4 bytes, but only 2 remain.
    assert!(matches!(
        parse(&marshal(&[b"\"", &w_long(4), b"Te"])),
        Err(Error::LengthExceedsInput { .. })
    ));
    // The array declares 5 elements, but there are none.
    assert!(matches!(
        parse(&marshal(&[b"[", &w_long(5)])),
        Err(Error::LengthExceedsInput { .. })
    ));
    // Negative string length.
    assert!(matches!(
        parse(&marshal(&[b"\"", &w_long(-1)])),
        Err(Error::NegativeLength { .. })
    ));
}

#[test]
fn rejects_invalid_header_and_type() {
    assert!(matches!(
        parse(b"\x04\x09"),
        Err(Error::BadHeader { major: 4, minor: 9 })
    ));
    assert!(matches!(
        parse(b"\x02\x08"),
        Err(Error::BadHeader { major: 2, .. })
    ));
    assert!(matches!(parse(b"\x04"), Err(Error::UnexpectedEof { .. })));
    assert!(matches!(
        parse(b"\x04\x08?"),
        Err(Error::UnknownType { tag: b'?', .. })
    ));
}

#[test]
fn rejects_bad_references() {
    assert!(matches!(
        parse(&marshal(&[b";", &w_long(5)])),
        Err(Error::BadSymbolIndex { index: 5 })
    ));
    assert!(matches!(
        parse(&marshal(&[b"@", &w_long(3)])),
        Err(Error::BadObjectIndex { index: 3 })
    ));
    assert!(matches!(
        parse(&marshal(&[b"[", &w_long(2), &sym("a"), b";", &w_long(-1)])),
        Err(Error::BadSymbolIndex { index: -1 })
    ));
}

#[test]
fn rejects_oversized_data() {
    let bytes = vec![0x04; MAX_INPUT_SIZE + 1];
    assert!(matches!(
        parse(&bytes),
        Err(Error::InputTooLarge {
            limit: MAX_INPUT_SIZE,
            ..
        })
    ));
}

#[test]
fn rejects_too_many_values() {
    // An array with MAX_NODES + 1 `nil` elements — the value count limit.
    let mut body = vec![b'['];
    body.extend_from_slice(&w_long(i64::try_from(MAX_NODES + 1).expect("fits")));
    body.extend(std::iter::repeat_n(b'0', MAX_NODES + 1));
    assert!(matches!(
        parse(&marshal(&[&body])),
        Err(Error::NodeLimit { limit: MAX_NODES })
    ));
}

#[test]
fn accessors_return_expected_values() {
    assert_eq!(Value::String("abc".into()).as_str(), Some("abc"));
    assert_eq!(Value::Symbol("abc".into()).as_str(), Some("abc"));
    assert_eq!(Value::Integer(7).as_i64(), Some(7));
    assert_eq!(Value::Bool(true).as_bool(), Some(true));
    assert_eq!(Value::Float(1.0).as_f64(), Some(1.0));
    assert_eq!(Value::Nil.as_i64(), None);
    assert!(Value::Nil.is_nil());
    assert_eq!(Value::Nil.class_name(), None);
    assert_eq!(
        Value::Object {
            class: "A".into(),
            ivars: Vec::new(),
        }
        .class_name(),
        Some("A")
    );
    assert!(Value::Nil.as_array().is_none());
    assert!(Value::Nil.as_hash().is_none());
    assert!(Value::Nil.as_object().is_none());
}

#[test]
fn describes_errors_with_a_readable_message() {
    let error = Error::BadHeader { major: 1, minor: 2 };
    let text = error.to_string();
    assert!(text.contains("1.2"), "unexpected message: {text}");
    assert!(std::error::Error::source(&error).is_none());

    let io = Error::from(std::io::Error::other("brak dysku"));
    assert!(io.to_string().contains("brak dysku"));
    assert!(std::error::Error::source(&io).is_some());
}

#[test]
fn reads_a_file_from_disk() {
    let dir = std::env::temp_dir();
    let path = dir.join(format!("rmarshal-test-{}.bin", std::process::id()));
    let bytes = marshal(&[
        b"o",
        &sym("S"),
        &w_long(1),
        &sym("@game_title"),
        &string("Plik"),
    ]);
    std::fs::write(&path, &bytes).expect("write temporary file");

    let value = crate::read_file(&path).expect("read temporary file");
    assert_eq!(
        value.ivar("@game_title").and_then(Value::as_str),
        Some("Plik")
    );

    std::fs::remove_file(&path).expect("remove temporary file");

    assert!(matches!(crate::read_file(&path), Err(Error::Io(_))));
}

/// Simple pseudo-random generator (xorshift64*) — no external dependencies.
fn next_random(state: &mut u64) -> u64 {
    let mut x = *state;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    *state = x;
    x.wrapping_mul(0x2545_f491_4f6c_dd1d)
}

#[test]
fn does_not_panic_on_corrupted_data() {
    // A valid object dump with a title, an array and a string with an encoding ivar.
    let valid = marshal(&[
        b"o",
        &sym("RPG::System"),
        &w_long(3),
        &sym("@game_title"),
        b"I\"",
        &w_long(3),
        b"Gra",
        &w_long(1),
        &sym("E"),
        b"T",
        &sym("@elements"),
        &concat(&[b"[", &w_long(2), &string("x"), b"@", &w_long(1)]),
        &sym("@version_id"),
        b"i\x0d",
    ]);
    assert!(parse(&valid).is_ok(), "the reference dump must parse");

    // Every prefix (data truncated anywhere) must give an error, not a panic.
    for end in 0..valid.len() {
        let _ = parse(&valid[..end]);
    }

    // Single corrupted bytes.
    let mut state = 0x1234_5678_9abc_def0_u64;
    for _ in 0..2000 {
        let mut broken = valid.clone();
        let index = usize::try_from(next_random(&mut state) % broken.len() as u64).expect("fits");
        broken[index] ^= u8::try_from(next_random(&mut state) % 256).expect("byte");
        let _ = parse(&broken);
    }

    // Random buffers after a valid header.
    for _ in 0..2000 {
        let len = usize::try_from(next_random(&mut state) % 96).expect("fits");
        let body: Vec<u8> = (0..len)
            .map(|_| u8::try_from(next_random(&mut state) % 256).expect("byte"))
            .collect();
        let _ = parse(&marshal(&[&body]));
    }

    // Random buffers without a valid header.
    for _ in 0..500 {
        let len = usize::try_from(next_random(&mut state) % 64).expect("fits");
        let raw: Vec<u8> = (0..len)
            .map(|_| u8::try_from(next_random(&mut state) % 256).expect("byte"))
            .collect();
        let _ = parse(&raw);
    }
}
