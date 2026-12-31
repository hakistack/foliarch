//! The operators of a network and the order in which they run.

use std::collections::{HashMap, HashSet};

use crate::Network;
use crate::filter::{Filter, Size};
use crate::math;
use crate::onnx::{Array, Attribute, Graph, Node};
use crate::tensor::{Buffers, Tensor, permute, strides, walk};

type Result<T> = std::result::Result<T, String>;

/// One operator, and the numbers of the values that it takes and gives.
#[derive(Debug)]
pub struct Step {
    pub name: String,
    operator: Operator,
    inputs: Vec<usize>,
    pub output: usize,
    /// Values that nobody needs after it.
    pub done: Vec<usize>,
}

#[derive(Debug)]
enum Operator {
    /// The function changes the sums right away.
    Filter(Filter, Option<Function>),
    /// Makes a square of pixels, with this side, out of each one.
    Enlarge(Filter, usize),
    Function(Function),
    /// A factor and then a sum for each channel.
    Scale(Vec<f32>, Vec<f32>),
    Combine(Combination),
    /// The most or the mean of a kernel, with strides and pads.
    Pool {
        is_mean: bool,
        kernel: [usize; 2],
        strides: [usize; 2],
        pads: [usize; 4],
    },
    /// The mean of all pixels.
    PictureMean,
    /// The mean of the last axis.
    Mean,
    Join(i64),
    Repeat(usize),
    Softmax(i64),
    Multiply,
    /// A product with a constant matrix, or with a row of numbers, which takes the last axis away.
    Project(Filter, bool),
    Reshape,
    Transpose(Vec<usize>),
    Squeeze(Vec<i64>),
    Unsqueeze(Vec<i64>),
    Shape,
    Slice,
}

#[derive(Clone, Copy, Debug)]
enum Function {
    Relu,
    Sigmoid,
    HardSigmoid(f32, f32),
    HardSwish,
    Erf,
    Gelu,
    Root,
}

#[derive(Clone, Copy, Debug)]
enum Combination {
    Add,
    Subtract,
    Multiply,
    Divide,
    Power,
}

/// Turns a graph into the steps that lead to its outputs.
pub fn plan(graph: Graph) -> Result<Network> {
    Planner::new(graph)?.run()
}

struct Planner {
    nodes: Vec<Option<Node>>,
    constants: HashMap<String, Array>,
    /// The nodes that take each value.
    takers: HashMap<String, Vec<usize>>,
    input: String,
    outputs: Vec<String>,
}

impl Planner {
    fn new(graph: Graph) -> Result<Self> {
        let mut constants = graph.constants;
        // The names of values that are the same as another one.
        let mut same: HashMap<String, String> = HashMap::new();
        let mut nodes = Vec::new();
        for mut node in graph.nodes {
            if node.outputs.is_empty() || node.inputs.is_empty() && node.operator != "Constant" {
                return Err(format!(
                    "an operator {} takes or gives nothing",
                    node.operator
                ));
            }
            for input in &mut node.inputs {
                if let Some(other) = same.get(input) {
                    input.clone_from(other);
                }
            }
            let array = node
                .attributes
                .get_mut("value")
                .and_then(|v| v.array.take());
            match (&node.operator[..], node.outputs.first(), array) {
                ("Constant", Some(output), Some(array)) => {
                    constants.insert(output.clone(), array);
                }
                ("Identity", Some(output), _) => {
                    same.insert(output.clone(), node.inputs[0].clone());
                }
                _ => nodes.push(Some(node)),
            }
        }
        let outputs = graph.outputs.into_iter();
        let outputs: Vec<_> = outputs
            .map(|output| same.get(&output).cloned().unwrap_or(output))
            .collect();
        // What leads to none of the outputs does not have to be known.
        let mut needed: HashSet<String> = outputs.iter().cloned().collect();
        for place in nodes.iter_mut().rev() {
            let Some(node) = place else { continue };
            if node.outputs.iter().any(|output| needed.contains(output)) {
                needed.extend(node.inputs.iter().cloned());
            } else {
                *place = None;
            }
        }
        let mut takers: HashMap<String, Vec<usize>> = HashMap::new();
        for (index, node) in nodes.iter().enumerate() {
            for input in node.iter().flat_map(|node| &node.inputs) {
                takers.entry(input.clone()).or_default().push(index);
            }
        }
        let mut inputs = graph.inputs.into_iter();
        let input = inputs.find(|input| !constants.contains_key(input));
        Ok(Self {
            input: input.unwrap_or_default(),
            outputs,
            nodes,
            constants,
            takers,
        })
    }

    fn run(mut self) -> Result<Network> {
        let mut steps = Vec::new();
        let mut numbers = HashMap::from([(self.input.clone(), 0)]);
        let mut values = vec![None];
        for index in 0..self.nodes.len() {
            let Some(mut node) = self.nodes[index].take() else {
                continue;
            };
            if self.is_gelu(&node) {
                node = self.gelu(node)?;
            }
            let (operator, inputs, output) = self.operator(node)?;
            let name = output.clone();
            let mut number = |name: &str| {
                *numbers.entry(name.to_owned()).or_insert_with(|| {
                    let array = self.constants.get(name);
                    values.push(array.map(|a| Tensor::plain(a.shape.clone(), a.data.clone())));
                    values.len() - 1
                })
            };
            steps.push(Step {
                name,
                operator,
                inputs: inputs.iter().map(|name| number(name)).collect(),
                output: number(&output),
                done: Vec::new(),
            });
        }
        let outputs = self.outputs.iter().map(|name| numbers.get(name).copied());
        let outputs: Option<Vec<_>> = outputs.collect();
        let outputs = outputs
            .filter(|outputs| !outputs.is_empty())
            .ok_or("nothing gives the result of the network")?;
        join_functions(&mut steps, &outputs);
        // The last step that takes a value frees it.
        let mut is_done = vec![false; values.len()];
        for output in &outputs {
            is_done[*output] = true;
        }
        for step in steps.iter_mut().rev() {
            for input in &step.inputs {
                if values[*input].is_none() && !std::mem::replace(&mut is_done[*input], true) {
                    step.done.push(*input);
                }
            }
        }
        Ok(Network {
            steps,
            values,
            input: 0,
            outputs,
        })
    }

