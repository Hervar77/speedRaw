//! Writes an ONNX model. Only as much of the format (Protobuf) as the test needs.

fn varint(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push(v as u8 | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn int(out: &mut Vec<u8>, field: u64, v: i64) {
    varint(out, field << 3);
    varint(out, v as u64);
}

fn bytes(out: &mut Vec<u8>, field: u64, v: &[u8]) {
    varint(out, field << 3 | 2);
    varint(out, v.len() as u64);
    out.extend_from_slice(v);
}

pub enum Value<'a> {
    Int(i64),
    Ints(&'a [i64]),
    Text(&'a str),
}

fn tensor_info(name: &str, shape: [i64; 4]) -> Vec<u8> {
    let mut dims = Vec::new();
    for d in shape {
        let mut dim = Vec::new();
        int(&mut dim, 1, d);
        bytes(&mut dims, 1, &dim);
    }
    let mut tensor = Vec::new();
    int(&mut tensor, 1, 1);
    bytes(&mut tensor, 2, &dims);
    let (mut kind, mut info) = (Vec::new(), Vec::new());
    bytes(&mut kind, 1, &tensor);
    bytes(&mut info, 1, name.as_bytes());
    bytes(&mut info, 2, &kind);
    info
}

pub struct Graph {
    body: Vec<u8>,
    count: usize,
    random: u32,
}

impl Graph {
    pub fn new(input: &str, shape: [i64; 4]) -> Self {
        let mut body = Vec::new();
        bytes(&mut body, 2, b"mask");
        bytes(&mut body, 11, &tensor_info(input, shape));
        Self { body, count: 0, random: 1 }
    }

    pub fn node(&mut self, op: &str, inputs: &[&str], attributes: &[(&str, Value)]) -> String {
        self.count += 1;
        let output = format!("t{}", self.count);
        let mut node = Vec::new();
        inputs.iter().for_each(|i| bytes(&mut node, 1, i.as_bytes()));
        bytes(&mut node, 2, output.as_bytes());
        bytes(&mut node, 4, op.as_bytes());
        for (name, value) in attributes {
            let mut a = Vec::new();
            bytes(&mut a, 1, name.as_bytes());
            match value {
                Value::Int(v) => {
                    int(&mut a, 3, *v);
                    int(&mut a, 20, 2);
                }
                Value::Ints(v) => {
                    v.iter().for_each(|v| int(&mut a, 8, *v));
                    int(&mut a, 20, 7);
                }
                Value::Text(v) => {
                    bytes(&mut a, 4, v.as_bytes());
                    int(&mut a, 20, 3);
                }
            }
            bytes(&mut node, 5, &a);
        }
        bytes(&mut self.body, 1, &node);
        output
    }

    fn constant(&mut self, shape: &[i64], data: &[f32]) -> String {
        self.count += 1;
        let name = format!("w{}", self.count);
        let mut t = Vec::new();
        shape.iter().for_each(|d| int(&mut t, 1, *d));
        int(&mut t, 2, 1);
        bytes(&mut t, 8, name.as_bytes());
        let raw: Vec<u8> = data.iter().flat_map(|v| v.to_le_bytes()).collect();
        bytes(&mut t, 9, &raw);
        bytes(&mut self.body, 5, &t);
        name
    }

    /// Convolution with random weights whose size keeps the values in the usual range.
    pub fn conv(
        &mut self,
        x: &str,
        from: usize,
        to: usize,
        kernel: i64,
        stride: i64,
        groups: usize,
    ) -> String {
        let each = from / groups * (kernel * kernel) as usize;
        let scale = (3.0 / each as f32).sqrt();
        let weights: Vec<f32> = (0..to * each)
            .map(|_| {
                self.random ^= self.random << 13;
                self.random ^= self.random >> 17;
                self.random ^= self.random << 5;
                (self.random as f32 / u32::MAX as f32 * 2.0 - 1.0) * scale
            })
            .collect();
        let shape = [to as i64, (from / groups) as i64, kernel, kernel];
        let (w, b) = (self.constant(&shape, &weights), self.constant(&[to as i64], &vec![0.01; to]));
        let pad = kernel / 2;
        self.node(
            "Conv",
            &[x, &w, &b],
            &[
                ("kernel_shape", Value::Ints(&[kernel, kernel])),
                ("strides", Value::Ints(&[stride, stride])),
                ("pads", Value::Ints(&[pad, pad, pad, pad])),
                ("group", Value::Int(groups as i64)),
            ],
        )
    }

    /// Doubles width and height.
    pub fn double(&mut self, x: &str) -> String {
        let scales = self.constant(&[4], &[1.0, 1.0, 2.0, 2.0]);
        self.node(
            "Resize",
            &[x, "", &scales],
            &[("mode", Value::Text("linear")), ("coordinate_transformation_mode", Value::Text("asymmetric"))],
        )
    }

    pub fn concat(&mut self, a: &str, b: &str) -> String {
        self.node("Concat", &[a, b], &[("axis", Value::Int(1))])
    }

    pub fn finish(mut self, output: &str, shape: [i64; 4]) -> Vec<u8> {
        bytes(&mut self.body, 12, &tensor_info(output, shape));
        let (mut opset, mut model) = (Vec::new(), Vec::new());
        int(&mut opset, 2, 17);
        int(&mut model, 1, 8);
        bytes(&mut model, 8, &opset);
        bytes(&mut model, 7, &self.body);
        model
    }
}
