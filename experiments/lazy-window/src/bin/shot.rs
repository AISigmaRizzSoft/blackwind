// SPDX-License-Identifier: MIT
//! Writes the lazily drawn window, at two sizes, as PPM images.
use std::io::Write;
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let app = std::env::current_exe()?.with_file_name("app");
    let mut w = lazy_window::compositor::Window::open(&app, "lazy", (760, 560))?;
    for (name, size) in [("a", (760, 560)), ("b", (1000, 700))] {
        w.resize(size.0, size.1)?;
        let mut f = std::fs::File::create(format!("target/{name}.ppm"))?;
        write!(f, "P6 {} {} 255\n", size.0, size.1)?;
        f.write_all(&w.screen.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]).collect::<Vec<_>>())?;
    }
    Ok(())
}