    /// The node that takes the first result, if it is the only one.
    fn next(&self, node: &Node, operator: &str) -> Option<&Node> {
        let name = node.outputs.first()?;
        match self.takers.get(name).map(Vec::as_slice) {
            Some([one]) if !self.outputs.contains(name) => self.nodes[*one].as_ref(),
            _ => None,
        }
        .filter(|next| next.operator == operator)
    }

    fn remove(&mut self, output: &str) {
        for node in &mut self.nodes {
            if node.as_ref().is_some_and(|node| node.outputs[0] == output) {
                *node = None;
            }
        }
    }

    /// The constant among two inputs.
    fn constant(&self, node: &Node) -> Option<&Array> {
        node.inputs.iter().find_map(|name| self.constants.get(name))
    }

    /// The nodes after `x / √2` that make 0.5 · x · (1 + erf(x / √2)) of it.
    fn gelu_nodes(&self, first: &Node) -> Option<[&Node; 4]> {
        let is = |node: &Node, value: f32| match self.constant(node).map(|array| &array.data[..]) {
            Some([one]) => (one - value).abs() < 1e-4,
            _ => false,
        };
        let is_root = first.operator == "Div" && is(first, std::f32::consts::SQRT_2);
        let erf = self.next(first, "Erf").filter(|_| is_root)?;
        let sum = self.next(erf, "Add").filter(|node| is(node, 1.0))?;
        let product = self.next(sum, "Mul")?;
        let half = self.next(product, "Mul").filter(|node| is(node, 0.5))?;
        let x = &first.inputs[0];
        product
            .inputs
            .contains(x)
            .then_some([erf, sum, product, half])
    }

    fn is_gelu(&self, node: &Node) -> bool {
        self.gelu_nodes(node).is_some()
    }

    fn gelu(&mut self, node: Node) -> Result<Node> {
        let nodes = self.gelu_nodes(&node).ok_or("no such function")?;
        let names = nodes.map(|node| node.outputs[0].clone());
        for name in &names {
            self.remove(name);
        }
        Ok(Node {
            operator: "Gelu".into(),
            inputs: vec![node.inputs[0].clone()],
            outputs: vec![names[3].clone()],
            attributes: HashMap::new(),
        })
    }

    /// The operator of a node, with its inputs and its output.
    fn operator(&mut self, node: Node) -> Result<(Operator, Vec<String>, String)> {
        let output = node.outputs.first().ok_or("an operator has no result")?;
        let output = output.clone();
        let mut inputs = node.inputs.clone();
        let float = |name: &str, or: f32| {
            let value = node.attributes.get(name).and_then(|value| value.float);
            value.unwrap_or(or)
        };
        let axes = |constant: Option<&Array>| match node.attributes.get("axes") {
            Some(axes) => axes.ints.clone(),
            None => constant.map_or(Vec::new(), |array| {
                array.data.iter().map(|axis| *axis as i64).collect()
            }),
        };
        let axis = |or: i64| {
            node.attributes
                .get("axis")
                .and_then(|v| v.int)
                .unwrap_or(or)
        };
        let keeps_axes = node.attributes.get("keepdims").and_then(|v| v.int);
        let keeps_axes = keeps_axes.unwrap_or(1);
        let second = node.inputs.get(1).and_then(|name| self.constants.get(name));
        let operator = match &node.operator[..] {
            "Conv" => return self.filter(node),
            "ConvTranspose" => {
                let (filter, side) = self.enlarge(&node)?;
                inputs.truncate(1);
                Operator::Enlarge(filter, side)
            }
            "Relu" => Operator::Function(Function::Relu),
            "Sigmoid" => Operator::Function(Function::Sigmoid),
            "HardSigmoid" => {
                let (alpha, beta) = (float("alpha", 0.2), float("beta", 0.5));
                Operator::Function(Function::HardSigmoid(alpha, beta))
            }
            "HardSwish" => Operator::Function(Function::HardSwish),
            "Erf" => Operator::Function(Function::Erf),
            "Gelu" => Operator::Function(Function::Gelu),
            "BatchNormalization" => {
                inputs.truncate(1);
                let (factors, sums) = self.scale(&node)?;
                Operator::Scale(factors, sums)
            }
            "Sqrt" => Operator::Function(Function::Root),
            "Add" => Operator::Combine(Combination::Add),
            "Sub" => Operator::Combine(Combination::Subtract),
            "Mul" => Operator::Combine(Combination::Multiply),
            "Div" => Operator::Combine(Combination::Divide),
            "Pow" => Operator::Combine(Combination::Power),
            "MaxPool" | "AveragePool" => {
                let (kernel, strides, pads) = window(&node.attributes, None)?;
                let is_mean = node.operator == "AveragePool";
                if is_mean && pads != [0; 4] {
                    return Err("a mean over the edge of a picture is not known".into());
                }
                Operator::Pool {
                    is_mean,
                    kernel,
                    strides,
                    pads,
                }
            }
            "GlobalAveragePool" => Operator::PictureMean,
            "ReduceMean" if keeps_axes != 1 => {
                return Err("a mean without its axes is not known".into());
            }
            "ReduceMean" => match axes(second)[..] {
                [2, 3] => Operator::PictureMean,
                [-1] => Operator::Mean,
                _ => return Err("a mean over these axes is not known".into()),
            },
            "Concat" => Operator::Join(axis(0)),
            "Resize" => {
                let scales = node.inputs.get(2).and_then(|name| self.constants.get(name));
                let scales = scales.map(|array| &array.data[..]);
                let mode = |name| node.attributes.get(name).map_or("", |v| &v.text[..]);
                let is_plain = mode("mode") == "nearest" && mode("nearest_mode") == "floor";
                match scales {
                    Some(&[1.0, 1.0, a, b])
                        if a == b
                            && a.fract() == 0.0
                            && (1.0..=MAX_REPEAT).contains(&a)
                            && is_plain =>
                    {
                        inputs.truncate(1);
                        Operator::Repeat(a as usize)
                    }
                    _ => return Err("this way to resize is not known".into()),
                }
            }
            "Softmax" => Operator::Softmax(axis(-1)),
            "MatMul" => match second.map(|array| (&array.shape[..], &array.data)) {
                Some((&[_, columns], data)) if !data.is_empty() => {
                    inputs.truncate(1);
                    Operator::Project(Filter::matrix(data, columns), false)
                }
                Some((&[_], data)) if !data.is_empty() => {
                    inputs.truncate(1);
                    Operator::Project(Filter::matrix(data, 1), true)
                }
                _ => Operator::Multiply,
            },
            "Reshape" => Operator::Reshape,
            "Transpose" => {
                let order = node.attributes.get("perm").map(|v| &v.ints[..]);
                let order = order.ok_or("a transposition needs an order")?;
                Operator::Transpose(order.iter().map(|axis| *axis as usize).collect())
            }
            "Squeeze" if axes(second).is_empty() => {
                return Err("axes that are left out need numbers".into());
            }
            "Squeeze" => Operator::Squeeze(axes(second)),
            "Unsqueeze" => Operator::Unsqueeze(axes(second)),
            "Shape" => Operator::Shape,
            "Slice" => Operator::Slice,
            other => return Err(format!("the operator {other} is not known")),
        };
        if matches!(operator, Operator::Squeeze(_) | Operator::Unsqueeze(_)) {
            inputs.truncate(1);
        }
        Ok((operator, inputs, output))
    }

