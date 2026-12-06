// ISO/IEC 18004 QR Code encoder (Versions 1..=10, Byte mode, ECC Level M).

#[derive(Debug, Clone)]
pub struct QrCode {
    pub size: usize,
    pub modules: Vec<bool>,
}

struct VersionSpec {
    version: usize,
    total_data_cw: usize,
    ec_cw_per_block: usize,
    blocks_g1: usize,
    data_cw_g1: usize,
    blocks_g2: usize,
    data_cw_g2: usize,
    alignments: &'static [usize],
}

// ISO/IEC 18004 Table 9 (Error Correction Level M) & Annex E Table E.1
const VERSION_SPECS: &[VersionSpec] = &[
    VersionSpec {
        version: 1,
        total_data_cw: 16,
        ec_cw_per_block: 10,
        blocks_g1: 1,
        data_cw_g1: 16,
        blocks_g2: 0,
        data_cw_g2: 0,
        alignments: &[],
    },
    VersionSpec {
        version: 2,
        total_data_cw: 28,
        ec_cw_per_block: 16,
        blocks_g1: 1,
        data_cw_g1: 28,
        blocks_g2: 0,
        data_cw_g2: 0,
        alignments: &[6, 18],
    },
    VersionSpec {
        version: 3,
        total_data_cw: 44,
        ec_cw_per_block: 26,
        blocks_g1: 1,
        data_cw_g1: 44,
        blocks_g2: 0,
        data_cw_g2: 0,
        alignments: &[6, 22],
    },
    VersionSpec {
        version: 4,
        total_data_cw: 64,
        ec_cw_per_block: 18,
        blocks_g1: 2,
        data_cw_g1: 32,
        blocks_g2: 0,
        data_cw_g2: 0,
        alignments: &[6, 26],
    },
    VersionSpec {
        version: 5,
        total_data_cw: 86,
        ec_cw_per_block: 24,
        blocks_g1: 2,
        data_cw_g1: 43,
        blocks_g2: 0,
        data_cw_g2: 0,
        alignments: &[6, 30],
    },
    VersionSpec {
        version: 6,
        total_data_cw: 108,
        ec_cw_per_block: 16,
        blocks_g1: 4,
        data_cw_g1: 27,
        blocks_g2: 0,
        data_cw_g2: 0,
        alignments: &[6, 34],
    },
    VersionSpec {
        version: 7,
        total_data_cw: 124,
        ec_cw_per_block: 18,
        blocks_g1: 4,
        data_cw_g1: 31,
        blocks_g2: 0,
        data_cw_g2: 0,
        alignments: &[6, 22, 38],
    },
    VersionSpec {
        version: 8,
        total_data_cw: 154,
        ec_cw_per_block: 22,
        blocks_g1: 2,
        data_cw_g1: 38,
        blocks_g2: 2,
        data_cw_g2: 39,
        alignments: &[6, 24, 42],
    },
    VersionSpec {
        version: 9,
        total_data_cw: 182,
        ec_cw_per_block: 22,
        blocks_g1: 3,
        data_cw_g1: 36,
        blocks_g2: 2,
        data_cw_g2: 37,
        alignments: &[6, 26, 46],
    },
    VersionSpec {
        version: 10,
        total_data_cw: 216,
        ec_cw_per_block: 26,
        blocks_g1: 4,
        data_cw_g1: 43,
        blocks_g2: 1,
        data_cw_g2: 44,
        alignments: &[6, 28, 50],
    },
];

impl QrCode {
    pub fn encode(data: &[u8]) -> Result<Self, String> {
        let spec = VERSION_SPECS
            .iter()
            .find(|s| {
                let count_bits = if s.version <= 9 { 8 } else { 16 };
                let needed_bits = 4 + count_bits + data.len() * 8;
                needed_bits <= s.total_data_cw * 8
            })
            .ok_or_else(|| "data too long for QR versions 1..=10".to_string())?;

        let codewords = build_codewords(data, spec);
        let size = spec.version * 4 + 17;

        let mut base = vec![false; size * size];
        let mut is_func = vec![false; size * size];

        draw_function_patterns(spec, size, &mut base, &mut is_func);
        place_data_bits(size, &codewords, &mut base, &is_func);

        let mut best_mask = 0u8;
        let mut best_penalty = u32::MAX;
        let mut best_modules = Vec::new();

        for mask in 0..8u8 {
            let mut candidate = base.clone();
            apply_mask(size, mask, &mut candidate, &is_func);
            draw_format_bits(size, mask, &mut candidate);
            let penalty = compute_penalty(size, &candidate);
            if penalty < best_penalty {
                best_penalty = penalty;
                best_mask = mask;
                best_modules = candidate;
            }
        }
        let _ = best_mask;

        Ok(Self {
            size,
            modules: best_modules,
        })
    }

