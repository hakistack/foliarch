//! Functions of complex numbers, which are texts such as `3+4i`.

use crate::parser::Expr;
use crate::{Calculator, Place, Unsupported, Value, number, shown};

/// A number with a real and an imaginary part.
#[derive(Clone, Copy)]
struct Complex(f64, f64);

/// The letter after the imaginary part, if there is one.
type Letter = Option<char>;

fn invalid() -> Value {
    Value::error("#NUM!")
}

impl Complex {
    fn read(value: &Value) -> Result<(Self, Letter), Value> {
        let text = match value {
            Value::Bool(_) => return Err(Value::error("#VALUE!")),
            Value::Text(text) => text,
            value => return Ok((Self(value.number()?, 0.0), None)),
        };
        let plain = |text: &str| -> Result<f64, Value> {
            // This excludes names such as "inf".
            let is_plain = text
                .bytes()
                .all(|own| own.is_ascii_digit() || b"+-.eE".contains(&own));
            let own = text.parse().ok().filter(|_| is_plain);
            own.ok_or_else(invalid)
        };
        let Some(rest) = text.strip_suffix(['i', 'j']) else {
            return Ok((Self(plain(text)?, 0.0), None));
        };
        // The last sign that does not belong to an exponent.
        let signs = rest.char_indices().rev().filter(|(_, c)| "+-".contains(*c));
        let split = signs
            .map(|(at, _)| at)
            .find(|at| !rest[..*at].ends_with(['e', 'E']))
            .unwrap_or_default();
        let (real, imaginary) = rest.split_at(split);
        let real = if real.is_empty() { 0.0 } else { plain(real)? };
        let imaginary = match imaginary {
            "" | "+" => 1.0,
            "-" => -1.0,
            own => plain(own)?,
        };
        Ok((Self(real, imaginary), text.chars().last()))
    }

    fn write(self, letter: Letter) -> Value {
        let Self(real, imaginary) = self;
        if !real.is_finite() || !imaginary.is_finite() {
            return invalid();
        }
        let part = match shown(imaginary).as_str() {
            "0" => String::new(),
            "1" => "+".into(),
            "-1" => "-".into(),
            own if own.starts_with('-') => own.into(),
            own => format!("+{own}"),
        };
        let real = shown(real);
        let letter = letter.unwrap_or('i');
        Value::Text(match (real.as_str(), part.is_empty()) {
            (_, true) => real.into(),
            ("0", _) => format!("{}{letter}", part.trim_start_matches('+')).into(),
            _ => format!("{real}{part}{letter}").into(),
        })
    }

    fn times(self, other: Self) -> Self {
        Self(
            self.0 * other.0 - self.1 * other.1,
            self.0 * other.1 + self.1 * other.0,
        )
    }

    fn over(self, other: Self) -> Self {
        let size = other.0 * other.0 + other.1 * other.1;
        let own = self.times(Self(other.0, -other.1));
        Self(own.0 / size, own.1 / size)
    }

    fn scaled(self, factor: f64) -> Self {
        Self(self.0 * factor, self.1 * factor)
    }

    fn angle(self) -> f64 {
        self.1.atan2(self.0)
    }

    fn size(self) -> f64 {
        self.0.hypot(self.1)
    }

    fn power(self, exponent: f64) -> Self {
        let size = self.size().powf(exponent);
        let angle = self.angle() * exponent;
        Self(size * angle.cos(), size * angle.sin())
    }

    fn sine(self) -> Self {
        Self(self.0.sin() * self.1.cosh(), self.0.cos() * self.1.sinh())
    }

    fn cosine(self) -> Self {
        Self(self.0.cos() * self.1.cosh(), -self.0.sin() * self.1.sinh())
    }

    /// The tangent, or the cotangent for a sign of -1, without differences of
    /// numbers that are nearly the same.
    fn tangent(self, sign: f64) -> Self {
        let (x, y) = (2.0 * self.0, 2.0 * self.1);
        let size = y.cosh() + sign * x.cos();
        Self(x.sin() / size, sign * y.sinh() / size)
    }

    fn hyperbolic_sine(self) -> Self {
        Self(self.0.sinh() * self.1.cos(), self.0.cosh() * self.1.sin())
    }

    fn hyperbolic_cosine(self) -> Self {
        Self(self.0.cosh() * self.1.cos(), self.0.sinh() * self.1.sin())
    }
}

/// The letter that two numbers have in common.
fn common(a: Letter, b: Letter) -> Result<Letter, Value> {
    match (a, b) {
        (Some(a), Some(b)) if a != b => Err(Value::error("#VALUE!")),
        _ => Ok(a.or(b)),
    }
}

