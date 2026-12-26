//! Units of measurement, for `CONVERT`.

use crate::{Value, number};

const INCH: f64 = 0.0254;
const FOOT: f64 = 0.3048;
const YARD: f64 = 0.9144;
const MILE: f64 = 1609.344;
const SEA_MILE: f64 = 1852.0;
const LIGHT_YEAR: f64 = 9.460_730_472_580_8e15;
/// A gallon in cubic metres.
const GALLON: f64 = 231.0 * INCH * INCH * INCH;
const BRITISH_GALLON: f64 = 4.546_09e-3;
const POUND: f64 = 453.592_37;
/// The force of a pound.
const POUND_FORCE: f64 = 4.448_221_615_260_5;

/// Names of units, by which they are written in formulas, and what one of them
/// is in the first unit of its group. A star stands before units that can have
/// a prefix such as `k`.
const UNITS: &[&[(&str, f64)]] = &[
    // Mass
    &[
        ("*g", 1.0),
        ("sg", POUND_FORCE / FOOT * 1000.0),
        ("lbm", POUND),
        ("*u", 1.660_538_782e-24),
        ("ozm", POUND / 16.0),
        ("grain", POUND / 7000.0),
        ("cwt shweight", POUND * 100.0),
        ("uk_cwt lcwt hweight", POUND * 112.0),
        ("stone", POUND * 14.0),
        ("ton", POUND * 2000.0),
        ("uk_ton LTON brton", POUND * 2240.0),
    ],
    // Length
    &[
        ("*m", 1.0),
        ("mi", MILE),
        ("Nmi", SEA_MILE),
        ("in", INCH),
        ("ft", FOOT),
        ("yd", YARD),
        ("*ang", 1e-10),
        ("ell", 1.143),
        ("*ly", LIGHT_YEAR),
        ("*parsec *pc", 3.085_677_581_281_55e16),
        ("Picapt Pica", INCH / 72.0),
        ("pica", INCH / 6.0),
        ("survey_mi", 5280.0 * 1200.0 / 3937.0),
    ],
    // Time
    &[
        ("*sec *s", 1.0),
        ("yr", 31_557_600.0),
        ("day d", 86_400.0),
        ("hr", 3600.0),
        ("mn min", 60.0),
    ],
    // Pressure
    &[
        ("*Pa *p", 1.0),
        ("*atm *at", 101_325.0),
        ("*mmHg", 133.322),
        ("psi", POUND_FORCE / INCH / INCH),
        ("Torr", 101_325.0 / 760.0),
    ],
    // Force
    &[
        ("*N", 1.0),
        ("*dyn *dy", 1e-5),
        ("lbf", POUND_FORCE),
        ("*pond", 9.806_65e-3),
    ],
    // Energy
    &[
        ("*J", 1.0),
        ("*e", 1e-7),
        ("*c", 4.184),
        ("*cal", 4.1868),
        ("*eV *ev", 1.602_176_487e-19),
        ("HPh hh", 550.0 * POUND_FORCE * FOOT * 3600.0),
        ("*Wh *wh", 3600.0),
        ("flb", POUND_FORCE * FOOT),
        ("BTU btu", 1_055.055_852_62),
    ],
    // Power
    &[
        ("*W *w", 1.0),
        ("HP h", 550.0 * POUND_FORCE * FOOT),
        ("PS", 735.498_75),
    ],
    // Magnetism
    &[("*T", 1.0), ("*ga", 1e-4)],
    // Volume
    &[
        ("*m3", 1.0),
        ("tsp", GALLON / 768.0),
        ("tspm", 5e-6),
        ("tbs", GALLON / 256.0),
        ("oz", GALLON / 128.0),
        ("cup", GALLON / 16.0),
        ("pt us_pt", GALLON / 8.0),
        ("uk_pt", BRITISH_GALLON / 8.0),
        ("qt", GALLON / 4.0),
        ("uk_qt", BRITISH_GALLON / 4.0),
        ("gal", GALLON),
        ("uk_gal", BRITISH_GALLON),
        ("*l *L *lt", 1e-3),
        ("*ang3", 1e-30),
        ("barrel", GALLON * 42.0),
        ("bushel", 2150.42 * INCH * INCH * INCH),
        ("ft3", FOOT * FOOT * FOOT),
        ("in3", INCH * INCH * INCH),
        ("ly3", LIGHT_YEAR * LIGHT_YEAR * LIGHT_YEAR),
        ("mi3", MILE * MILE * MILE),
        ("yd3", YARD * YARD * YARD),
        ("Nmi3", SEA_MILE * SEA_MILE * SEA_MILE),
        ("Picapt3 Pica3", INCH * INCH * INCH / 373_248.0),
        ("GRT regton", 100.0 * FOOT * FOOT * FOOT),
        ("MTON", 40.0 * FOOT * FOOT * FOOT),
    ],
    // Area
    &[
        ("*m2", 1.0),
        ("uk_acre", 4840.0 * YARD * YARD),
        ("us_acre", 43_560.0 * 1200.0 / 3937.0 * 1200.0 / 3937.0),
        ("*ang2", 1e-20),
        ("*ar", 100.0),
        ("ft2", FOOT * FOOT),
        ("ha", 1e4),
        ("in2", INCH * INCH),
        ("ly2", LIGHT_YEAR * LIGHT_YEAR),
        ("Morgen", 2500.0),
        ("mi2", MILE * MILE),
        ("Nmi2", SEA_MILE * SEA_MILE),
        ("Picapt2 Pica2", INCH * INCH / 5184.0),
        ("yd2", YARD * YARD),
    ],
    // Information
    &[("*bit", 1.0), ("*byte", 8.0)],
    // Speed
    &[
        ("*m/s *m/sec", 1.0),
        ("*m/h *m/hr", 1.0 / 3600.0),
        ("mph", MILE / 3600.0),
        ("kn", SEA_MILE / 3600.0),
        ("admkn", 6080.0 * FOOT / 3600.0),
    ],
];

