// Small baseline JPEG encoder used on non-Windows targets where WIC is not
// available. Standard Annex K quantization/Huffman tables, 4:2:0 chroma.

const ZIGZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34,
    27, 20, 13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44,
    51, 58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

const LUMA_Q: [u8; 64] = [
    16, 11, 10, 16, 24, 40, 51, 61, 12, 12, 14, 19, 26, 58, 60, 55, 14, 13, 16, 24, 40, 57,
    69, 56, 14, 17, 22, 29, 51, 87, 80, 62, 18, 22, 37, 56, 68, 109, 103, 77, 24, 35, 55,
    64, 81, 104, 113, 92, 49, 64, 78, 87, 103, 121, 120, 101, 72, 92, 95, 98, 112, 100,
    103, 99,
];

const CHROMA_Q: [u8; 64] = [
    17, 18, 24, 47, 99, 99, 99, 99, 18, 21, 26, 66, 99, 99, 99, 99, 24, 26, 56, 99, 99, 99,
    99, 99, 47, 66, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
    99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
];

const DC_LUMA_LENGTHS: [u8; 16] =
    [0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0];
const DC_CHROMA_LENGTHS: [u8; 16] =
    [0, 3, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0];
const DC_VALUES: [u8; 12] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];

const AC_LUMA_LENGTHS: [u8; 16] =
    [0, 2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 0x7D];
const AC_LUMA_VALUES: [u8; 162] = [
    0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21, 0x31, 0x41, 0x06, 0x13, 0x51,
    0x61, 0x07, 0x22, 0x71, 0x14, 0x32, 0x81, 0x91, 0xA1, 0x08, 0x23, 0x42, 0xB1, 0xC1,
    0x15, 0x52, 0xD1, 0xF0, 0x24, 0x33, 0x62, 0x72, 0x82, 0x09, 0x0A, 0x16, 0x17, 0x18,
    0x19, 0x1A, 0x25, 0x26, 0x27, 0x28, 0x29, 0x2A, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39,
    0x3A, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49, 0x4A, 0x53, 0x54, 0x55, 0x56, 0x57,
    0x58, 0x59, 0x5A, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69, 0x6A, 0x73, 0x74, 0x75,
    0x76, 0x77, 0x78, 0x79, 0x7A, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8A, 0x92,
    0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9A, 0xA2, 0xA3, 0xA4, 0xA5, 0xA6, 0xA7,
    0xA8, 0xA9, 0xAA, 0xB2, 0xB3, 0xB4, 0xB5, 0xB6, 0xB7, 0xB8, 0xB9, 0xBA, 0xC2, 0xC3,
    0xC4, 0xC5, 0xC6, 0xC7, 0xC8, 0xC9, 0xCA, 0xD2, 0xD3, 0xD4, 0xD5, 0xD6, 0xD7, 0xD8,
    0xD9, 0xDA, 0xE1, 0xE2, 0xE3, 0xE4, 0xE5, 0xE6, 0xE7, 0xE8, 0xE9, 0xEA, 0xF1, 0xF2,
    0xF3, 0xF4, 0xF5, 0xF6, 0xF7, 0xF8, 0xF9, 0xFA,
];

const AC_CHROMA_LENGTHS: [u8; 16] =
    [0, 2, 1, 2, 4, 4, 3, 4, 7, 5, 4, 4, 0, 1, 2, 0x77];
