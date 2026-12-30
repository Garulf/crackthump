use std::fs::File;
use std::io::Write;
use std::path::Path;

use crackthump::mixer::OUTPUT_RATE;

pub fn write(path: &Path, frames: &[[f32; 2]]) -> std::io::Result<()> {
    let bytes = (frames.len() * 4) as u32;
    let mut file = File::create(path)?;
    file.write_all(b"RIFF")?;
    file.write_all(&(36 + bytes).to_le_bytes())?;
    file.write_all(b"WAVEfmt ")?;
    file.write_all(&16u32.to_le_bytes())?;
    file.write_all(&[1, 0, 2, 0])?;
    file.write_all(&OUTPUT_RATE.to_le_bytes())?;
    file.write_all(&(OUTPUT_RATE * 4).to_le_bytes())?;
    file.write_all(&[4, 0, 16, 0])?;
    file.write_all(b"data")?;
    file.write_all(&bytes.to_le_bytes())?;
    let samples: Vec<u8> = frames
        .iter()
        .flatten()
        .flat_map(|x| ((x * 32_767.0) as i16).to_le_bytes())
        .collect();
    file.write_all(&samples)
}
