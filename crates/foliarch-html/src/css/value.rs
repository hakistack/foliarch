//! Values that many properties share: lengths, colours and gradients.

use cssparser::color::{parse_hash_color, parse_named_color};
use cssparser::{BasicParseError, ParseError, Parser, Token};
use foliarch_core::word::Rgb;

pub(crate) type Parsed<T> = Result<T, ParseError<()>>;

/// The value does not have the form that a property needs.
pub(crate) fn wrong<T>() -> Parsed<T> {
    Err(ParseError::unexpected_token())
}

/// What lengths can be relative to, in pixels.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Units {
    /// Font size of the element.
    pub em: f32,
    /// Font size of the element `html`.
    pub rem: f32,
    /// Width and height of the area inside the margins of a page.
    pub viewport: [f32; 2],
    /// Width of a zero and height of an `x` as fractions of the font size.
    pub zero: f32,
    pub x: f32,
}

impl Units {
    /// Units without a known font. Half of its size stands in for its measures, as the
    /// specification allows.
    pub fn new(em: f32, rem: f32, viewport: [f32; 2]) -> Self {
        Self {
            em,
            rem,
            viewport,
            zero: 0.5,
            x: 0.5,
        }
    }
}

/// Whether a value has a unit that depends on the measures of the font.
pub(crate) fn has_font_units(value: &str) -> bool {
    let mut bytes = value.as_bytes().windows(3).enumerate();
    bytes.any(|(at, own)| {
        let is_unit = own[1..].eq_ignore_ascii_case(b"ch") || own[1..].eq_ignore_ascii_case(b"ex");
        let goes_on = value.as_bytes().get(at + 3);
        (own[0].is_ascii_digit() || own[0] == b'.')
            && is_unit
            && goes_on.is_none_or(|next| !next.is_ascii_alphanumeric())
    })
}

/// Pixels in one unit of a length.
fn pixels(unit: &str, units: &Units) -> Option<f32> {
    let [width, height] = units.viewport;
    Some(match &*unit.to_ascii_lowercase() {
        "px" => 1.0,
        "pt" => 96.0 / 72.0,
        "pc" => 16.0,
        "in" => 96.0,
        "cm" => 96.0 / 2.54,
        "mm" => 96.0 / 25.4,
        "q" => 96.0 / 101.6,
        "em" => units.em,
        "rem" => units.rem,
        "ch" => units.em * units.zero,
        "ex" => units.em * units.x,
        "vw" | "svw" | "lvw" | "dvw" | "vi" => width / 100.0,
        "vh" | "svh" | "lvh" | "dvh" | "vb" => height / 100.0,
        "vmin" => width.min(height) / 100.0,
        "vmax" => width.max(height) / 100.0,
        _ => return None,
    })
}

/// Pixels and a fraction of a length that only the layout knows.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Linear {
    pub px: f32,
    pub fraction: f32,
}

impl Linear {
    fn at(self, basis: f32) -> f32 {
        self.px + self.fraction * basis
    }

    fn plus(self, other: Self) -> Self {
        Self {
            px: self.px + other.px,
            fraction: self.fraction + other.fraction,
        }
    }

    fn times(self, factor: f32) -> Self {
        Self {
            px: self.px * factor,
            fraction: self.fraction * factor,
        }
    }
}

/// A length that can depend on the size of another box.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Length {
    value: Linear,
    /// It is never less than this one.
    least: Option<Linear>,
    /// Nor more than this one, unless that is less than `least`.
    most: Option<Linear>,
}

impl Length {
    pub const ZERO: Self = Self::px(0.0);

    pub const fn px(px: f32) -> Self {
        Self::linear(Linear { px, fraction: 0.0 })
    }

    pub const fn fraction(fraction: f32) -> Self {
        Self::linear(Linear { px: 0.0, fraction })
    }

    const fn linear(value: Linear) -> Self {
        Self {
            value,
            least: None,
            most: None,
        }
    }

    /// Its size if the length that it depends on has this one.
    pub fn at(self, basis: f32) -> f32 {
        let value = self.value.at(basis);
        let value = self.most.map_or(value, |most| value.min(most.at(basis)));
        self.least.map_or(value, |least| value.max(least.at(basis)))
    }

    /// Its size if it depends on nothing.
    pub fn fixed(self) -> Option<f32> {
        self.as_linear()
            .filter(|own| own.fraction == 0.0)
            .map(|own| own.px)
    }