const AC_CHROMA_VALUES: [u8; 162] = [
    0x00, 0x01, 0x02, 0x03, 0x11, 0x04, 0x05, 0x21, 0x31, 0x06, 0x12, 0x41, 0x51, 0x07,
    0x61, 0x71, 0x13, 0x22, 0x32, 0x81, 0x08, 0x14, 0x42, 0x91, 0xA1, 0xB1, 0xC1, 0x09,
    0x23, 0x33, 0x52, 0xF0, 0x15, 0x62, 0x72, 0xD1, 0x0A, 0x16, 0x24, 0x34, 0xE1, 0x25,
    0xF1, 0x17, 0x18, 0x19, 0x1A, 0x26, 0x27, 0x28, 0x29, 0x2A, 0x35, 0x36, 0x37, 0x38,
    0x39, 0x3A, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49, 0x4A, 0x53, 0x54, 0x55, 0x56,
    0x57, 0x58, 0x59, 0x5A, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69, 0x6A, 0x73, 0x74,
    0x75, 0x76, 0x77, 0x78, 0x79, 0x7A, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89,
    0x8A, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9A, 0xA2, 0xA3, 0xA4, 0xA5,
    0xA6, 0xA7, 0xA8, 0xA9, 0xAA, 0xB2, 0xB3, 0xB4, 0xB5, 0xB6, 0xB7, 0xB8, 0xB9, 0xBA,
    0xC2, 0xC3, 0xC4, 0xC5, 0xC6, 0xC7, 0xC8, 0xC9, 0xCA, 0xD2, 0xD3, 0xD4, 0xD5, 0xD6,
    0xD7, 0xD8, 0xD9, 0xDA, 0xE2, 0xE3, 0xE4, 0xE5, 0xE6, 0xE7, 0xE8, 0xE9, 0xEA, 0xF2,
    0xF3, 0xF4, 0xF5, 0xF6, 0xF7, 0xF8, 0xF9, 0xFA,
];

fn build_codes(lengths: &[u8; 16], values: &[u8]) -> [(u16, u8); 256] {
    let mut table = [(0u16, 0u8); 256];
    let mut code = 0u32;
    let mut index = 0usize;
    for (slot, count) in lengths.iter().enumerate() {
        let length = (slot + 1) as u8;
        for _ in 0..*count {
            if let Some(&value) = values.get(index) {
                table[value as usize] = (code as u16, length);
            }
            code += 1;
            index += 1;
        }
        code <<= 1;
    }
    table
}

fn scaled_table(base: &[u8; 64], quality: u32) -> [u8; 64] {
    let quality = quality.clamp(1, 100);
    let scale = if quality < 50 { 5000 / quality } else { 200 - quality * 2 };
    let mut out = [0u8; 64];
    for (slot, value) in out.iter_mut().zip(base.iter()) {
        *slot = (((u32::from(*value) * scale + 50) / 100).clamp(1, 255)) as u8;
    }
    out
}

struct BitWriter {
    out: Vec<u8>,
    accumulator: u32,
    bits: u8,
}

impl BitWriter {
    fn new() -> Self {
        Self {
            out: Vec::new(),
            accumulator: 0,
            bits: 0,
        }
    }

    fn push_byte(&mut self, byte: u8) {
        self.out.push(byte);
        if byte == 0xFF {
            self.out.push(0x00);
        }
    }

    fn write_bits(&mut self, value: u32, count: u8) {
        if count == 0 {
            return;
        }
        let mask = (1u32 << count) - 1;
        self.accumulator = (self.accumulator << count) | (value & mask);
        self.bits += count;
        while self.bits >= 8 {
            self.bits -= 8;
            let byte = ((self.accumulator >> self.bits) & 0xFF) as u8;
            self.push_byte(byte);
        }
    }

    fn finish(mut self) -> Vec<u8> {
        if self.bits > 0 {
            let pad = 8 - self.bits;
            let byte = ((self.accumulator << pad) | ((1u32 << pad) - 1)) as u8;
            self.push_byte(byte);
        }
        self.out
    }
}

fn huffman(bits: &mut BitWriter, table: &[(u16, u8); 256], symbol: u8) {
    let (code, length) = table[symbol as usize];
    bits.write_bits(u32::from(code), length);
}

fn magnitude(value: i32) -> (u8, u16) {
    if value == 0 {
        return (0, 0);
    }
    let absolute = value.unsigned_abs();
    let size = (32 - absolute.leading_zeros()) as u8;
    let bits = if value > 0 {
        value as u16
    } else {
        (value + ((1i32 << size) - 1)) as u16
    };
    (size, bits & ((1u32 << size) - 1) as u16)
}

fn fdct(samples: &[f32; 64], cos: &[[f32; 8]; 8]) -> [f32; 64] {
    let mut temp = [0f32; 64];
    for y in 0..8 {
        for u in 0..8 {
            let mut sum = 0f32;
            for x in 0..8 {
                sum += samples[y * 8 + x] * cos[u][x];
            }
            if u == 0 {
                sum *= std::f32::consts::FRAC_1_SQRT_2;
            }
            temp[y * 8 + u] = sum;
        }
    }
    let mut out = [0f32; 64];
    for u in 0..8 {
        for v in 0..8 {
            let mut sum = 0f32;
            for y in 0..8 {
                sum += temp[y * 8 + u] * cos[v][y];
            }
            if v == 0 {
                sum *= std::f32::consts::FRAC_1_SQRT_2;
            }
            out[v * 8 + u] = sum * 0.25;
        }
    }
    out
}