    fn array(&self, node: &Node, index: usize) -> Result<&Array> {
        let array = node
            .inputs
            .get(index)
            .and_then(|name| self.constants.get(name));
        array.ok_or_else(|| format!("{} needs constant weights", node.operator))
    }

    /// A convolution, with sums and factors for whole channels that follow it.
    fn filter(&mut self, node: Node) -> Result<(Operator, Vec<String>, String)> {
        let array = self.array(&node, 1)?;
        let &[outputs, inputs, height, width] = &array.shape[..] else {
            return Err("a convolution needs weights with four axes".into());
        };
        let (kernel, strides, pads) = window(&node.attributes, Some([height, width]))?;
        let groups = node
            .attributes
            .get("group")
            .and_then(|v| v.int)
            .unwrap_or(1);
        let is_deep = groups != 1;
        let is_known = !is_deep || inputs == 1 && usize::try_from(groups) == Ok(outputs);
        if !is_known || kernel != [height, width] || array.data.is_empty() {
            return Err("this kind of convolution is not known".into());
        }
        let mut weights = array.data.clone();
        let mut bias = match node.inputs.get(2).filter(|name| !name.is_empty()) {
            Some(_) => self.array(&node, 2)?.data.clone(),
            None => vec![0.0; outputs],
        };
        if bias.len() != outputs {
            return Err("a convolution needs a sum for each result".into());
        }
        let input = node.inputs[0].clone();
        let mut last = node;
        loop {
            if let Some(next) = self.next(&last, "Add")
                && let Some(more) = self.constant(next)
                && more.shape == [1, outputs, 1, 1]
            {
                for (bias, more) in bias.iter_mut().zip(&more.data) {
                    *bias += more;
                }
                last = clone(next);
            } else if let Some(next) = self.next(&last, "BatchNormalization") {
                let (factors, sums) = self.scale(next)?;
                if factors.len() != outputs {
                    return Err("a normalization has wrong statistics".into());
                }
                let per_output = weights.len() / outputs.max(1);
                for (output, weights) in weights.chunks_exact_mut(per_output).enumerate() {
                    weights
                        .iter_mut()
                        .for_each(|weight| *weight *= factors[output]);
                    bias[output] = bias[output] * factors[output] + sums[output];
                }
                last = clone(next);
            } else {
                break;
            }
            self.remove(&last.outputs[0].clone());
        }
        let shape = [outputs, inputs, height, width];
        let filter = Filter::new(shape, strides, pads, is_deep, &weights, &bias);
        Ok((
            Operator::Filter(filter, None),
            vec![input],
            last.outputs[0].clone(),
        ))
    }