    /// Pixels and a fraction, if that is all.
    pub fn as_linear(self) -> Option<Linear> {
        (self.least.is_none() && self.most.is_none()).then_some(self.value)
    }

    fn map(self, change: impl Fn(Linear) -> Linear) -> Self {
        Self {
            value: change(self.value),
            least: self.least.map(&change),
            most: self.most.map(&change),
        }
    }
}

/// A part of a formula in `calc()`.
#[derive(Clone, Copy)]
enum Term {
    Number(f32),
    Length(Length),
}

fn sum(input: &mut Parser, units: &Units) -> Parsed<Term> {
    let mut left = product(input, units)?;
    loop {
        let start = input.state();
        let sign = match input.next() {
            Ok(Token::Delim('+')) => 1.0,
            Ok(Token::Delim('-')) => -1.0,
            _ => {
                input.reset(&start);
                return Ok(left);
            }
        };
        left = match (left, product(input, units)?) {
            (Term::Number(a), Term::Number(b)) => Term::Number(a + sign * b),
            (Term::Length(a), Term::Length(b)) => Term::Length(match b.as_linear() {
                Some(b) => a.map(|a| a.plus(b.times(sign))),
                None => match a.as_linear() {
                    Some(a) if sign > 0.0 => b.map(|b| b.plus(a)),
                    _ => return wrong(),
                },
            }),
            _ => return wrong(),
        };
    }
}

fn product(input: &mut Parser, units: &Units) -> Parsed<Term> {
    let mut left = term(input, units)?;
    loop {
        let start = input.state();
        let divides = match input.next() {
            Ok(Token::Delim('*')) => false,
            Ok(Token::Delim('/')) => true,
            _ => {
                input.reset(&start);
                return Ok(left);
            }
        };
        let (length, factor) = match (left, term(input, units)?) {
            (Term::Number(a), Term::Number(b)) => {
                left = Term::Number(if divides { a / b } else { a * b });
                continue;
            }
            (Term::Length(a), Term::Number(b)) => (a, if divides { 1.0 / b } else { b }),
            (Term::Number(a), Term::Length(b)) if !divides => (b, a),
            _ => return wrong(),
        };
        // A negative factor would turn the limits around.
        if !factor.is_finite() || factor < 0.0 && length.as_linear().is_none() {
            return wrong();
        }
        left = Term::Length(length.map(|own| own.times(factor)));
    }
}

fn term(input: &mut Parser, units: &Units) -> Parsed<Term> {
    Ok(match input.next()?.clone() {
        Token::Number { value, .. } => Term::Number(value),
        Token::Percentage { unit_value, .. } => Term::Length(Length::fraction(unit_value)),
        Token::Dimension { value, unit, .. } => match pixels(&unit, units) {
            Some(px) => Term::Length(Length::px(value * px)),
            None => return wrong(),
        },
        Token::ParenthesisBlock => input.parse_nested_block(|input| sum(input, units))?,
        Token::Function(name) => {
            let name = name.to_ascii_lowercase();
            input.parse_nested_block(|input| function(&name, input, units))?
        }
        _ => return wrong(),
    })
}

fn function(name: &str, input: &mut Parser, units: &Units) -> Parsed<Term> {
    if matches!(name, "calc" | "-webkit-calc") {
        return sum(input, units);
    }
    let all = input.parse_comma_separated(|input| sum(input, units))?;
    let numbers: Option<Vec<f32>> = all
        .iter()
        .map(|term| match term {
            Term::Number(number) => Some(*number),
            Term::Length(_) => None,
        })
        .collect();
    if let Some(all) = numbers {
        return Ok(Term::Number(match (name, all.as_slice()) {
            ("min", _) => all.iter().copied().fold(f32::INFINITY, f32::min),
            ("max", _) => all.iter().copied().fold(f32::NEG_INFINITY, f32::max),
            ("clamp", [least, value, most]) => value.min(*most).max(*least),
            _ => return wrong(),
        }));
    }
    let lengths: Option<Vec<Length>> = all
        .iter()
        .map(|term| match term {
            Term::Length(length) => Some(*length),
            Term::Number(_) => None,
        })
        .collect();
    let Some(all) = lengths else { return wrong() };
    let is_min = match name {
        "min" => true,
        "max" => false,
        "clamp" if all.len() == 3 => {
            let most = limited(all[1], all[2], true)?;
            return Ok(Term::Length(limited(most, all[0], false)?));
        }
        _ => return wrong(),
    };
    let mut all = all.into_iter();
    let Some(first) = all.next() else {
        return wrong();
    };
    all.try_fold(first, |length, other| limited(length, other, is_min))
        .map(Term::Length)
}

