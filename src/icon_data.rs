pub fn pixels_and_mask() -> ([u8; 32 * 32 * 4], [u8; 32 * 4]) {
    let mut pixels = [0u8; 32 * 32 * 4];
    let mut mask = [0xffu8; 32 * 4];
    for y in 0..32 {
        for x in 0..32 {
            let mut covered = 0;
            for sy in 0..4 {
                for sx in 0..4 {
                    let px = x as f32 + (sx as f32 + 0.5) / 4.0;
                    let py = y as f32 + (sy as f32 + 0.5) / 4.0;
                    let distance = ((px - 16.0).powi(2) + (py - 18.0).powi(2)).sqrt();
                    let ring = (9.0..11.5).contains(&distance);
                    let crown = (11.0..21.0).contains(&px) && (2.0..4.5).contains(&py);
                    let stem = (14.5..17.5).contains(&px) && (4.0..7.0).contains(&py);
                    let hands = ((14.8..17.2).contains(&px) && (11.0..19.0).contains(&py))
                        || ((16.0..22.0).contains(&px) && (16.8..19.2).contains(&py));
                    if ring || crown || stem || hands {
                        covered += 1;
                    }
                }
            }
            let alpha = (covered * 255 / 16) as u8;
            let i = ((31 - y) * 32 + x) * 4;
            pixels[i] = alpha;
            pixels[i + 1] = (u32::from(alpha) * 124 / 255) as u8;
            pixels[i + 2] = (u32::from(alpha) * 167 / 255) as u8;
            pixels[i + 3] = alpha;
            if alpha > 0 {
                mask[(31 - y) * 4 + x / 8] &= !(0x80 >> (x % 8));
            }
        }
    }
    (pixels, mask)
}