    /// The factors and sums of a normalization with fixed statistics.
    fn scale(&self, node: &Node) -> Result<(Vec<f32>, Vec<f32>)> {
        let little = node.attributes.get("epsilon").and_then(|v| v.float);
        let little = little.unwrap_or(1e-5);
        let [scales, shifts, means, spreads] = [
            self.array(node, 1)?,
            self.array(node, 2)?,
            self.array(node, 3)?,
            self.array(node, 4)?,
        ];
        let factors = scales.data.iter().zip(&spreads.data);
        let factors: Vec<_> = factors.map(|(a, b)| a / (b + little).sqrt()).collect();
        let sums = shifts.data.iter().zip(&means.data).zip(&factors);
        let sums = sums.map(|((shift, mean), factor)| shift - mean * factor);
        let sums: Vec<_> = sums.collect();
        match sums.len() == factors.len() {
            true => Ok((factors, sums)),
            false => Err("a normalization has wrong statistics".into()),
        }
    }

    /// A transposed convolution whose outputs do not overlap: a filter that
    /// gives all pixels of a square as channels.
    fn enlarge(&self, node: &Node) -> Result<(Filter, usize)> {
        let array = self.array(node, 1)?;
        let (kernel, steps, pads) = window(&node.attributes, None)?;
        let &[inputs, outputs, height, width] = &array.shape[..] else {
            return Err("a convolution needs weights with four axes".into());
        };
        let has_groups = node.attributes.get("group").and_then(|v| v.int) > Some(1);
        let is_square = kernel == [height, width] && kernel == steps && height == width;
        if !is_square || has_groups || pads != [0; 4] || array.data.is_empty() {
            return Err("this way to enlarge a picture is not known".into());
        }
        let old = strides(&array.shape);
        let mut weights = Vec::with_capacity(array.data.len());
        let mut bias = Vec::new();
        for tap in 0..height * width {
            for output in 0..outputs {
                let from = output * old[1] + tap;
                weights.extend((0..inputs).map(|input| array.data[input * old[0] + from]));
            }
            match node.inputs.get(2) {
                Some(_) => bias.extend(&self.array(node, 2)?.data),
                None => bias.resize(bias.len() + outputs, 0.0),
            }
        }
        if bias.len() != height * width * outputs {
            return Err("a convolution needs a sum for each result".into());
        }
        let shape = [height * width * outputs, inputs, 1, 1];
        let filter = Filter::new(shape, [1, 1], [0; 4], false, &weights, &bias);
        Ok((filter, height))
    }
}

/// Lets filters apply the function to which alone they give their result.
fn join_functions(steps: &mut Vec<Step>, outputs: &[usize]) {
    let mut takers = HashMap::new();
    for input in steps.iter().flat_map(|step| &step.inputs) {
        *takers.entry(*input).or_insert(0) += 1;
    }
    let mut out: Vec<Step> = Vec::with_capacity(steps.len());
    for step in steps.drain(..) {
        if let Operator::Function(own) = step.operator
            && let Some(before) = out
                .iter_mut()
                .find(|before| before.output == step.inputs[0])
            && let Operator::Filter(_, function @ None) = &mut before.operator
            && takers[&before.output] == 1
            && !outputs.contains(&before.output)
        {
            *function = Some(own);
            before.output = step.output;
        } else {
            out.push(step);
        }
    }
    *steps = out;
}

fn clone(node: &Node) -> Node {
    Node {
        operator: node.operator.clone(),
        inputs: node.inputs.clone(),
        outputs: node.outputs.clone(),
        attributes: HashMap::new(),
    }
}

/// Widest edge around a picture.
const MAX_PAD: i64 = 64;
/// A picture is enlarged at most this often.
const MAX_REPEAT: f32 = 32.0;
/// Most numbers in a result, 4 GiB.
const MAX_NUMBERS: usize = 1 << 30;

/// The kernel, strides and pads of an operator.
fn window(
    attributes: &HashMap<String, Attribute>,
    kernel: Option<[usize; 2]>,
) -> Result<([usize; 2], [usize; 2], [usize; 4])> {
    let list = |name: &str| {
        attributes
            .get(name)
            .map(|v| &v.ints[..])
            .unwrap_or_default()
    };
    let pair = |name: &str, or: [usize; 2]| match list(name) {
        &[a, b] if a > 0 && b > 0 => Ok([a as usize, b as usize]),
        [] => Ok(or),
        _ => Err(format!("this {name} is not known")),
    };
    let kernel = pair("kernel_shape", kernel.unwrap_or([1, 1]))?;
    let steps = pair("strides", [1, 1])?;
    let text = attributes.get("auto_pad").map_or("NOTSET", |v| &v.text[..]);
    let pads = match (text, list("pads")) {
        ("SAME_UPPER", _) if steps == [1, 1] => {
            let before = kernel.map(|size| (size - 1) / 2);
            [
                before[0],
                before[1],
                kernel[0] - 1 - before[0],
                kernel[1] - 1 - before[1],
            ]
        }
        ("NOTSET" | "VALID", []) => [0; 4],
        ("NOTSET", &[a, b, c, d]) if [a, b, c, d].iter().all(|pad| (0..=MAX_PAD).contains(pad)) => {
            [a, b, c, d].map(|pad| pad as usize)
        }
        _ => return Err("these pads are not known".into()),
    };
    let is_known = pair("dilations", [1, 1])? == [1, 1]
        && attributes.get("ceil_mode").and_then(|v| v.int).unwrap_or(0) == 0;
    match is_known {
        true => Ok((kernel, steps, pads)),
        false => Err("a kernel with gaps is not known".into()),
    }
}