/// The smaller or larger one of two lengths.
fn limited(length: Length, other: Length, is_min: bool) -> Parsed<Length> {
    let pick = |a: f32, b: f32| if is_min { a.min(b) } else { a.max(b) };
    if let (Some(a), Some(b)) = (length.fixed(), other.fixed()) {
        return Ok(Length::px(pick(a, b)));
    }
    let Some(limit) = other.as_linear() else {
        return match length.as_linear() {
            Some(_) => limited(other, length, is_min),
            None => wrong(),
        };
    };
    match (is_min, length.least, length.most) {
        (true, None, None) => Ok(Length {
            most: Some(limit),
            ..length
        }),
        (false, None, _) => Ok(Length {
            least: Some(limit),
            ..length
        }),
        _ => wrong(),
    }
}

/// Reads a length or a percentage.
pub(crate) fn length(input: &mut Parser, units: &Units) -> Parsed<Length> {
    match term(input, units)? {
        Term::Length(length) => Ok(length),
        Term::Number(0.0) => Ok(Length::ZERO),
        Term::Number(_) => wrong(),
    }
}

/// Reads a length that depends on no other box.
pub(crate) fn fixed(input: &mut Parser, units: &Units) -> Parsed<f32> {
    match length(input, units)?.fixed() {
        Some(px) => Ok(px),
        None => wrong(),
    }
}

/// Reads a number, which can be a formula.
pub(crate) fn number(input: &mut Parser, units: &Units) -> Parsed<f32> {
    match term(input, units)? {
        Term::Number(number) => Ok(number),
        Term::Length(_) => wrong(),
    }
}

/// Reads a number or a percentage, which stands for a fraction.
pub(crate) fn fraction(input: &mut Parser, units: &Units) -> Parsed<f32> {
    match term(input, units)? {
        Term::Number(number) => Ok(number),
        Term::Length(length) => match length.as_linear() {
            Some(Linear { px: 0.0, fraction }) => Ok(fraction),
            _ => wrong(),
        },
    }
}

/// Reads an angle in degrees.
pub(crate) fn angle(input: &mut Parser) -> Parsed<f32> {
    Ok(match input.next()? {
        Token::Number { value: 0.0, .. } => 0.0,
        Token::Dimension { value, unit, .. } => match &*unit.to_ascii_lowercase() {
            "deg" => *value,
            "grad" => value * 0.9,
            "rad" => value.to_degrees(),
            "turn" => value * 360.0,
            _ => return wrong(),
        },
        _ => return wrong(),
    })
}

/// A colour with its opacity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Color {
    pub rgb: Rgb,
    /// From 0, invisible, to 1.
    pub opacity: f32,
}

impl Color {
    pub const BLACK: Self = Self::opaque(0, 0, 0);
    pub const NONE: Self = Self {
        rgb: Rgb(0, 0, 0),
        opacity: 0.0,
    };

    pub const fn opaque(r: u8, g: u8, b: u8) -> Self {
        Self {
            rgb: Rgb(r, g, b),
            opacity: 1.0,
        }
    }

    /// From parts between 0 and 1.
    fn from_parts([r, g, b]: [f32; 3], opacity: f32) -> Self {
        let part = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
        Self {
            rgb: Rgb(part(r), part(g), part(b)),
            opacity: opacity.clamp(0.0, 1.0),
        }
    }

    fn parts(self) -> [f32; 3] {
        let Rgb(r, g, b) = self.rgb;
        [r, g, b].map(|part| f32::from(part) / 255.0)
    }

    pub fn is_visible(self) -> bool {
        self.opacity > 0.0
    }