/// `None` for an unknown name or number of arguments.
pub(crate) fn complex(name: &str, values: &[Value]) -> Option<Result<Value, Value>> {
    if name != "COMPLEX" && !name.starts_with("IM") {
        return None;
    }
    let two = || -> Result<_, Value> {
        let ((a, first), (b, second)) = (Complex::read(&values[0])?, Complex::read(&values[1])?);
        Ok((a, b, common(first, second)?))
    };
    let one = Complex(1.0, 0.0);
    Some(match (name, values.len()) {
        ("COMPLEX", 2..=3) => values[0].number().and_then(|real| {
            let own = Complex(real, values[1].number()?);
            let letter = match values.get(2) {
                None | Some(Value::Blank) => 'i',
                Some(Value::Text(own)) if **own == *"i" => 'i',
                Some(Value::Text(own)) if **own == *"j" => 'j',
                Some(error @ Value::Error(_)) => return Err(error.clone()),
                Some(_) => return Err(Value::error("#VALUE!")),
            };
            Ok(own.write(Some(letter)))
        }),
        ("IMSUB", 2) => two().map(|(a, b, letter)| Complex(a.0 - b.0, a.1 - b.1).write(letter)),
        ("IMDIV", 2) => two().map(|(a, b, letter)| a.over(b).write(letter)),
        ("IMPOWER", 2) => Complex::read(&values[0]).and_then(|(own, letter)| {
            let exponent = values[1].number()?;
            Ok(match own.size() == 0.0 {
                true if exponent > 0.0 => Complex(0.0, 0.0).write(letter),
                true => invalid(),
                false => own.power(exponent).write(letter),
            })
        }),
        (_, 1) => match Complex::read(&values[0]) {
            Err(error) => Err(error),
            Ok((own, letter)) => {
                let is_zero = own.size() == 0.0;
                let logarithm = Complex(own.size().ln(), own.angle());
                let out = match name {
                    "IMREAL" => return Some(Ok(number(Ok(own.0)))),
                    "IMAGINARY" => return Some(Ok(number(Ok(own.1)))),
                    "IMABS" => return Some(Ok(number(Ok(own.size())))),
                    "IMARGUMENT" if is_zero => return Some(Err(Value::error("#DIV/0!"))),
                    "IMARGUMENT" => return Some(Ok(number(Ok(own.angle())))),
                    "IMCONJUGATE" => Complex(own.0, -own.1),
                    "IMSQRT" => own.power(0.5),
                    "IMEXP" => Complex(own.1.cos(), own.1.sin()).scaled(own.0.exp()),
                    "IMLN" => logarithm,
                    "IMLOG10" => logarithm.scaled(std::f64::consts::LOG10_E),
                    "IMLOG2" => logarithm.scaled(std::f64::consts::LOG2_E),
                    "IMSIN" => own.sine(),
                    "IMCOS" => own.cosine(),
                    "IMTAN" => own.tangent(1.0),
                    "IMCOT" => own.tangent(-1.0),
                    "IMSEC" => one.over(own.cosine()),
                    "IMCSC" => one.over(own.sine()),
                    "IMSINH" => own.hyperbolic_sine(),
                    "IMCOSH" => own.hyperbolic_cosine(),
                    "IMSECH" => one.over(own.hyperbolic_cosine()),
                    "IMCSCH" => one.over(own.hyperbolic_sine()),
                    _ => return None,
                };
                Ok(out.write(letter))
            }
        },
        _ => return None,
    })
}

impl Calculator<'_> {
    /// `IMSUM` and `IMPRODUCT`, whose arguments can be areas.
    pub(crate) fn complex_total(
        &mut self,
        name: &str,
        arguments: &[Expr],
        place: Place,
    ) -> Result<Value, Unsupported> {
        let is_sum = name == "IMSUM";
        let mut total = Complex(if is_sum { 0.0 } else { 1.0 }, 0.0);
        let mut letter = None;
        for argument in arguments {
            let values = match self.target(argument, place)? {
                Some(Ok(area)) => {
                    let list = self.list(area)?;
                    self.read(list.len() as u64)?;
                    list.iter().map(|(_, value)| value.clone()).collect()
                }
                Some(Err(error)) => return Ok(error),
                None if self.has_many(argument) => self.matrix(argument, place)?.values,
                None => vec![self.value(argument, place)?],
            };
            for value in values {
                let read = Complex::read(&value);
                let read = read.and_then(|(own, other)| Ok((own, common(letter, other)?)));
                let own = match read {
                    Ok((own, common)) => {
                        letter = common;
                        own
                    }
                    Err(error) => return Ok(error),
                };
                total = match is_sum {
                    true => Complex(total.0 + own.0, total.1 + own.1),
                    false => total.times(own),
                };
            }
        }
        Ok(total.write(letter))
    }
}