impl Step {
    /// Gives the result. `values` are those that were calculated before.
    pub fn run(
        &self,
        values: &mut [Option<Tensor>],
        constants: &[Option<Tensor>],
        buffers: &mut Buffers,
    ) -> Result<Tensor> {
        // The first input can be changed when nobody needs it afterwards.
        let first = *self.inputs.first().ok_or("it has no input")?;
        let is_own = self.done.contains(&first)
            && self.inputs.iter().filter(|input| **input == first).count() == 1;
        let changes = matches!(
            self.operator,
            Operator::Function(_)
                | Operator::Scale(..)
                | Operator::Combine(_)
                | Operator::Softmax(_)
                | Operator::Reshape
                | Operator::Squeeze(_)
                | Operator::Unsqueeze(_)
        );
        let own = if changes && is_own {
            values[first].take()
        } else {
            None
        };
        let values = &*values;
        let get = |index: usize| -> Result<&Tensor> {
            let number = *self.inputs.get(index).ok_or("an input is missing")?;
            let value = values[number].as_ref().or(constants[number].as_ref());
            value.ok_or_else(|| "an input has no value".into())
        };
        let owned = || -> Result<Tensor> {
            match own {
                Some(own) => Ok(own),
                None => {
                    let from = get(0)?;
                    let mut data = buffers.take(from.data.len());
                    data.copy_from_slice(&from.data);
                    Ok(Tensor {
                        shape: from.shape.clone(),
                        data,
                        is_picture: from.is_picture,
                    })
                }
            }
        };
        match &self.operator {
            Operator::Filter(filter, function) => filtered(filter, *function, get(0)?, buffers),
            Operator::Enlarge(filter, side) => {
                let squares = filtered(filter, None, get(0)?, buffers)?;
                let out = squares_to_pixels(&squares, *side, buffers)?;
                buffers.give(squares.data);
                Ok(out)
            }
            Operator::Function(function) => {
                let mut out = owned()?;
                function.apply(&mut out.data);
                Ok(out)
            }
            Operator::Scale(factors, sums) => {
                let mut out = owned()?;
                if out.shape.get(1) != Some(&factors.len()) {
                    return Err("it has another number of channels".into());
                }
                if out.is_picture {
                    math::pairs(&mut out.data, factors, |a, b| a * b);
                    math::pairs(&mut out.data, sums, |a, b| a + b);
                } else {
                    let row = out.shape[2..].iter().product::<usize>().max(1);
                    for (index, row) in out.data.chunks_exact_mut(row).enumerate() {
                        let channel = index % factors.len();
                        let (factor, sum) = (factors[channel], sums[channel]);
                        row.iter_mut()
                            .for_each(|value| *value = *value * factor + sum);
                    }
                }
                Ok(out)
            }
            Operator::Combine(combination) => {
                let out = owned()?;
                combination.apply(out, get(1)?, buffers)
            }
            Operator::Pool {
                is_mean,
                kernel,
                strides,
                pads,
            } => pooled(get(0)?, *is_mean, *kernel, *strides, *pads, buffers),
            Operator::PictureMean => picture_mean(get(0)?),
            Operator::Mean => {
                let plain = get(0)?.clone().into_plain();
                let mut shape = plain.shape;
                let last = shape.last_mut().ok_or("a number has no mean")?;
                let row = std::mem::replace(last, 1).max(1);
                let means = plain.data.chunks_exact(row);
                let means = means.map(|row| row.iter().sum::<f32>() / row.len() as f32);
                Ok(Tensor::plain(shape, means.collect()))
            }
            Operator::Join(axis) => {
                let parts = (0..self.inputs.len())
                    .map(&get)
                    .collect::<Result<Vec<_>>>()?;
                joined(&parts, *axis, buffers)
            }
            Operator::Repeat(times) => repeated(get(0)?, *times, buffers),
            Operator::Softmax(axis) => {
                let mut out = owned()?.into_plain();
                let rank = out.shape.len();
                if !has_axis(&[*axis], rank.saturating_sub(1), rank) {
                    return Err("a softmax is only known along the last axis".into());
                }
                math::softmax(&mut out.data, *out.shape.last().ok_or("it has no axis")?);
                Ok(out)
            }
            Operator::Multiply => multiplied(get(0)?, get(1)?, buffers),
            Operator::Project(filter, drops_axis) => {
                let from = get(0)?;
                if from.is_picture || from.shape.last() != Some(&filter.inputs) {
                    return Err("these matrices do not fit".into());
                }
                let mut shape = from.shape.clone();
                let pixels: usize = shape[..shape.len() - 1].iter().product();
                if let Some(last) = shape.last_mut() {
                    *last = filter.outputs;
                }
                let mut out = buffers.take(pixels * filter.outputs);
                filter.run_points(&from.data, &mut out, |_| {});
                if *drops_axis {
                    shape.pop();
                }
                Ok(Tensor::plain(shape, out))
            }
            Operator::Reshape => {
                let mut out = owned()?.into_plain();
                out.shape = new_shape(&out.shape, &get(1)?.data)?;
                Ok(out)
            }
            Operator::Transpose(order) => {
                let plain = get(0)?.clone().into_plain();
                let rank = plain.shape.len();
                if order.len() != rank || (0..rank).any(|axis| !order.contains(&axis)) {
                    return Err("the axes do not fit".into());
                }
                let data = permute(&plain.data, &plain.shape, order);
                let shape = order.iter().map(|axis| plain.shape[*axis]).collect();
                Ok(Tensor::plain(shape, data))
            }
            Operator::Squeeze(axes) => {
                let mut out = owned()?.into_plain();
                let rank = out.shape.len();
                let mut axis = 0;
                out.shape.retain(|size| {
                    axis += 1;
                    !(*size == 1 && has_axis(axes, axis - 1, rank))
                });
                Ok(out)
            }
            Operator::Unsqueeze(axes) => {
                let mut out = owned()?.into_plain();
                let rank = out.shape.len() + axes.len();
                for axis in 0..rank {
                    if has_axis(axes, axis, rank) {
                        out.shape.insert(axis, 1);
                    }
                }
                Ok(out)
            }
            Operator::Shape => {
                let shape = &get(0)?.shape;
                let data = shape.iter().map(|size| *size as f32).collect();
                Ok(Tensor::plain(vec![shape.len()], data))
            }
            Operator::Slice => {
                let from = get(0)?.clone().into_plain();
                let one = |index: usize| match &get(index)?.data[..] {
                    [one] => Ok(*one),
                    _ => Err("only one axis can be cut".to_owned()),
                };
                let axis = if self.inputs.len() > 3 { one(3)? } else { 0.0 };
                let rank = from.shape.len() as f32;
                let axis = (if axis < 0.0 { axis + rank } else { axis }) as usize;
                let length = *from.shape.get(axis).ok_or("the axis is missing")?;
                if self.inputs.len() > 4 && one(4)? != 1.0 {
                    return Err("a cut with steps is not known".into());
                }
                let edge = |value: f32| {
                    let value = if value < 0.0 {
                        value + length as f32
                    } else {
                        value
                    };
                    value.clamp(0.0, length as f32) as usize
                };
                let start = edge(one(1)?);
                let count = edge(one(2)?).saturating_sub(start);
                let inner: usize = from.shape[axis + 1..].iter().product();
                let mut data = Vec::new();
                for part in from.data.chunks_exact((length * inner).max(1)) {
                    data.extend(&part[start * inner..][..count * inner]);
                }
                let mut shape = from.shape;
                shape[axis] = count;
                Ok(Tensor::plain(shape, data))
            }
        }
    }
}