    /// The colour of a side of a border that seems to be in the shade or in the light, as
    /// browsers have it.
    pub fn shaded(self, is_dark: bool) -> Self {
        let scaled = |own: Self, change: f32| {
            let parts = own.parts();
            let most = parts.into_iter().fold(0.0, f32::max);
            if most == 0.0 {
                return Self {
                    rgb: Rgb(0x54, 0x54, 0x54),
                    ..own
                };
            }
            let factor = (most + change).clamp(0.0, 1.0) / most;
            Self::from_parts(parts.map(|part| part * factor), own.opacity)
        };
        let light = |own: Self| scaled(own, 0.33);
        // Nothing would be darker than what is nearly black.
        let is_black = self
            .parts()
            .into_iter()
            .map(|part| part * part)
            .sum::<f32>()
            < 0.047;
        match (is_dark, is_black) {
            (true, false) => scaled(self, -0.33),
            (false, false) => light(self),
            (true, true) => light(self),
            (false, true) => light(light(self)),
        }
    }
}

/// Reads a colour; none is the colour of the text.
pub(crate) fn color(input: &mut Parser) -> Parsed<Option<Color>> {
    let token = input.next()?.clone();
    Ok(Some(match token {
        Token::Hash(value) | Token::IDHash(value) => match parse_hash_color(value.as_bytes()) {
            Ok((r, g, b, opacity)) => Color {
                rgb: Rgb(r, g, b),
                opacity,
            },
            Err(()) => return wrong(),
        },
        Token::Ident(name) => match &*name.to_ascii_lowercase() {
            "transparent" => Color::NONE,
            "currentcolor" => return Ok(None),
            "canvas" | "field" => Color::opaque(255, 255, 255),
            "canvastext" | "fieldtext" | "buttontext" => Color::BLACK,
            name => match parse_named_color(name) {
                Ok((r, g, b)) => Color::opaque(r, g, b),
                Err(()) => return wrong(),
            },
        },
        Token::Function(name) => {
            let name = name.to_ascii_lowercase();
            return input.parse_nested_block(|input| color_function(&name, input));
        }
        _ => return wrong(),
    }))
}

/// One part of a colour: a number, a percentage of `whole`, or `none`.
fn color_part(input: &mut Parser, whole: f32) -> Parsed<f32> {
    if input.try_parse(|i| i.expect_ident_matching("none")).is_ok() {
        return Ok(0.0);
    }
    let units = Units::new(0.0, 0.0, [0.0; 2]);
    match term(input, &units)? {
        Term::Number(number) => Ok(number),
        Term::Length(length) => Ok(length.at(whole)),
    }
}

fn hue(input: &mut Parser) -> Parsed<f32> {
    let start = input.state();
    if let Ok(angle) = angle(input) {
        return Ok(angle);
    }
    input.reset(&start);
    color_part(input, 360.0)
}

fn color_function(name: &str, input: &mut Parser) -> Parsed<Option<Color>> {
    let comma = |input: &mut Parser| {
        let _ = input.try_parse(Parser::expect_comma);
    };
    let opacity = |input: &mut Parser| -> Parsed<f32> {
        if input.is_exhausted() {
            return Ok(1.0);
        }
        if input.try_parse(|i| i.expect_delim('/')).is_err() {
            input.expect_comma()?;
        }
        color_part(input, 1.0)
    };
    let three = |input: &mut Parser, whole: [f32; 3], hue_at: Option<usize>| {
        let mut parts = [0.0; 3];
        for (index, part) in parts.iter_mut().enumerate() {
            if index > 0 {
                comma(input);
            }
            *part = match hue_at == Some(index) {
                true => hue(input)?,
                false => color_part(input, whole[index])?,
            };
        }
        Parsed::Ok(parts)
    };
    let (rgb, opacity) = match name {
        "rgb" | "rgba" => {
            let parts = three(input, [255.0; 3], None)?;
            (parts.map(|part| part / 255.0), opacity(input)?)
        }
        "hsl" | "hsla" => {
            let [hue, s, l] = three(input, [100.0; 3], Some(0))?;
            (from_hsl(hue, s / 100.0, l / 100.0), opacity(input)?)
        }
        "hwb" => {
            let [hue, white, black] = three(input, [100.0; 3], Some(0))?;
            let (white, black) = (white / 100.0, black / 100.0);
            let whole = (white + black).max(1.0);
            let (white, black) = (white / whole, black / whole);
            let rgb = from_hsl(hue, 1.0, 0.5);
            let rgb = rgb.map(|part| part * (1.0 - white - black) + white);
            (rgb, opacity(input)?)
        }
        "oklab" => {
            let lab = three(input, [1.0, 0.4, 0.4], None)?;
            (from_oklab(lab), opacity(input)?)
        }
        "oklch" => {
            let [l, chroma, hue] = three(input, [1.0, 0.4, 360.0], Some(2))?;
            let (sin, cos) = hue.to_radians().sin_cos();
            (from_oklab([l, chroma * cos, chroma * sin]), opacity(input)?)
        }
        "color" => {
            input.expect_ident_matching("srgb")?;
            (three(input, [1.0; 3], None)?, opacity(input)?)
        }
        "color-mix" => return color_mix(input),
        _ => return wrong(),
    };
    Ok(Some(Color::from_parts(rgb, opacity)))
}