const PREFIXES: [(&str, i32); 21] = [
    ("Y", 24),
    ("Z", 21),
    ("E", 18),
    ("P", 15),
    ("T", 12),
    ("G", 9),
    ("M", 6),
    ("k", 3),
    ("h", 2),
    ("da", 1),
    ("e", 1),
    ("d", -1),
    ("c", -2),
    ("m", -3),
    ("u", -6),
    ("n", -9),
    ("p", -12),
    ("f", -15),
    ("a", -18),
    ("z", -21),
    ("y", -24),
];

/// Prefixes of information, for powers of 1024.
const BINARY: [&str; 8] = ["ki", "Mi", "Gi", "Ti", "Pi", "Ei", "Zi", "Yi"];

/// The group of a unit, and what one of it is in the first unit of the group.
fn unit(name: &str) -> Option<(usize, f64)> {
    let units = || {
        let groups = UNITS.iter().enumerate();
        let units = groups.flat_map(|(i, group)| group.iter().map(move |own| (i, own)));
        units.flat_map(|(i, (names, size))| names.split(' ').map(move |own| (i, own, *size)))
    };
    let mut found = units().filter(|(_, own, _)| own.trim_start_matches('*') == name);
    if let Some((group, _, size)) = found.next() {
        return Some((group, size));
    }
    units().find_map(|(group, own, size)| {
        let own = own.strip_prefix('*')?;
        let prefix = name.strip_suffix(own)?;
        let factor = match BINARY.iter().position(|binary| *binary == prefix) {
            Some(power) if own.starts_with('b') => 1024f64.powi(power as i32 + 1),
            _ => {
                let (_, power) = PREFIXES.iter().find(|(own, _)| *own == prefix)?;
                // A square kilometre has a million square metres.
                let times = match own.chars().last() {
                    Some('2') => 2,
                    Some('3') => 3,
                    _ => 1,
                };
                10f64.powi(power * times)
            }
        };
        Some((group, size * factor))
    })
}

/// A temperature scale: the size of a degree in kelvins, and where it is zero.
fn scale(name: &str) -> Option<(f64, f64)> {
    Some(match name {
        "C" | "cel" => (1.0, 273.15),
        "F" | "fah" => (5.0 / 9.0, 459.67 * 5.0 / 9.0),
        "K" | "kel" => (1.0, 0.0),
        "Rank" => (5.0 / 9.0, 0.0),
        "Reau" => (1.25, 273.15),
        _ => {
            let own = name.strip_suffix("kel").or(name.strip_suffix('K'))?;
            let (_, power) = PREFIXES.iter().find(|(prefix, _)| *prefix == own)?;
            (10f64.powi(*power), 0.0)
        }
    })
}

/// `CONVERT`; `None` for another name or number of arguments.
pub(crate) fn convert(name: &str, values: &[Value]) -> Option<Result<Value, Value>> {
    let ("CONVERT", [own, from, to]) = (name, values) else {
        return None;
    };
    let convert = || {
        let own = own.number()?;
        // Squares and cubes can have a sign for powers.
        let name = |value: &Value| Ok(value.text()?.replace('^', ""));
        let (from, to) = (name(from)?, name(to)?);
        if let (Some(from), Some(to)) = (scale(&from), scale(&to)) {
            return Ok(number(Ok(match from == to {
                true => own,
                false => (own * from.0 + from.1 - to.1) / to.0,
            })));
        }
        match (unit(&from), unit(&to)) {
            (Some(from), Some(to)) if from.0 == to.0 => Ok(number(Ok(own * (from.1 / to.1)))),
            _ => Err(Value::error("#N/A")),
        }
    };
    Some(convert())
}
