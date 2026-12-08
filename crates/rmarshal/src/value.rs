//! The [`Value`] type — a tree of values read from a Marshal stream.

/// A value read from a Ruby Marshal 4.8 stream.
///
/// The type deliberately covers only the constructs that can appear in RPG
/// Maker data files (`Data/*.rxdata`, `Data/*.rvdata`). Ruby language constructs
/// with no direct counterpart in this enum (classes, modules, regular
/// expressions, `_dump`/`marshal_dump` objects) are mapped to [`Value::Object`]
/// with a fixed class name — the [`parse`](crate::parse) documentation describes
/// the details.
///
/// Floating-point numbers are why the type does not implement `Eq` (only
/// [`PartialEq`]): `NaN` is not equal to itself.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// `nil`.
    Nil,
    /// `true` or `false`.
    Bool(bool),
    /// Integer: `Fixnum`, plus a `Bignum` that fits in `i64`.
    Integer(i64),
    /// Floating-point number.
    Float(f64),
    /// Symbol — the name without the leading colon.
    Symbol(String),
    /// String. Bytes that are not valid UTF-8 are replaced with the `U+FFFD`
    /// replacement character.
    String(String),
    /// Array — element order is preserved.
    Array(Vec<Value>),
    /// Associative array as a list of pairs (order preserved, keys may repeat).
    Hash(Vec<(Value, Value)>),
    /// User object: the class name (without the leading colon) and a list of
    /// `(instance variable name, value)` pairs.
    Object {
        /// Class name, for example `RPG::System`.
        class: String,
        /// Instance variables in order of appearance; names usually start with
        /// `@`.
        ivars: Vec<(String, Value)>,
    },
}

impl Value {
    /// Returns the text for [`Value::String`] and [`Value::Symbol`].
    ///
    /// ```
    /// # use rmarshal::Value;
    /// assert_eq!(Value::String("abc".into()).as_str(), Some("abc"));
    /// assert_eq!(Value::Symbol("abc".into()).as_str(), Some("abc"));
    /// assert_eq!(Value::Nil.as_str(), None);
    /// ```
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::String(text) | Value::Symbol(text) => Some(text),
            _ => None,
        }
    }

    /// Returns the value for [`Value::Integer`].
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Value::Integer(number) => Some(*number),
            _ => None,
        }
    }

    /// Returns the value for [`Value::Float`].
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Value::Float(number) => Some(*number),
            _ => None,
        }
    }

    /// Returns the value for [`Value::Bool`].
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(flag) => Some(*flag),
            _ => None,
        }
    }

    /// Returns the slice for [`Value::Array`].
    pub fn as_array(&self) -> Option<&[Value]> {
        match self {
            Value::Array(items) => Some(items),
            _ => None,
        }
    }

    /// Returns the key–value pairs for [`Value::Hash`].
    pub fn as_hash(&self) -> Option<&[(Value, Value)]> {
        match self {
            Value::Hash(pairs) => Some(pairs),
            _ => None,
        }
    }

    /// Returns `(class name, instance variables)` for [`Value::Object`].
    pub fn as_object(&self) -> Option<(&str, &[(String, Value)])> {
        match self {
            Value::Object { class, ivars } => Some((class.as_str(), ivars)),
            _ => None,
        }
    }

    /// Returns `true` for [`Value::Nil`].
    pub fn is_nil(&self) -> bool {
        matches!(self, Value::Nil)
    }

    /// Returns the class name for [`Value::Object`], otherwise `None`.
    ///
    /// ```
    /// # use rmarshal::Value;
    /// let object = Value::Object { class: "RPG::System".into(), ivars: Vec::new() };
    /// assert_eq!(object.class_name(), Some("RPG::System"));
    /// assert_eq!(Value::Nil.class_name(), None);
    /// ```
    pub fn class_name(&self) -> Option<&str> {
        match self {
            Value::Object { class, .. } => Some(class.as_str()),
            _ => None,
        }
    }

    /// Returns the value of an object's instance variable.
    ///
    /// The name may be given with the `@` (`@game_title`) or without it
    /// (`game_title`) — the comparison ignores a leading `@` on both sides.
    /// Returns `None` for values that are not [`Value::Object`].
    ///
    /// ```
    /// # use rmarshal::Value;
    /// let object = Value::Object {
    ///     class: "RPG::System".into(),
    ///     ivars: vec![("@game_title".into(), Value::String("Gra".into()))],
    /// };
    /// assert_eq!(object.ivar("@game_title").and_then(Value::as_str), Some("Gra"));
    /// assert_eq!(object.ivar("game_title").and_then(Value::as_str), Some("Gra"));
    /// assert_eq!(object.ivar("version_id"), None);
    /// ```
    pub fn ivar(&self, name: &str) -> Option<&Value> {
        let Value::Object { ivars, .. } = self else {
            return None;
        };
        let wanted = name.strip_prefix('@').unwrap_or(name);
        ivars
            .iter()
            .find(|(candidate, _)| candidate.strip_prefix('@').unwrap_or(candidate) == wanted)
            .map(|(_, value)| value)
    }
}