/// Mixes two colours in sRGB, whatever space the function names.
fn color_mix(input: &mut Parser) -> Parsed<Option<Color>> {
    input.expect_ident_matching("in")?;
    input.expect_ident()?;
    let _ = input.try_parse(Parser::expect_ident_cloned);
    let one = |input: &mut Parser| -> Parsed<(Color, Option<f32>)> {
        input.expect_comma()?;
        let before = input.try_parse(Parser::expect_percentage).ok();
        let Some(own) = color(input)? else {
            return wrong();
        };
        let after = input.try_parse(Parser::expect_percentage).ok();
        Ok((own, before.or(after)))
    };
    let (first, a) = one(input)?;
    let (second, b) = one(input)?;
    let (a, b) = match (a, b) {
        (Some(a), Some(b)) => (a, b),
        (Some(a), None) => (a, 1.0 - a),
        (None, Some(b)) => (1.0 - b, b),
        (None, None) => (0.5, 0.5),
    };
    let whole = a + b;
    if whole <= 0.0 {
        return wrong();
    }
    let (a, b) = (a / whole, b / whole);
    let opacity = first.opacity * a + second.opacity * b;
    let (x, y) = (first.parts(), second.parts());
    let part = |i: usize| {
        let mixed = x[i] * first.opacity * a + y[i] * second.opacity * b;
        mixed / opacity.max(f32::EPSILON)
    };
    let rgb = [0, 1, 2].map(part);
    Ok(Some(Color::from_parts(rgb, opacity * whole.min(1.0))))
}

fn from_hsl(hue: f32, saturation: f32, light: f32) -> [f32; 3] {
    let (saturation, light) = (saturation.clamp(0.0, 1.0), light.clamp(0.0, 1.0));
    let reach = saturation * light.min(1.0 - light);
    [0.0, 8.0, 4.0].map(|n: f32| {
        let k = (n + hue / 30.0).rem_euclid(12.0);
        light - reach * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
    })
}

/// By the formulas of CSS Color 4.
fn from_oklab([l, a, b]: [f32; 3]) -> [f32; 3] {
    let cube = |x: f32| x * x * x;
    let x = cube(l + 0.396_337_78 * a + 0.215_803_76 * b);
    let y = cube(l - 0.105_561_346 * a - 0.063_854_17 * b);
    let z = cube(l - 0.089_484_18 * a - 1.291_485_5 * b);
    let linear = [
        4.076_741_7 * x - 3.307_711_6 * y + 0.230_969_94 * z,
        -1.268_438 * x + 2.609_757_4 * y - 0.341_319_4 * z,
        -0.004_196_086_3 * x - 0.703_418_6 * y + 1.707_614_7 * z,
    ];
    linear.map(|part| match part > 0.003_130_8 {
        true => 1.055 * part.powf(1.0 / 2.4) - 0.055,
        false => 12.92 * part,
    })
}

/// An image that a style sheet names or describes.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Image {
    Address(String),
    Gradient(Gradient),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Gradient {
    pub shape: GradientShape,
    /// Colours; none is that of the text. Positions follow from the others if they have
    /// none.
    pub stops: Vec<(Option<Color>, Option<Length>)>,
    pub repeats: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum GradientShape {
    /// Degrees clockwise from upwards.
    Angle(f32),
    /// To a side or corner: -1 for left or top, 1 for right or bottom.
    Towards([i8; 2]),
    /// Outwards from a point.
    Around {
        center: [Length; 2],
        is_circle: bool,
        reach: Reach,
    },
    /// Clockwise around a point, from an angle in degrees.
    Turning { center: [Length; 2], from: f32 },
}

/// Where the last colour of a gradient around a point is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Reach {
    ClosestSide,
    ClosestCorner,
    FarthestSide,
    FarthestCorner,
    Sizes([Length; 2]),
}