fn encode_block(
    bits: &mut BitWriter,
    samples: &[f32; 64],
    quant: &[u8; 64],
    previous_dc: i32,
    dc_table: &[(u16, u8); 256],
    ac_table: &[(u16, u8); 256],
    cos: &[[f32; 8]; 8],
) -> i32 {
    let transformed = fdct(samples, cos);
    let mut coefficients = [0i32; 64];
    for (slot, natural) in ZIGZAG.iter().enumerate() {
        let quantized = (transformed[*natural] / f32::from(quant[*natural])).round() as i32;
        coefficients[slot] = quantized.clamp(-1023, 1023);
    }
    let dc = coefficients[0];
    let (size, value) = magnitude(dc - previous_dc);
    huffman(bits, dc_table, size);
    bits.write_bits(u32::from(value), size);
    let mut zero_run = 0u32;
    for &coefficient in &coefficients[1..] {
        if coefficient == 0 {
            zero_run += 1;
        } else {
            while zero_run > 15 {
                huffman(bits, ac_table, 0xF0);
                zero_run -= 16;
            }
            let (size, value) = magnitude(coefficient);
            huffman(bits, ac_table, ((zero_run << 4) | u32::from(size)) as u8);
            bits.write_bits(u32::from(value), size);
            zero_run = 0;
        }
    }
    if coefficients[63] == 0 {
        huffman(bits, ac_table, 0x00);
    }
    dc
}

fn rgb_at(pixels: &[u8], width: usize, height: usize, bgra: bool, x: usize, y: usize) -> (f32, f32, f32) {
    let px = x.min(width - 1);
    let py = y.min(height - 1);
    let index = (py * width + px) * 4;
    let (r, g, b) = if bgra {
        (pixels[index + 2], pixels[index + 1], pixels[index])
    } else {
        (pixels[index], pixels[index + 1], pixels[index + 2])
    };
    (f32::from(r), f32::from(g), f32::from(b))
}

fn segment(out: &mut Vec<u8>, marker: u8, data: &[u8]) {
    out.extend_from_slice(&[0xFF, marker]);
    out.extend_from_slice(&((data.len() + 2) as u16).to_be_bytes());
    out.extend_from_slice(data);
}

fn huffman_segment(out: &mut Vec<u8>, class: u8, id: u8, lengths: &[u8; 16], values: &[u8]) {
    let mut data = Vec::with_capacity(1 + 16 + values.len());
    data.push((class << 4) | id);
    data.extend_from_slice(lengths);
    data.extend_from_slice(values);
    segment(out, 0xC4, &data);
}

fn quant_segment(out: &mut Vec<u8>, id: u8, table: &[u8; 64]) {
    let mut data = Vec::with_capacity(65);
    data.push(id);
    for natural in ZIGZAG {
        data.push(table[natural]);
    }
    segment(out, 0xDB, &data);
}