    pub fn get(&self, x: usize, y: usize) -> bool {
        self.modules[y * self.size + x]
    }

    pub fn render_terminal_utf8(&self) -> String {
        let quiet = 2usize;
        let total = self.size + quiet * 2;
        let at = |x: usize, y: usize| -> bool {
            if x < quiet || y < quiet || x >= quiet + self.size || y >= quiet + self.size {
                false
            } else {
                self.get(x - quiet, y - quiet)
            }
        };

        let mut out = String::new();
        let mut y = 0;
        while y < total {
            out.push_str("\x1b[30;47m");
            for x in 0..total {
                let top = at(x, y);
                let bot = if y + 1 < total { at(x, y + 1) } else { false };
                let ch = match (top, bot) {
                    (true, true) => '█',
                    (true, false) => '▀',
                    (false, true) => '▄',
                    (false, false) => ' ',
                };
                out.push(ch);
            }
            out.push_str("\x1b[0m\n");
            y += 2;
        }
        out
    }

    pub fn render_svg(&self, scale: usize) -> String {
        let quiet = 4usize;
        let dim = (self.size + quiet * 2) * scale;
        let mut out = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {dim} {dim}\" width=\"{dim}\" height=\"{dim}\" shape-rendering=\"crispEdges\">\n<rect width=\"100%\" height=\"100%\" fill=\"#ffffff\"/>\n<path fill=\"#000000\" d=\""
        );
        for y in 0..self.size {
            for x in 0..self.size {
                if self.get(x, y) {
                    let px = (x + quiet) * scale;
                    let py = (y + quiet) * scale;
                    use std::fmt::Write;
                    let _ = write!(out, "M{px} {py}h{scale}v{scale}h-{scale}z");
                }
            }
        }
        out.push_str("\"/>\n</svg>\n");
        out
    }
}

struct BitBuf {
    bits: Vec<bool>,
}

impl BitBuf {
    fn new() -> Self {
        Self { bits: Vec::new() }
    }

    fn push_bits(&mut self, val: u32, len: usize) {
        for i in (0..len).rev() {
            self.bits.push(((val >> i) & 1) != 0);
        }
    }
}

fn build_codewords(data: &[u8], spec: &VersionSpec) -> Vec<u8> {
    let mut bb = BitBuf::new();
    // Byte mode = 0100
    bb.push_bits(0b0100, 4);
    let count_bits = if spec.version <= 9 { 8 } else { 16 };
    bb.push_bits(data.len() as u32, count_bits);
    for &b in data {
        bb.push_bits(b as u32, 8);
    }

    let capacity_bits = spec.total_data_cw * 8;
    let terminator = (capacity_bits - bb.bits.len()).min(4);
    bb.push_bits(0, terminator);
    while !bb.bits.len().is_multiple_of(8) {
        bb.bits.push(false);
    }

    let mut data_cw = Vec::with_capacity(spec.total_data_cw);
    for chunk in bb.bits.as_chunks::<8>().0 {
        let mut byte = 0u8;
        for &bit in chunk {
            byte = (byte << 1) | u8::from(bit);
        }
        data_cw.push(byte);
    }
    let pad_bytes = [0xECu8, 0x11u8];
    let mut pad_idx = 0;
    while data_cw.len() < spec.total_data_cw {
        data_cw.push(pad_bytes[pad_idx % 2]);
        pad_idx += 1;
    }

    // Split into RS blocks
    let mut data_blocks: Vec<&[u8]> = Vec::new();
    let mut ec_blocks: Vec<Vec<u8>> = Vec::new();
    let gen_poly = rs_generator(spec.ec_cw_per_block);

    let mut offset = 0;
    for _ in 0..spec.blocks_g1 {
        let block = &data_cw[offset..offset + spec.data_cw_g1];
        offset += spec.data_cw_g1;
        ec_blocks.push(rs_remainder(block, &gen_poly));
        data_blocks.push(block);
    }
    for _ in 0..spec.blocks_g2 {
        let block = &data_cw[offset..offset + spec.data_cw_g2];
        offset += spec.data_cw_g2;
        ec_blocks.push(rs_remainder(block, &gen_poly));
        data_blocks.push(block);
    }

    // Interleave data codewords, then EC codewords
    let max_data = spec.data_cw_g1.max(spec.data_cw_g2);
    let mut out = Vec::new();
    for i in 0..max_data {
        for block in &data_blocks {
            if i < block.len() {
                out.push(block[i]);
            }
        }
    }
    for i in 0..spec.ec_cw_per_block {
        for ec in &ec_blocks {
            out.push(ec[i]);
        }
    }
    out
}