/// Reads `url()` or a gradient.
pub(crate) fn image(input: &mut Parser, units: &Units) -> Parsed<Image> {
    if let Ok(url) = input.try_parse(Parser::expect_url) {
        return Ok(Image::Address(url.to_string()));
    }
    let name = input.expect_function()?.to_ascii_lowercase();
    let name = name.strip_prefix("-webkit-").unwrap_or(&name).to_owned();
    let (plain, repeats) = match name.strip_prefix("repeating-") {
        Some(plain) => (plain, true),
        None => (&*name, false),
    };
    let center = [Length::fraction(0.5); 2];
    let usual = match plain {
        "linear-gradient" => GradientShape::Angle(180.0),
        "radial-gradient" => GradientShape::Around {
            center,
            is_circle: false,
            reach: Reach::FarthestCorner,
        },
        "conic-gradient" => GradientShape::Turning { center, from: 0.0 },
        _ => return wrong(),
    };
    let turns = matches!(usual, GradientShape::Turning { .. });
    input.parse_nested_block(|input| {
        let shape = input.try_parse(|input| match usual {
            GradientShape::Around { .. } => around(input, units),
            GradientShape::Turning { .. } => turning(input, units),
            _ => direction(input),
        });
        let shape = match shape {
            Ok(shape) => {
                input.expect_comma()?;
                shape
            }
            Err(_) => usual,
        };
        // An angle is a part of the whole turn.
        let place = |input: &mut Parser| match input.try_parse(angle) {
            Ok(angle) if turns => Ok(Length::fraction(angle / 360.0)),
            _ => length(input, units),
        };
        let mut stops = Vec::new();
        input.parse_comma_separated(|input| {
            // A position on its own moves the middle between two colours.
            let color = color(input)?;
            let mut count = 0;
            while let Ok(at) = input.try_parse(place) {
                stops.push((color, Some(at)));
                count += 1;
            }
            match count {
                0 => stops.push((color, None)),
                1 | 2 => {}
                _ => return wrong(),
            }
            Parsed::Ok(())
        })?;
        if stops.len() < 2 {
            return wrong();
        }
        Ok(Image::Gradient(Gradient {
            shape,
            stops,
            repeats,
        }))
    })
}

fn direction(input: &mut Parser) -> Parsed<GradientShape> {
    if let Ok(angle) = input.try_parse(angle) {
        return Ok(GradientShape::Angle(angle));
    }
    input.expect_ident_matching("to")?;
    let mut to = [0, 0];
    while let Ok(side) = input.try_parse(Parser::expect_ident_cloned) {
        match &*side.to_ascii_lowercase() {
            "left" => to[0] = -1,
            "right" => to[0] = 1,
            "top" => to[1] = -1,
            "bottom" => to[1] = 1,
            _ => return wrong(),
        }
    }
    match to {
        [0, 0] => wrong(),
        _ => Ok(GradientShape::Towards(to)),
    }
}

fn around(input: &mut Parser, units: &Units) -> Parsed<GradientShape> {
    let mut is_circle = None;
    let mut reach = None;
    let mut center = None;
    while !input.is_exhausted() {
        if let Ok(first) = input.try_parse(|input| length(input, units)) {
            let second = input.try_parse(|input| length(input, units)).ok();
            is_circle = is_circle.or(Some(second.is_none()));
            reach = Some(Reach::Sizes([first, second.unwrap_or(first)]));
            continue;
        }
        let Ok(word) = input.try_parse(Parser::expect_ident_cloned) else {
            break;
        };
        match &*word.to_ascii_lowercase() {
            "circle" => is_circle = Some(true),
            "ellipse" => is_circle = Some(false),
            "closest-side" => reach = Some(Reach::ClosestSide),
            "closest-corner" => reach = Some(Reach::ClosestCorner),
            "farthest-side" => reach = Some(Reach::FarthestSide),
            "farthest-corner" => reach = Some(Reach::FarthestCorner),
            "at" => {
                center = Some(position(input, units)?);
                break;
            }
            _ => return wrong(),
        }
    }
    if is_circle.is_none() && reach.is_none() && center.is_none() {
        return wrong();
    }
    Ok(GradientShape::Around {
        center: center.unwrap_or([Length::fraction(0.5); 2]),
        is_circle: is_circle.unwrap_or(false),
        reach: reach.unwrap_or(Reach::FarthestCorner),
    })
}

