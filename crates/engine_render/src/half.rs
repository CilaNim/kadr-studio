//! IEEE-754 binary16 (half-float) conversion utilities for GPU `Rgba16Float` textures.

/// Convert a 32-bit float to an IEEE-754 binary16 bit pattern using round-to-nearest-even.
#[inline]
pub fn f32_to_f16(value: f32) -> u16 {
    let bits = value.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xff) as i32;
    let mant = bits & 0x007f_ffff;

    if exp == 0xff {
        // Inf or NaN
        if mant != 0 {
            return sign | 0x7e00;
        }
        return sign | 0x7c00;
    }

    let unbiased = exp - 127;
    if unbiased > 15 {
        // Overflow -> Inf
        return sign | 0x7c00;
    }
    if unbiased >= -14 {
        // Normal half
        let half_exp = ((unbiased + 15) as u16) << 10;
        let half_mant = (mant >> 13) as u16;
        let round_bit = mant & 0x0000_1000;
        let sticky = mant & 0x0000_0fff;
        let mut out = sign | half_exp | half_mant;
        if round_bit != 0 && (sticky != 0 || (half_mant & 1) != 0) {
            out = out.wrapping_add(1);
        }
        return out;
    }
    if unbiased >= -24 {
        // Subnormal half
        let shift = (-14 - unbiased) as u32;
        let full_mant = mant | 0x0080_0000;
        let half_mant = (full_mant >> (shift + 13)) as u16;
        let rem_mask = (1u32 << (shift + 13)) - 1;
        let half_mask = 1u32 << (shift + 12);
        let rem = full_mant & rem_mask;
        let mut out = sign | half_mant;
        if rem > half_mask || (rem == half_mask && (half_mant & 1) != 0) {
            out = out.wrapping_add(1);
        }
        return out;
    }

    // Underflow -> signed zero
    sign
}

/// Convert an IEEE-754 binary16 bit pattern back to `f32`.
#[inline]
pub fn f16_to_f32(bits: u16) -> f32 {
    let sign = ((bits & 0x8000) as u32) << 16;
    let exp = ((bits >> 10) & 0x1f) as i32;
    let mant = (bits & 0x03ff) as u32;

    if exp == 0 {
        if mant == 0 {
            return f32::from_bits(sign);
        }
        // Subnormal -> normalize
        let mut m = mant;
        let mut e = -14i32;
        while (m & 0x0400) == 0 {
            m <<= 1;
            e -= 1;
        }
        m &= 0x03ff;
        let f_exp = ((e + 127) as u32) << 23;
        return f32::from_bits(sign | f_exp | (m << 13));
    }
    if exp == 31 {
        let f_mant = if mant != 0 { 0x0040_0000 } else { 0 };
        return f32::from_bits(sign | 0x7f80_0000 | f_mant);
    }

    let f_exp = ((exp - 15 + 127) as u32) << 23;
    f32::from_bits(sign | f_exp | (mant << 13))
}

/// Pack a slice of `[f32; 4]` texels into little-endian RGBA16F bytes (8 bytes per texel).
pub fn pack_rgba16f(texels: &[[f32; 4]]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(texels.len() * 8);
    for px in texels {
        for &c in px {
            bytes.extend_from_slice(&f32_to_f16(c).to_le_bytes());
        }
    }
    bytes
}