/// Whether an axis is among some that may be counted from the end.
fn has_axis(axes: &[i64], axis: usize, rank: usize) -> bool {
    axes.contains(&(axis as i64)) || axes.contains(&(axis as i64 - rank as i64))
}

fn filtered(
    filter: &Filter,
    function: Option<Function>,
    input: &Tensor,
    buffers: &mut Buffers,
) -> Result<Tensor> {
    let picture;
    let input = if input.is_picture || input.shape.len() != 4 {
        input
    } else {
        picture = input.to_picture();
        &picture
    };
    let size = input.size()?;
    let out_size = filter.output_size(size).ok_or("the picture does not fit")?;
    let mut out = buffers.take(out_size.len());
    filter.run(&input.data, size, &mut out, out_size, |out| {
        if let Some(function) = function {
            function.apply(out);
        }
    });
    Ok(Tensor::picture(out_size, out))
}

/// Puts the channels of each pixel into a square of pixels.
fn squares_to_pixels(from: &Tensor, side: usize, buffers: &mut Buffers) -> Result<Tensor> {
    let size = from.size()?;
    let channels = size.channels / (side * side);
    let out_size = Size {
        height: size.height * side,
        width: size.width * side,
        channels,
        ..size
    };
    let mut out = buffers.take(out_size.len());
    let count = side * channels;
    math::rows(&mut out, out_size.width * channels, |y, row| {
        let from = &from.data[y / side * size.width * size.channels..];
        let pixels = row.chunks_exact_mut(count.max(1));
        for (pixels, from) in pixels.zip(from.chunks_exact(size.channels)) {
            pixels.copy_from_slice(&from[y % side * count..][..count]);
        }
    });
    Ok(Tensor::picture(out_size, out))
}

fn repeated(from: &Tensor, times: usize, buffers: &mut Buffers) -> Result<Tensor> {
    let size = from.size()?;
    let out_size = Size {
        height: size.height * times,
        width: size.width * times,
        ..size
    };
    let mut out = buffers.take(out_size.len());
    let row = out_size.width * size.channels;
    math::rows(&mut out, row * times, |y, rows| {
        let from = &from.data[y * size.width * size.channels..];
        let (first, others) = rows.split_at_mut(row);
        let pixels = first.chunks_exact_mut(times * size.channels);
        for (pixels, from) in pixels.zip(from.chunks_exact(size.channels)) {
            for pixel in pixels.chunks_exact_mut(size.channels) {
                pixel.copy_from_slice(from);
            }
        }
        for other in others.chunks_exact_mut(row) {
            other.copy_from_slice(first);
        }
    });
    Ok(Tensor::picture(out_size, out))
}

fn pooled(
    from: &Tensor,
    is_mean: bool,
    kernel: [usize; 2],
    strides: [usize; 2],
    pads: [usize; 4],
    buffers: &mut Buffers,
) -> Result<Tensor> {
    let size = from.size()?;
    let [top, left, bottom, right] = pads;
    let steps = |length: usize, axis: usize| {
        let rest = length.checked_sub(kernel[axis]);
        rest.map(|rest| rest / strides[axis] + 1)
            .ok_or("the picture is too small")
    };
    let out_size = Size {
        height: steps(size.height + top + bottom, 0)?,
        width: steps(size.width + left + right, 1)?,
        ..size
    };
    let mut out = buffers.take(out_size.len());
    let share = 1.0 / (kernel[0] * kernel[1]) as f32;
    let picture = size.height * size.width * size.channels;
    math::rows(&mut out, out_size.width * size.channels, |line, out| {
        let (image, y) = (line / out_size.height, line % out_size.height);
        for (x, out) in out.chunks_exact_mut(size.channels).enumerate() {
            out.fill(if is_mean { 0.0 } else { f32::MIN });
            // Places outside of the picture do not count.
            for row in (y * strides[0]..).take(kernel[0]) {
                for column in (x * strides[1]..).take(kernel[1]) {
                    let (row, column) = (row.wrapping_sub(top), column.wrapping_sub(left));
                    if row < size.height && column < size.width {
                        let at = image * picture + (row * size.width + column) * size.channels;
                        let values = out.iter_mut().zip(&from.data[at..]);
                        if is_mean {
                            values.for_each(|(out, value)| *out += value * share);
                        } else {
                            values.for_each(|(out, v)| *out = if *v > *out { *v } else { *out });
                        }
                    }
                }
            }
        }
    });
    Ok(Tensor::picture(out_size, out))
}