fn gf_mul(mut a: u8, mut b: u8) -> u8 {
    let mut p = 0u8;
    for _ in 0..8 {
        if (b & 1) != 0 {
            p ^= a;
        }
        let hi = a & 0x80;
        a <<= 1;
        if hi != 0 {
            a ^= 0x1D;
        }
        b >>= 1;
    }
    p
}

fn rs_generator(degree: usize) -> Vec<u8> {
    let mut poly = vec![1u8];
    let mut root = 1u8;
    for _ in 0..degree {
        let mut next = vec![0u8; poly.len() + 1];
        for (i, &coef) in poly.iter().enumerate() {
            next[i] ^= coef;
            next[i + 1] ^= gf_mul(coef, root);
        }
        poly = next;
        root = gf_mul(root, 2);
    }
    poly
}

fn rs_remainder(data: &[u8], gen_poly: &[u8]) -> Vec<u8> {
    let degree = gen_poly.len() - 1;
    let mut rem = vec![0u8; degree];
    for &b in data {
        let factor = b ^ rem[0];
        rem.rotate_left(1);
        rem[degree - 1] = 0;
        for i in 0..degree {
            rem[i] ^= gf_mul(gen_poly[i + 1], factor);
        }
    }
    rem
}

fn set_func(
    size: usize,
    x: usize,
    y: usize,
    dark: bool,
    modules: &mut [bool],
    is_func: &mut [bool],
) {
    let idx = y * size + x;
    modules[idx] = dark;
    is_func[idx] = true;
}

fn draw_finder(size: usize, ox: isize, oy: isize, modules: &mut [bool], is_func: &mut [bool]) {
    for dy in -1..=7isize {
        for dx in -1..=7isize {
            let x = ox + dx;
            let y = oy + dy;
            if x < 0 || y < 0 || x >= size as isize || y >= size as isize {
                continue;
            }
            let dark = if (0..=6).contains(&dx) && (0..=6).contains(&dy) {
                dx == 0
                    || dx == 6
                    || dy == 0
                    || dy == 6
                    || ((2..=4).contains(&dx) && (2..=4).contains(&dy))
            } else {
                false
            };
            set_func(size, x as usize, y as usize, dark, modules, is_func);
        }
    }
}

fn draw_alignment(size: usize, cx: usize, cy: usize, modules: &mut [bool], is_func: &mut [bool]) {
    for dy in -2..=2isize {
        for dx in -2..=2isize {
            let x = (cx as isize + dx) as usize;
            let y = (cy as isize + dy) as usize;
            let dist = dx.abs().max(dy.abs());
            let dark = dist == 0 || dist == 2;
            set_func(size, x, y, dark, modules, is_func);
        }
    }
}

