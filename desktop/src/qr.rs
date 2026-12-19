/// Pure-Rust, zero-dependency ISO/IEC 18004 QR Code encoder (Version 5-L, 37x37 modules).
/// Capacity: up to 106 bytes in Byte mode (fits `phonelink://pair?ip=...&pin=...&id=...&fp=...`).
pub const QR_SIZE: usize = 37;

pub struct QrMatrix {
    pub size: usize,
    pub modules: Vec<bool>,
}

impl QrMatrix {
    pub fn get(&self, r: usize, c: usize) -> bool {
        self.modules[r * self.size + c]
    }
}

fn gf_mul(mut a: u8, mut b: u8) -> u8 {
    let mut res = 0u8;
    for _ in 0..8 {
        if (b & 1) != 0 {
            res ^= a;
        }
        let hi = (a & 0x80) != 0;
        a <<= 1;
        if hi {
            a ^= 0x1D; // x^8 + x^4 + x^3 + x^2 + 1
        }
        b >>= 1;
    }
    res
}

fn rs_ec_bytes(data: &[u8], ec_len: usize) -> Vec<u8> {
    let mut gen = vec![0u8; ec_len + 1];
    gen[0] = 1;
    let mut alpha_i = 1u8;
    for i in 0..ec_len {
        for j in (1..=i + 1).rev() {
            gen[j] ^= gf_mul(gen[j - 1], alpha_i);
        }
        alpha_i = gf_mul(alpha_i, 2);
    }
    let mut rem = vec![0u8; ec_len];
    for &b in data {
        let factor = b ^ rem[0];
        for i in 0..ec_len - 1 {
            rem[i] = rem[i + 1] ^ gf_mul(gen[i + 1], factor);
        }
        rem[ec_len - 1] = gf_mul(gen[ec_len], factor);
    }
    rem
}

