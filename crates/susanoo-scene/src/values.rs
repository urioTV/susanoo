//! Renderer-independent RGSS value records shared by native and WASI bindings.

/// The fourth channel of a `Color`, and of a `Tone`: its alpha, and its gray.
const FOURTH: usize = 3;

/// Which of an object's four channels an operation addresses: `MKXPZ_ETC_RED`
/// to `MKXPZ_ETC_ALPHA` (`MKXPZ_ETC_GRAY`), in the order they are stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    Red,
    Green,
    Blue,
    Fourth,
}

impl Channel {
    /// The channel an index from the ABI names; `None` for anything else,
    /// which the engine never sends.
    pub fn from_abi(index: i32) -> Option<Channel> {
        match index {
            0 => Some(Channel::Red),
            1 => Some(Channel::Green),
            2 => Some(Channel::Blue),
            3 => Some(Channel::Fourth),
            _ => None,
        }
    }

    /// The index this channel is stored at.
    pub fn index(self) -> usize {
        match self {
            Channel::Red => 0,
            Channel::Green => 1,
            Channel::Blue => 2,
            Channel::Fourth => FOURTH,
        }
    }
}

/// Which of a `Rect`'s four fields an operation addresses:
/// `MKXPZ_ETC_X` to `MKXPZ_ETC_HEIGHT`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    X,
    Y,
    Width,
    Height,
}

impl Field {
    /// The field an index from the ABI names; `None` for anything else.
    pub fn from_abi(index: i32) -> Option<Field> {
        match index {
            0 => Some(Field::X),
            1 => Some(Field::Y),
            2 => Some(Field::Width),
            3 => Some(Field::Height),
            _ => None,
        }
    }

    /// The index this field is stored at.
    pub fn index(self) -> usize {
        match self {
            Field::X => 0,
            Field::Y => 1,
            Field::Width => 2,
            Field::Height => 3,
        }
    }
}

/// `util.h`'s `clamp`: the value unless it is outside the range. A NaN passes
/// through, as it does there (and so into the normalised form).
fn clamp(value: f64, min: f64, max: f64) -> f64 {
    if value < min {
        min
    } else if value > max {
        max
    } else {
        value
    }
}

/// An RGSS `Color`: four channels as given and the normalised form the
/// renderer reads.
#[derive(Clone, Copy, Debug, Default)]
pub struct Color {
    channels: [f64; 4],
    normalised: [f32; 4],
}

impl Color {
    /// A colour from its four channels (`Color.new`): the normalised form is
    /// `channel / 255`, not clamped.
    pub fn new(channels: [f64; 4]) -> Self {
        let mut color = Color {
            channels,
            normalised: [0.0; 4],
        };
        color.derive();
        color
    }

    /// A colour as an engine object held it before the host installed its
    /// table: both forms, taken as they are.
    pub fn from_state(channels: [f64; 4], normalised: [f32; 4]) -> Self {
        Color {
            channels,
            normalised,
        }
    }

    /// `Color::updateInternal`: `channel / 255` in `f64`, stored as `f32`.
    fn derive(&mut self) {
        for (slot, channel) in self.normalised.iter_mut().zip(self.channels) {
            *slot = (channel / 255.0) as f32;
        }
    }

    /// The channels as given.
    pub fn channels(&self) -> [f64; 4] {
        self.channels
    }

    /// The normalised form, as the renderer reads it.
    pub fn normalised(&self) -> [f32; 4] {
        self.normalised
    }

    /// `Color#set`: the channels as given, the normalised form derived from
    /// them without clamping.
    pub fn set(&mut self, channels: [f64; 4]) {
        self.channels = channels;
        self.derive();
    }

    /// `Color#red=` and the others: the channel as given, its normalised form
    /// clamped to `0..=255`.
    pub fn set_channel(&mut self, channel: Channel, value: f64) {
        let index = channel.index();
        self.channels[index] = value;
        self.normalised[index] = (clamp(value, 0.0, 255.0) / 255.0) as f32;
    }
}