fn picture_mean(from: &Tensor) -> Result<Tensor> {
    let size = from.size()?;
    let pixels = size.height * size.width;
    let mut out = vec![0.0; size.count * size.channels];
    let pictures = from.data.chunks_exact(pixels * size.channels);
    for (out, picture) in out.chunks_exact_mut(size.channels).zip(pictures) {
        // Sums of rows keep small numbers from being lost in large ones.
        let mut sums = vec![0.0; size.channels];
        for row in picture.chunks_exact(size.width * size.channels) {
            sums.fill(0.0);
            for pixel in row.chunks_exact(size.channels) {
                for (sum, value) in sums.iter_mut().zip(pixel) {
                    *sum += value;
                }
            }
            for (out, sum) in out.iter_mut().zip(&sums) {
                *out += sum / pixels as f32;
            }
        }
    }
    let size = Size {
        height: 1,
        width: 1,
        ..size
    };
    Ok(Tensor::picture(size, out))
}

fn joined(parts: &[&Tensor], axis: i64, buffers: &mut Buffers) -> Result<Tensor> {
    if parts.is_empty() {
        return Err("nothing to join".into());
    }
    if parts.iter().all(|part| !part.is_picture) {
        return joined_plain(parts, axis);
    }
    let sizes = parts
        .iter()
        .map(|part| part.size())
        .collect::<Result<Vec<_>>>()?;
    let channels = sizes.iter().map(|size| size.channels).sum();
    let size = Size {
        channels,
        ..sizes[0]
    };
    if axis != 1
        || sizes
            .iter()
            .any(|other| Size { channels, ..*other } != size)
    {
        return Err("these pictures cannot be joined".into());
    }
    let mut out = buffers.take(size.len());
    math::rows(&mut out, size.width * channels, |y, out| {
        let mut start = 0;
        for (part, own) in parts.iter().zip(&sizes) {
            let from = &part.data[y * size.width * own.channels..];
            let pixels = out.chunks_exact_mut(channels);
            for (out, from) in pixels.zip(from.chunks_exact(own.channels)) {
                out[start..start + own.channels].copy_from_slice(from);
            }
            start += own.channels;
        }
    });
    Ok(Tensor::picture(size, out))
}

/// Joins numbers that are no pictures along any axis.
fn joined_plain(parts: &[&Tensor], axis: i64) -> Result<Tensor> {
    let mut shape = parts[0].shape.clone();
    let rank = shape.len();
    let axis = (0..rank).find(|at| has_axis(&[axis], *at, rank));
    let axis = axis.ok_or("there is no such axis")?;
    let is_alike = |part: &&Tensor| {
        let mut other = part.shape.clone();
        let is_long = other.len() == rank;
        is_long && {
            other[axis] = shape[axis];
            other == shape
        }
    };
    if !parts.iter().all(is_alike) {
        return Err("these numbers cannot be joined".into());
    }
    let outer: usize = shape[..axis].iter().product();
    let runs: Vec<_> = parts
        .iter()
        .map(|part| part.data.len() / outer.max(1))
        .collect();
    let mut data = Vec::with_capacity(parts.iter().map(|part| part.data.len()).sum());
    for at in 0..outer {
        for (part, run) in parts.iter().zip(&runs) {
            data.extend_from_slice(&part.data[at * run..(at + 1) * run]);
        }
    }
    shape[axis] = parts.iter().map(|part| part.shape[axis]).sum();
    Ok(Tensor::plain(shape, data))
}

fn multiplied(a: &Tensor, b: &Tensor, buffers: &mut Buffers) -> Result<Tensor> {
    let ([.., rows, inner], [.., other, columns]) = (&a.shape[..], &b.shape[..]) else {
        return Err("only matrices can be multiplied".into());
    };
    let outer = &a.shape[..a.shape.len() - 2];
    let fits = b.shape[..b.shape.len() - 2] == *outer;
    if a.is_picture || b.is_picture || inner != other || !fits {
        return Err("these matrices do not fit".into());
    }
    let count: usize = outer.iter().product();
    let mut out = buffers.take(count * rows * columns);
    math::rows(&mut out, rows * columns, |index, out| {
        let a = &a.data[index * rows * inner..][..rows * inner];
        let b = &b.data[index * inner * columns..][..inner * columns];
        Filter::matrix(b, *columns).run_points(a, out, |_| {});
    });
    let mut shape = a.shape.clone();
    if let Some(last) = shape.last_mut() {
        *last = *columns;
    }
    Ok(Tensor::plain(shape, out))
}

