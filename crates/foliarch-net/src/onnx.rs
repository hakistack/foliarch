//! Reads the parts of ONNX files that networks for pictures use.
//!
//! An ONNX file is a message in the format of Protocol Buffers: fields with a
//! number, and a value that is an integer, four or eight bytes, or a run of
//! bytes, which may be a message itself.

use std::collections::HashMap;

/// Numbers of any type; integers become floating point numbers.
#[derive(Clone, Debug, Default)]
pub struct Array {
    pub shape: Vec<usize>,
    pub data: Vec<f32>,
}

#[derive(Debug, Default)]
pub struct Node {
    pub operator: String,
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
    pub attributes: HashMap<String, Attribute>,
}

#[derive(Debug, Default)]
pub struct Attribute {
    pub float: Option<f32>,
    pub int: Option<i64>,
    pub ints: Vec<i64>,
    pub text: String,
    pub array: Option<Array>,
}

#[derive(Debug, Default)]
pub struct Graph {
    pub nodes: Vec<Node>,
    pub constants: HashMap<String, Array>,
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
}

/// The value of a field.
enum Value<'a> {
    Number(u64),
    Bytes(&'a [u8]),
}

/// The fields of a message, one after the other.
struct Fields<'a>(&'a [u8]);

fn number(bytes: &mut &[u8]) -> Option<u64> {
    let mut out = 0;
    for shift in (0..64).step_by(7) {
        let (first, rest) = bytes.split_first()?;
        *bytes = rest;
        out |= u64::from(first & 0x7F) << shift;
        if first & 0x80 == 0 {
            return Some(out);
        }
    }
    None
}

impl<'a> Fields<'a> {
    fn read(&mut self) -> Option<(u64, Value<'a>)> {
        let key = number(&mut self.0)?;
        let mut take = |count: usize| {
            let (value, rest) = self.0.split_at_checked(count)?;
            self.0 = rest;
            Some(value)
        };
        let value = match key & 7 {
            0 => Value::Number(number(&mut self.0)?),
            1 => Value::Bytes(take(8)?),
            2 => {
                let count = usize::try_from(number(&mut self.0)?).ok()?;
                let (value, rest) = self.0.split_at_checked(count)?;
                self.0 = rest;
                Value::Bytes(value)
            }
            5 => Value::Bytes(take(4)?),
            _ => return None,
        };
        Some((key >> 3, value))
    }
}

impl<'a> Iterator for Fields<'a> {
    type Item = Result<(u64, Value<'a>), String>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.0.is_empty() {
            return None;
        }
        let field = self.read();
        if field.is_none() {
            self.0 = &[];
        }
        Some(field.ok_or_else(|| "it is damaged or not an ONNX file".into()))
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// The graph of a model.
pub fn read(file: &[u8]) -> Result<Graph, String> {
    let mut out = None;
    for field in Fields(file) {
        if let (7, Value::Bytes(bytes)) = field? {
            out = Some(graph(bytes)?);
        }
    }
    out.ok_or_else(|| "it has no network".into())
}

fn graph(bytes: &[u8]) -> Result<Graph, String> {
    let mut out = Graph::default();
    for field in Fields(bytes) {
        match field? {
            (1, Value::Bytes(bytes)) => out.nodes.push(node(bytes)?),
            (5, Value::Bytes(bytes)) => {
                let (name, array) = tensor(bytes)?;
                out.constants.insert(name, array);
            }
            (11, Value::Bytes(bytes)) => out.inputs.push(first_text(bytes)?),
            (12, Value::Bytes(bytes)) => out.outputs.push(first_text(bytes)?),
            _ => {}
        }
    }
    Ok(out)
}

/// The name of an input or output.
fn first_text(bytes: &[u8]) -> Result<String, String> {
    for field in Fields(bytes) {
        if let (1, Value::Bytes(bytes)) = field? {
            return Ok(text(bytes));
        }
    }
    Ok(String::new())
}

fn node(bytes: &[u8]) -> Result<Node, String> {
    let mut out = Node::default();
    for field in Fields(bytes) {
        match field? {
            (1, Value::Bytes(bytes)) => out.inputs.push(text(bytes)),
            (2, Value::Bytes(bytes)) => out.outputs.push(text(bytes)),
            (4, Value::Bytes(bytes)) => out.operator = text(bytes),
            (5, Value::Bytes(bytes)) => {
                let (name, value) = attribute(bytes)?;
                out.attributes.insert(name, value);
            }
            _ => {}
        }
    }
    Ok(out)
}

fn attribute(bytes: &[u8]) -> Result<(String, Attribute), String> {
    let mut name = String::new();
    let mut out = Attribute::default();
    for field in Fields(bytes) {
        match field? {
            (1, Value::Bytes(bytes)) => name = text(bytes),
            (2, Value::Bytes(bytes)) => out.float = floats(bytes).next(),
            (3, Value::Number(value)) => out.int = Some(value as i64),
            (4, Value::Bytes(bytes)) => out.text = text(bytes),
            (5, Value::Bytes(bytes)) => out.array = Some(tensor(bytes)?.1),
            (8, value) => integers(value, &mut out.ints)?,
            _ => {}
        }
    }
    Ok((name, out))
}

fn floats(bytes: &[u8]) -> impl Iterator<Item = f32> {
    let (chunks, _) = bytes.as_chunks::<4>();
    chunks.iter().map(|chunk| f32::from_le_bytes(*chunk))
}

/// Integers come one by one or packed into one field.
fn integers(value: Value, out: &mut Vec<i64>) -> Result<(), String> {
    match value {
        Value::Number(value) => out.push(value as i64),
        Value::Bytes(mut bytes) => {
            while !bytes.is_empty() {
                let value = number(&mut bytes).ok_or("a list of integers is damaged")?;
                out.push(value as i64);
            }
        }
    }
    Ok(())
}

fn tensor(bytes: &[u8]) -> Result<(String, Array), String> {
    let mut name = String::new();
    let (mut shape, mut whole) = (Vec::new(), Vec::new());
    let mut data = Vec::new();
    let (mut kind, mut raw) = (0, None);
    for field in Fields(bytes) {
        match field? {
            (1, value) => integers(value, &mut shape)?,
            (2, Value::Number(value)) => kind = value,
            (4, Value::Bytes(bytes)) => data.extend(floats(bytes)),
            (5 | 7, value) => integers(value, &mut whole)?,
            (8, Value::Bytes(bytes)) => name = text(bytes),
            (9, Value::Bytes(bytes)) => raw = Some(bytes),
            _ => {}
        }
    }
    data.extend(whole.iter().map(|value| *value as f32));
    if let Some(raw) = raw {
        match kind {
            1 => data.extend(floats(raw)),
            6 => {
                let (chunks, _) = raw.as_chunks::<4>();
                data.extend(chunks.iter().map(|chunk| i32::from_le_bytes(*chunk) as f32));
            }
            7 => {
                let (chunks, _) = raw.as_chunks::<8>();
                data.extend(chunks.iter().map(|chunk| i64::from_le_bytes(*chunk) as f32));
            }
            _ => {
                return Err(format!(
                    "the numbers of {name} have the unknown type {kind}"
                ));
            }
        }
    }
    let shape: Vec<_> = shape.iter().map(|size| *size as usize).collect();
    let count = shape.iter().try_fold(1_usize, |a, b| a.checked_mul(*b));
    if count != Some(data.len()) {
        return Err(format!("{name} has not as many numbers as it should"));
    }
    Ok((name, Array { shape, data }))
}