fn draw_function_patterns(
    spec: &VersionSpec,
    size: usize,
    modules: &mut [bool],
    is_func: &mut [bool],
) {
    // Timing patterns
    for i in 0..size {
        set_func(size, 6, i, i % 2 == 0, modules, is_func);
        set_func(size, i, 6, i % 2 == 0, modules, is_func);
    }

    // Finder patterns + separators
    draw_finder(size, 0, 0, modules, is_func);
    draw_finder(size, (size - 7) as isize, 0, modules, is_func);
    draw_finder(size, 0, (size - 7) as isize, modules, is_func);

    // Alignment patterns
    let coords = spec.alignments;
    for (i, &cy) in coords.iter().enumerate() {
        for (j, &cx) in coords.iter().enumerate() {
            let is_finder_corner = (i == 0 && j == 0)
                || (i == 0 && j + 1 == coords.len())
                || (i + 1 == coords.len() && j == 0);
            if !is_finder_corner {
                draw_alignment(size, cx, cy, modules, is_func);
            }
        }
    }

    // Reserve format info areas + dark module
    for i in 0..=8 {
        if i != 6 {
            set_func(size, 8, i, false, modules, is_func);
            set_func(size, i, 8, false, modules, is_func);
        }
    }
    for i in 0..8 {
        set_func(size, size - 1 - i, 8, false, modules, is_func);
    }
    for i in 0..7 {
        set_func(size, 8, size - 1 - i, false, modules, is_func);
    }
    set_func(size, 8, size - 8, true, modules, is_func);

    // Version info for Version >= 7
    if spec.version >= 7 {
        let mut rem = (spec.version as u32) << 12;
        for i in (0..6).rev() {
            if ((rem >> (i + 12)) & 1) != 0 {
                rem ^= 0x1F25 << i;
            }
        }
        let bits = ((spec.version as u32) << 12) | rem;
        for i in 0..18usize {
            let dark = ((bits >> i) & 1) != 0;
            let a = size - 11 + (i % 3);
            let b = i / 3;
            set_func(size, a, b, dark, modules, is_func);
            set_func(size, b, a, dark, modules, is_func);
        }
    }
}

fn place_data_bits(size: usize, codewords: &[u8], modules: &mut [bool], is_func: &[bool]) {
    let mut bit_idx = 0usize;
    let total_bits = codewords.len() * 8;
    let mut right = (size as isize) - 1;
    let mut upward = true;

    while right >= 1 {
        if right == 6 {
            right -= 1;
        }
        for step in 0..size {
            let y = if upward { size - 1 - step } else { step };
            for dx in 0..2isize {
                let x = (right - dx) as usize;
                let idx = y * size + x;
                if !is_func[idx] {
                    let dark = if bit_idx < total_bits {
                        let byte = codewords[bit_idx / 8];
                        let bit = 7 - (bit_idx % 8);
                        ((byte >> bit) & 1) != 0
                    } else {
                        false
                    };
                    modules[idx] = dark;
                    bit_idx += 1;
                }
            }
        }
        upward = !upward;
        right -= 2;
    }
}

fn mask_condition(mask: u8, x: usize, y: usize) -> bool {
    match mask {
        0 => (x + y).is_multiple_of(2),
        1 => y.is_multiple_of(2),
        2 => x.is_multiple_of(3),
        3 => (x + y).is_multiple_of(3),
        4 => ((y / 2) + (x / 3)).is_multiple_of(2),
        5 => ((x * y) % 2) + ((x * y) % 3) == 0,
        6 => (((x * y) % 2) + ((x * y) % 3)).is_multiple_of(2),
        7 => (((x + y) % 2) + ((x * y) % 3)).is_multiple_of(2),
        _ => false,
    }
}

fn apply_mask(size: usize, mask: u8, modules: &mut [bool], is_func: &[bool]) {
    for y in 0..size {
        for x in 0..size {
            let idx = y * size + x;
            if !is_func[idx] && mask_condition(mask, x, y) {
                modules[idx] = !modules[idx];
            }
        }
    }
}

fn format_bits_level_m(mask: u8) -> u16 {
    // EC Level M = 00
    let data = u16::from(mask & 0x07);
    let mut rem = data << 10;
    for i in (0..5).rev() {
        if ((rem >> (i + 10)) & 1) != 0 {
            rem ^= 0x537 << i;
        }
    }
    ((data << 10) | rem) ^ 0x5412
}

fn draw_format_bits(size: usize, mask: u8, modules: &mut [bool]) {
    let bits = format_bits_level_m(mask);
    // Bit 0 is LSB, bit 14 is MSB.
    for i in 0..=5 {
        modules[i * size + 8] = ((bits >> i) & 1) != 0;
    }
    modules[7 * size + 8] = ((bits >> 6) & 1) != 0;
    modules[8 * size + 8] = ((bits >> 7) & 1) != 0;
    modules[8 * size + 7] = ((bits >> 8) & 1) != 0;
    for i in 9..15 {
        modules[8 * size + (14 - i)] = ((bits >> i) & 1) != 0;
    }

    for i in 0..8 {
        modules[8 * size + (size - 1 - i)] = ((bits >> i) & 1) != 0;
    }
    for i in 8..15 {
        modules[(size - 15 + i) * size + 8] = ((bits >> i) & 1) != 0;
    }
    modules[(size - 8) * size + 8] = true;
}