/// The shape that a list means, in which 0 stands for the old length and -1
/// for what is left.
fn new_shape(old: &[usize], list: &[f32]) -> Result<Vec<usize>> {
    let count: usize = old.iter().product();
    let sizes = list.iter().enumerate().map(|(axis, size)| match *size {
        0.0 => old.get(axis).copied().unwrap_or(1),
        size if size < 0.0 => 1,
        size => size as usize,
    });
    let mut out: Vec<_> = sizes.collect();
    let product = |sizes: &[usize]| sizes.iter().try_fold(1_usize, |a, b| a.checked_mul(*b));
    let known = product(&out).ok_or("the shape is too large")?;
    if let Some(axis) = list.iter().position(|size| *size < 0.0) {
        out[axis] = count / known.max(1);
    }
    match product(&out) == Some(count) {
        true => Ok(out),
        false => Err(format!("{count} numbers do not fit into {out:?}")),
    }
}

impl Function {
    fn apply(self, data: &mut [f32]) {
        match self {
            Self::Relu => math::each(data, |x| if x > 0.0 { x } else { 0.0 }),
            Self::Sigmoid => math::each(data, math::sigmoid),
            Self::HardSigmoid(alpha, beta) => {
                math::each(data, move |x| (alpha * x + beta).clamp(0.0, 1.0));
            }
            Self::HardSwish => math::each(data, |x| x * (x / 6.0 + 0.5).clamp(0.0, 1.0)),
            Self::Erf => math::each(data, math::erf),
            Self::Gelu => math::each(data, math::gelu),
            Self::Root => math::each(data, f32::sqrt),
        }
    }
}

impl Combination {
    fn of(self, a: f32, b: f32) -> f32 {
        match self {
            Self::Add => a + b,
            Self::Subtract => a - b,
            Self::Multiply => a * b,
            Self::Divide => a / b,
            Self::Power if b == 2.0 => a * a,
            Self::Power => a.powf(b),
        }
    }

    /// Combines each number of `data` with one of `other`, which starts again
    /// when it is shorter.
    fn pairs(self, data: &mut [f32], other: &[f32]) {
        match self {
            Self::Add => math::pairs(data, other, |a, b| a + b),
            Self::Subtract => math::pairs(data, other, |a, b| a - b),
            Self::Multiply => math::pairs(data, other, |a, b| a * b),
            Self::Divide => math::pairs(data, other, |a, b| a / b),
            Self::Power => math::pairs(data, other, move |a, b| Self::Power.of(a, b)),
        }
    }

    fn apply(self, mut a: Tensor, b: &Tensor, buffers: &mut Buffers) -> Result<Tensor> {
        if let [b] = b.data[..] {
            math::each(&mut a.data, |a| self.of(a, b));
            return Ok(a);
        }
        // Both have to lie in memory in the same way.
        let other;
        let mut b = b;
        if a.is_picture != b.is_picture {
            if a.shape.len() == 4 && b.shape.len() == 4 {
                other = b.to_picture();
                b = &other;
                a = if a.is_picture { a } else { a.to_picture() };
            } else {
                other = b.clone().into_plain();
                b = &other;
                a = a.into_plain();
            }
        }
        let (own, others) = (a.axes(), b.axes());
        // The other one is the same for each picture, or for each of its
        // pixels: a run at the end of the axes.
        let skipped = others.iter().take_while(|size| **size == 1).count();
        if own.ends_with(&others[skipped..]) && !own.is_empty() {
            self.pairs(&mut a.data, &b.data);
            return Ok(a);
        }
        if let ([n, _, _, c], [m, 1, 1, d]) = (&own[..], &others[..])
            && (n, c) == (m, d)
        {
            let picture = a.data.len() / n.max(&1);
            let pictures = a.data.chunks_exact_mut(picture);
            for (a, b) in pictures.zip(b.data.chunks_exact(*c)) {
                self.pairs(a, b);
            }
            return Ok(a);
        }
        let shape = common_shape(&a.shape, &b.shape)?;
        let data = {
            let (is_picture, lies) = (a.is_picture, common_shape(&own, &others)?);
            let spread = |tensor: &Tensor, axes: &[usize]| {
                let missing = lies.len() - axes.len();
                let steps = strides(axes);
                let axes = lies.iter().enumerate().map(|(axis, length)| {
                    let own = axis.checked_sub(missing);
                    let step = own.map_or(0, |axis| if axes[axis] == 1 { 0 } else { steps[axis] });
                    (*length, step)
                });
                let axes: Vec<_> = axes.collect();
                let mut out = Vec::with_capacity(lies.iter().product());
                walk(&axes, 0, &mut |at| out.push(tensor.data[at]));
                out
            };
            let mut data = spread(&a, &own);
            self.pairs(&mut data, &spread(b, &others));
            Tensor {
                shape,
                data,
                is_picture,
            }
        };
        buffers.give(a.data);
        Ok(data)
    }
}

/// The shape of a combination, in which axes of length 1 are repeated.
fn common_shape(a: &[usize], b: &[usize]) -> Result<Vec<usize>> {
    let rank = a.len().max(b.len());
    let size = |shape: &[usize], axis: usize| {
        let own = (axis + shape.len()).checked_sub(rank);
        own.map_or(1, |axis| shape[axis])
    };
    let sizes = (0..rank).map(|axis| match (size(a, axis), size(b, axis)) {
        (a, b) if a == b || b == 1 => Ok(a),
        (1, b) => Ok(b),
        _ => Err(format!("shapes {a:?} and {b:?} do not fit")),
    });
    let shape: Vec<_> = sizes.collect::<Result<_>>()?;
    let count = shape.iter().try_fold(1_usize, |a, b| a.checked_mul(*b));
    match count.is_some_and(|count| count <= MAX_NUMBERS) {
        true => Ok(shape),
        false => Err("the result is too large".into()),
    }
}
