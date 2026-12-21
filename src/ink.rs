use std::{mem::size_of, time::Instant};

use windows_sys::Win32::{Foundation::RECT, Graphics::Gdi::*};

const WIDTH: usize = 128;
const HEIGHT: usize = 136;

pub struct Ink {
    pixels: Vec<[u32; WIDTH]>,
    started: Instant,
}

impl Ink {
    pub fn new() -> Self {
        let mut ink = Self {
            pixels: vec![[0; WIDTH]; HEIGHT],
            started: Instant::now(),
        };
        ink.advance();
        ink
    }

    pub fn advance(&mut self) {
        let time = self.started.elapsed().as_secs_f32() * 0.24;
        for (row, pixels) in self.pixels.iter_mut().enumerate() {
            let y = row as f32 / (HEIGHT - 1) as f32;
            for (column, pixel) in pixels.iter_mut().enumerate() {
                let x = column as f32 / (WIDTH - 1) as f32;
                // Distort the bands in both directions so they fold like flowing ink.
                let flow_x = x + 0.19 * (y * 6.0 - time).sin();
                let flow_y = y + 0.16 * (x * 5.0 + y * 2.0 + time).sin();
                let current = 0.68 * (flow_x * 7.0 - flow_y * 6.0 + time).sin()
                    + 0.35 * (flow_y * 10.0 + flow_x * 3.0 - time * 0.8).cos();
                let plume = (current * 0.5 + 0.5).clamp(0.0, 1.0);
                let filament = (current * 15.0 + y * 2.0).sin().max(0.0);
                let shade = (5.0 + 23.0 * plume.powi(3) + 5.0 * plume * filament.powi(4)) as u32;
                *pixel = shade * 0x010101;
            }
        }
    }

    pub fn draw(&self, dc: HDC, bounds: RECT) -> bool {
        let bitmap = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: WIDTH as i32,
                biHeight: -(HEIGHT as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            SetStretchBltMode(dc, HALFTONE);
            SetBrushOrgEx(dc, 0, 0, std::ptr::null_mut());
            StretchDIBits(
                dc,
                0,
                0,
                bounds.right,
                bounds.bottom,
                0,
                0,
                WIDTH as i32,
                HEIGHT as i32,
                self.pixels.as_ptr().cast(),
                &bitmap,
                DIB_RGB_COLORS,
                SRCCOPY,
            ) > 0
        }
    }
}