fn turning(input: &mut Parser, units: &Units) -> Parsed<GradientShape> {
    let from = match word(input, "from") {
        true => Some(angle(input)?),
        false => None,
    };
    let center = match word(input, "at") {
        true => Some(position(input, units)?),
        false => None,
    };
    if from.is_none() && center.is_none() {
        return wrong();
    }
    Ok(GradientShape::Turning {
        center: center.unwrap_or([Length::fraction(0.5); 2]),
        from: from.unwrap_or(0.0),
    })
}

/// Reads a place in a box, as `background-position` has it. A length is the distance
/// from the left or top, a percentage refers to the space that is left over.
pub(crate) fn position(input: &mut Parser, units: &Units) -> Parsed<[Length; 2]> {
    if let Ok(place) = input.try_parse(|input| position_from_sides(input, units)) {
        return Ok(place);
    }
    let one = |input: &mut Parser| -> Parsed<(Option<usize>, Length)> {
        if let Ok(length) = input.try_parse(|input| length(input, units)) {
            return Ok((None, length));
        }
        Ok(match &*input.expect_ident()?.to_ascii_lowercase() {
            "left" => (Some(0), Length::ZERO),
            "right" => (Some(0), Length::fraction(1.0)),
            "top" => (Some(1), Length::ZERO),
            "bottom" => (Some(1), Length::fraction(1.0)),
            "center" => (None, Length::fraction(0.5)),
            _ => return wrong(),
        })
    };
    let (first_axis, first) = one(input)?;
    let Ok((second_axis, second)) = input.try_parse(one) else {
        let middle = Length::fraction(0.5);
        return Ok(match first_axis {
            Some(1) => [middle, first],
            _ => [first, middle],
        });
    };
    match (first_axis, second_axis) {
        (Some(1), Some(1)) | (Some(0), Some(0)) => wrong(),
        (Some(1), _) | (_, Some(0)) => Ok([second, first]),
        _ => Ok([first, second]),
    }
}

/// Reads a place with distances from sides, such as `right 5px bottom 10px`. A distance is
/// missing at most once.
fn position_from_sides(input: &mut Parser, units: &Units) -> Parsed<[Length; 2]> {
    let mut place = [None; 2];
    let mut centers = 0;
    let mut distances = 0;
    for _ in 0..2 {
        let side = input.expect_ident()?.to_ascii_lowercase();
        let (axis, is_far) = match &*side {
            "left" => (0, false),
            "right" => (0, true),
            "top" => (1, false),
            "bottom" => (1, true),
            "center" => {
                centers += 1;
                continue;
            }
            _ => return wrong(),
        };
        let distance = input.try_parse(|input| length(input, units));
        distances += usize::from(distance.is_ok());
        let distance = distance.unwrap_or(Length::ZERO);
        let own = match is_far {
            true => distance.map(|own| Linear {
                px: -own.px,
                fraction: 1.0 - own.fraction,
            }),
            false => distance,
        };
        if place[axis].replace(own).is_some() {
            return wrong();
        }
    }
    // Other forms mean something else, such as `left 10px`.
    if distances == 0 || place == [None; 2] || centers > 1 {
        return wrong();
    }
    Ok(place.map(|own| own.unwrap_or(Length::fraction(0.5))))
}

/// Reads one of several words.
pub(crate) fn keyword<T: Copy>(input: &mut Parser, words: &[(&str, T)]) -> Parsed<T> {
    let word = input.expect_ident()?;
    let found = words.iter().find(|(own, _)| own.eq_ignore_ascii_case(word));
    match found {
        Some((_, value)) => Ok(*value),
        None => wrong(),
    }
}

/// Reads one to four values for the top, right, bottom and left.
pub(crate) fn sides<T: Copy>(
    input: &mut Parser,
    mut one: impl FnMut(&mut Parser) -> Parsed<T>,
) -> Parsed<[T; 4]> {
    let top = one(input)?;
    let mut next = |usual: T| input.try_parse(&mut one).unwrap_or(usual);
    let right = next(top);
    let bottom = next(top);
    let left = next(right);
    Ok([top, right, bottom, left])
}

/// Whether a word comes next, which is then read.
pub(crate) fn word(input: &mut Parser, word: &str) -> bool {
    let read =
        |input: &mut Parser| -> Result<(), BasicParseError> { input.expect_ident_matching(word) };
    input.try_parse(read).is_ok()
}