pub fn encode_qr_v5_l(payload: &[u8]) -> Option<QrMatrix> {
    const DATA_CW: usize = 108;
    const EC_CW: usize = 26;
    if payload.len() > 106 {
        return None;
    }

    // 1. Encode Byte-mode bitstream: 0100 | len(8) | bytes | 0000 | pad
    let mut bits: Vec<bool> = Vec::with_capacity(DATA_CW * 8);
    let push_bits = |bits: &mut Vec<bool>, val: u32, count: usize| {
        for i in (0..count).rev() {
            bits.push(((val >> i) & 1) != 0);
        }
    };
    push_bits(&mut bits, 0b0100, 4);
    push_bits(&mut bits, payload.len() as u32, 8);
    for &b in payload {
        push_bits(&mut bits, b as u32, 8);
    }
    let rem_bits = (DATA_CW * 8).saturating_sub(bits.len()).min(4);
    push_bits(&mut bits, 0, rem_bits);
    while bits.len() % 8 != 0 {
        bits.push(false);
    }
    let mut codewords = Vec::with_capacity(DATA_CW + EC_CW);
    for chunk in bits.chunks_exact(8) {
        let mut byte = 0u8;
        for &bit in chunk {
            byte = (byte << 1) | if bit { 1 } else { 0 };
        }
        codewords.push(byte);
    }
    let mut pad_idx = 0usize;
    while codewords.len() < DATA_CW {
        codewords.push(if pad_idx % 2 == 0 { 0xEC } else { 0x11 });
        pad_idx += 1;
    }
    let ec = rs_ec_bytes(&codewords, EC_CW);
    codewords.extend_from_slice(&ec);

    // 2. Place function patterns on 37x37 grid (Version 5)
    let n = QR_SIZE;
    let mut modules = vec![false; n * n];
    let mut is_func = vec![false; n * n];

    let set_fn = |modules: &mut [bool], is_func: &mut [bool], r: isize, c: isize, dark: bool| {
        if r >= 0 && c >= 0 && (r as usize) < n && (c as usize) < n {
            let idx = (r as usize) * n + (c as usize);
            modules[idx] = dark;
            is_func[idx] = true;
        }
    };

    // Three 7x7 finder patterns + 1-module white separator
    for (fr, fc) in [(0isize, 0isize), (0, (n - 7) as isize), ((n - 7) as isize, 0)] {
        for dr in -1..=7 {
            for dc in -1..=7 {
                let dark = dr >= 0 && dr <= 6 && dc >= 0 && dc <= 6
                    && (dr == 0 || dr == 6 || dc == 0 || dc == 6 || (dr >= 2 && dr <= 4 && dc >= 2 && dc <= 4));
                set_fn(&mut modules, &mut is_func, fr + dr, fc + dc, dark);
            }
        }
    }

    // Timing patterns (row 6 and col 6)
    for i in 8..(n - 8) {
        let dark = (i % 2) == 0;
        set_fn(&mut modules, &mut is_func, 6, i as isize, dark);
        set_fn(&mut modules, &mut is_func, i as isize, 6, dark);
    }

    // Alignment pattern for Version 5 at center (30, 30)
    for dr in -2..=2isize {
        for dc in -2..=2isize {
            let dark = dr.abs().max(dc.abs()) != 1;
            set_fn(&mut modules, &mut is_func, 30 + dr, 30 + dc, dark);
        }
    }

    // Dark module at (4*version + 9, 8) = (29, 8)
    set_fn(&mut modules, &mut is_func, 29, 8, true);

    // Reserve format info areas
    for i in 0..9 {
        if !is_func[8 * n + i] { is_func[8 * n + i] = true; }
        if !is_func[i * n + 8] { is_func[i * n + 8] = true; }
    }
    for i in (n - 8)..n {
        if !is_func[8 * n + i] { is_func[8 * n + i] = true; }
    }
    for i in (n - 7)..n {
        if !is_func[i * n + 8] { is_func[i * n + 8] = true; }
    }

    // 3. Place data + EC bits in standard 2-column zigzag and apply Mask 0 ((r + c) % 2 == 0)
    let mut bit_idx = 0usize;
    let total_bits = codewords.len() * 8;
    let mut col = (n as isize) - 1;
    let mut upward = true;
    while col > 0 {
        if col == 6 { col -= 1; }
        for step in 0..n {
            let r = if upward { n - 1 - step } else { step };
            for dc in 0..2 {
                let c = (col - dc) as usize;
                let idx = r * n + c;
                if !is_func[idx] {
                    let mut dark = false;
                    if bit_idx < total_bits {
                        let cw = codewords[bit_idx / 8];
                        dark = ((cw >> (7 - (bit_idx % 8))) & 1) != 0;
                        bit_idx += 1;
                    }
                    if (r + c) % 2 == 0 {
                        dark = !dark;
                    }
                    modules[idx] = dark;
                }
            }
        }
        col -= 2;
        upward = !upward;
    }

    // 4. Write format info for ECC Level L (01) + Mask 0 (000) => 0x77C4 (MSB = bit 14)
    let fmt: u16 = 0x77C4;
    let fmt_bit = |i: usize| -> bool { ((fmt >> (14 - i)) & 1) != 0 };
    let tl_row8 = [0, 1, 2, 3, 4, 5, 7, 8];
    for (i, &c) in tl_row8.iter().enumerate() {
        modules[8 * n + c] = fmt_bit(i);
    }
    let tl_col8 = [7, 5, 4, 3, 2, 1, 0];
    for (i, &r) in tl_col8.iter().enumerate() {
        modules[r * n + 8] = fmt_bit(8 + i);
    }
    for i in 0..7 {
        modules[(n - 1 - i) * n + 8] = fmt_bit(i);
    }
    for i in 0..8 {
        modules[8 * n + (n - 8 + i)] = fmt_bit(7 + i);
    }

    Some(QrMatrix { size: n, modules })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_qr_v5_l_encodes() {
        let uri = b"phonelink://pair?ip=192.168.100.255&pin=482913&id=0123456789abcdef&fp=0123456789abcdef0123456789abcdef";
        let qr = encode_qr_v5_l(uri).expect("qr v5 encode failed");
        assert_eq!(qr.size, 37);
        assert!(qr.get(0, 0));
        assert!(qr.get(0, 6));
        assert!(qr.get(6, 0));
        assert!(qr.get(3, 3));
        assert!(!qr.get(7, 0));
        assert!(!qr.get(0, 7));
        assert!(qr.get(29, 8));
        assert!(qr.get(30, 30)); // alignment center
    }
}