fn compute_penalty(size: usize, modules: &[bool]) -> u32 {
    let mut penalty = 0u32;

    // Rule 1: runs of 5+ same-color modules
    for y in 0..size {
        let mut run_color = modules[y * size];
        let mut run_len = 1u32;
        for x in 1..size {
            let c = modules[y * size + x];
            if c == run_color {
                run_len += 1;
            } else {
                if run_len >= 5 {
                    penalty += 3 + (run_len - 5);
                }
                run_color = c;
                run_len = 1;
            }
        }
        if run_len >= 5 {
            penalty += 3 + (run_len - 5);
        }
    }
    for x in 0..size {
        let mut run_color = modules[x];
        let mut run_len = 1u32;
        for y in 1..size {
            let c = modules[y * size + x];
            if c == run_color {
                run_len += 1;
            } else {
                if run_len >= 5 {
                    penalty += 3 + (run_len - 5);
                }
                run_color = c;
                run_len = 1;
            }
        }
        if run_len >= 5 {
            penalty += 3 + (run_len - 5);
        }
    }

    // Rule 2: 2x2 blocks
    for y in 0..size - 1 {
        for x in 0..size - 1 {
            let c = modules[y * size + x];
            if c == modules[y * size + x + 1]
                && c == modules[(y + 1) * size + x]
                && c == modules[(y + 1) * size + x + 1]
            {
                penalty += 3;
            }
        }
    }

    // Rule 3: finder-like patterns 10111010000 or 00001011101
    let p1 = [
        true, false, true, true, true, false, true, false, false, false, false,
    ];
    let p2 = [
        false, false, false, false, true, false, true, true, true, false, true,
    ];
    for y in 0..size {
        for x in 0..=size.saturating_sub(11) {
            let mut m1 = true;
            let mut m2 = true;
            for k in 0..11 {
                let v = modules[y * size + x + k];
                if v != p1[k] {
                    m1 = false;
                }
                if v != p2[k] {
                    m2 = false;
                }
            }
            if m1 || m2 {
                penalty += 40;
            }
        }
    }
    for x in 0..size {
        for y in 0..=size.saturating_sub(11) {
            let mut m1 = true;
            let mut m2 = true;
            for k in 0..11 {
                let v = modules[(y + k) * size + x];
                if v != p1[k] {
                    m1 = false;
                }
                if v != p2[k] {
                    m2 = false;
                }
            }
            if m1 || m2 {
                penalty += 40;
            }
        }
    }

    // Rule 4: balance of dark modules
    let dark = modules.iter().filter(|&&b| b).count();
    let total = modules.len();
    let percent = (dark * 100) / total;
    let diff = percent.abs_diff(50) / 5;
    penalty += (diff as u32) * 10;

    penalty
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_tailscale_url_to_valid_qr() {
        let qr = QrCode::encode(b"https://box.example.ts.net:8771/").unwrap();
        assert_eq!(qr.size, 29); // Version 3 (32 bytes fits in V3-M = 44 cw)
        // Top-left finder center must be dark
        assert!(qr.get(3, 3));
        // Dark module at (8, size - 8)
        assert!(qr.get(8, qr.size - 8));
        let svg = qr.render_svg(4);
        assert!(svg.starts_with("<svg"));
    }

    #[test]
    fn encodes_version_7_qr_with_version_bits() {
        let payload = "https://box.example.ts.net:8771/beam/0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let qr = QrCode::encode(payload.as_bytes()).unwrap();
        assert_eq!(qr.size, 45); // Version 7
        assert!(qr.get(8, qr.size - 8));
    }

    #[test]
    fn format_bits_match_iso_table_for_level_m_mask_0() {
        // ISO/IEC 18004 Annex C: Level M (00), Mask 000 -> 101010000010010 = 0x5412
        assert_eq!(format_bits_level_m(0), 0x5412);
        // Level M (00), Mask 001 -> 101000100100101 = 0x5125
        assert_eq!(format_bits_level_m(1), 0x5125);
    }
}