/// `Color#==` and its aliases: the channels as given, the normalised form not
/// compared.
impl PartialEq for Color {
    fn eq(&self, other: &Color) -> bool {
        self.channels == other.channels
    }
}

/// An RGSS `Tone`: four channels as given and the normalised form the renderer
/// reads.
#[derive(Clone, Copy, Debug, Default)]
pub struct Tone {
    channels: [f64; 4],
    normalised: [f32; 4],
}

impl Tone {
    /// A tone from its four channels (`Tone.new`): the normalised form is
    /// clamped, and every value notifies.
    pub fn new(channels: [f64; 4]) -> Self {
        let mut tone = Tone {
            channels,
            normalised: [0.0; 4],
        };
        tone.derive();
        tone
    }

    /// A tone as an engine object held it before the host installed its table.
    pub fn from_state(channels: [f64; 4], normalised: [f32; 4]) -> Self {
        Tone {
            channels,
            normalised,
        }
    }

    /// The normalised form of one channel, as `Tone::updateInternal` and the
    /// setters compute it: clamped, divided in `f32`.
    fn normalised_of(index: usize, value: f64) -> f32 {
        let (min, max) = if index == FOURTH {
            (0.0, 255.0)
        } else {
            (-255.0, 255.0)
        };
        clamp(value, min, max) as f32 / 255.0
    }

    /// `Tone::updateInternal`: every channel clamped, divided in `f32`.
    fn derive(&mut self) {
        for (index, (slot, channel)) in self.normalised.iter_mut().zip(self.channels).enumerate() {
            *slot = Tone::normalised_of(index, channel);
        }
    }

    /// The channels as given.
    pub fn channels(&self) -> [f64; 4] {
        self.channels
    }

    /// The normalised form, as the renderer reads it.
    pub fn normalised(&self) -> [f32; 4] {
        self.normalised
    }

    /// `Tone#set`: the channels as given, the normalised form clamped.
    pub fn set(&mut self, channels: [f64; 4]) {
        self.channels = channels;
        self.derive();
    }

    /// `Tone#red=` and the others: the channel as given, its normalised form
    /// clamped.
    pub fn set_channel(&mut self, channel: Channel, value: f64) {
        let index = channel.index();
        self.channels[index] = value;
        self.normalised[index] = Tone::normalised_of(index, value);
    }
}

/// `Tone#==` and its aliases: the channels as given.
impl PartialEq for Tone {
    fn eq(&self, other: &Tone) -> bool {
        self.channels == other.channels
    }
}

/// An RGSS `Rect`: four integers, stored as given.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Rect {
    pub fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    /// x, y, width, height.
    pub fn values(&self) -> [i32; 4] {
        [self.x, self.y, self.width, self.height]
    }

    /// Assigns every field without comparing them: the engine's
    /// `rect = other` and `rect = IntRect(...)`.
    pub fn assign(&mut self, values: [i32; 4]) {
        [self.x, self.y, self.width, self.height] = values;
    }

    /// `Rect#set`: 1 when something changed, which is when the engine
    /// notifies.
    pub fn set(&mut self, values: [i32; 4]) -> bool {
        if self.values() == values {
            return false;
        }
        self.assign(values);
        true
    }

    /// `Rect#x=` and the others: whether the field changed.
    pub fn set_field(&mut self, field: Field, value: i32) -> bool {
        if self.values()[field.index()] == value {
            return false;
        }
        self.assign_field(field, value);
        true
    }

    fn assign_field(&mut self, field: Field, value: i32) {
        match field {
            Field::X => self.x = value,
            Field::Y => self.y = value,
            Field::Width => self.width = value,
            Field::Height => self.height = value,
        }
    }

    /// `Rect#empty`: 1 when the rectangle was not all zeros already. This is
    /// not [`Rect::is_empty`]: a rectangle 0 wide but not zero-valued is
    /// zeroed here (and the engine notifies for it).
    pub fn empty(&mut self) -> bool {
        if self.values() == [0; 4] {
            return false;
        }
        self.assign([0; 4]);
        true
    }

    /// `Rect#empty?`.
    pub fn is_empty(&self) -> bool {
        !(self.width != 0 && self.height != 0)
    }
}