fn encode(pixels: &[u8], width: u32, height: u32, bgra: bool) -> Result<Vec<u8>, String> {
    if width == 0 || height == 0 || width > 65_535 || height > 65_535 {
        return Err("JPEG source dimensions are invalid".into());
    }
    let (width_usize, height_usize) = (width as usize, height as usize);
    if pixels.len() < width_usize * height_usize * 4 {
        return Err("JPEG source pixels invalid".into());
    }
    let quality = 85;
    let luma_q = scaled_table(&LUMA_Q, quality);
    let chroma_q = scaled_table(&CHROMA_Q, quality);
    let dc_luma = build_codes(&DC_LUMA_LENGTHS, &DC_VALUES);
    let dc_chroma = build_codes(&DC_CHROMA_LENGTHS, &DC_VALUES);
    let ac_luma = build_codes(&AC_LUMA_LENGTHS, &AC_LUMA_VALUES);
    let ac_chroma = build_codes(&AC_CHROMA_LENGTHS, &AC_CHROMA_VALUES);
    let mut cos = [[0f32; 8]; 8];
    for (u, row) in cos.iter_mut().enumerate() {
        for (x, value) in row.iter_mut().enumerate() {
            *value = (((2 * x + 1) as f32 * u as f32 * std::f32::consts::PI) / 16.0).cos();
        }
    }
    let mut out = Vec::new();
    out.extend_from_slice(&[0xFF, 0xD8]);
    let mut app0 = Vec::new();
    app0.extend_from_slice(b"JFIF\0");
    app0.extend_from_slice(&[1, 1, 0, 0, 1, 0, 1, 0, 0]);
    segment(&mut out, 0xE0, &app0);
    quant_segment(&mut out, 0, &luma_q);
    quant_segment(&mut out, 1, &chroma_q);
    let mut frame = Vec::with_capacity(15);
    frame.push(8);
    frame.extend_from_slice(&(height as u16).to_be_bytes());
    frame.extend_from_slice(&(width as u16).to_be_bytes());
    frame.push(3);
    frame.extend_from_slice(&[1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
    segment(&mut out, 0xC0, &frame);
    huffman_segment(&mut out, 0, 0, &DC_LUMA_LENGTHS, &DC_VALUES);
    huffman_segment(&mut out, 1, 0, &AC_LUMA_LENGTHS, &AC_LUMA_VALUES);
    huffman_segment(&mut out, 0, 1, &DC_CHROMA_LENGTHS, &DC_VALUES);
    huffman_segment(&mut out, 1, 1, &AC_CHROMA_LENGTHS, &AC_CHROMA_VALUES);
    let scan = [3, 1, 0x00, 2, 0x11, 3, 0x11, 0, 63, 0];
    segment(&mut out, 0xDA, &scan);

    let mut bits = BitWriter::new();
    let mcu_columns = (width_usize + 15) / 16;
    let mcu_rows = (height_usize + 15) / 16;
    let (mut y_dc, mut cb_dc, mut cr_dc) = (0i32, 0i32, 0i32);
    let mut block = [0f32; 64];
    for mcu_y in 0..mcu_rows {
        for mcu_x in 0..mcu_columns {
            for block_y in 0..2 {
                for block_x in 0..2 {
                    for y in 0..8 {
                        for x in 0..8 {
                            let (r, g, b) = rgb_at(
                                pixels,
                                width_usize,
                                height_usize,
                                bgra,
                                mcu_x * 16 + block_x * 8 + x,
                                mcu_y * 16 + block_y * 8 + y,
                            );
                            block[y * 8 + x] = 0.299 * r + 0.587 * g + 0.114 * b - 128.0;
                        }
                    }
                    y_dc = encode_block(
                        &mut bits, &block, &luma_q, y_dc, &dc_luma, &ac_luma, &cos,
                    );
                }
            }
            for plane in 0..2 {
                for y in 0..8 {
                    for x in 0..8 {
                        let mut sum = (0f32, 0f32, 0f32);
                        for dy in 0..2 {
                            for dx in 0..2 {
                                let (r, g, b) = rgb_at(
                                    pixels,
                                    width_usize,
                                    height_usize,
                                    bgra,
                                    mcu_x * 16 + x * 2 + dx,
                                    mcu_y * 16 + y * 2 + dy,
                                );
                                sum.0 += r;
                                sum.1 += g;
                                sum.2 += b;
                            }
                        }
                        let (r, g, b) = (sum.0 / 4.0, sum.1 / 4.0, sum.2 / 4.0);
                        block[y * 8 + x] = if plane == 0 {
                            -0.168_736 * r - 0.331_264 * g + 0.5 * b
                        } else {
                            0.5 * r - 0.418_688 * g - 0.081_312 * b
                        };
                    }
                }
                if plane == 0 {
                    cb_dc = encode_block(
                        &mut bits, &block, &chroma_q, cb_dc, &dc_chroma, &ac_chroma, &cos,
                    );
                } else {
                    cr_dc = encode_block(
                        &mut bits, &block, &chroma_q, cr_dc, &dc_chroma, &ac_chroma, &cos,
                    );
                }
            }
        }
    }
    out.extend_from_slice(&bits.finish());
    out.extend_from_slice(&[0xFF, 0xD9]);
    Ok(out)
}

pub(crate) fn encode_bgra(bgra: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
    encode(bgra, width, height, true)
}

pub(crate) fn encode_rgba(rgba: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
    encode(rgba, width, height, false)
}
