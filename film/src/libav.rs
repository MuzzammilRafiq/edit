//! Optional in-process libavformat/libavcodec/libswscale decoder and SIMD color converter.
//! Falls back gracefully to FFmpeg CLI and scalar Rust conversion when built without libav.
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(i32)]
pub enum PixFmt {
    Bgra = 0,
    Nv12 = 1,
    Yuv420p = 2,
}

#[cfg(has_libav)]
mod ffi {
    use std::ffi::c_char;

    #[repr(C)]
    pub struct EditDecoder {
        _private: [u8; 0],
    }

    #[repr(C)]
    pub struct EditConv {
        _private: [u8; 0],
    }

    unsafe extern "C" {
        pub fn edit_dec_open(
            path: *const c_char,
            rate_n: i32,
            rate_d: i32,
            out_w: i32,
            out_h: i32,
            out_fmt: i32,
            fast_scale: i32,
            threads: i32,
        ) -> *mut EditDecoder;
        pub fn edit_dec_close(d: *mut EditDecoder);
        pub fn edit_dec_read(
            d: *mut EditDecoder,
            target_idx: i64,
            out_buf: *mut u8,
            out_stride: i32,
        ) -> i32;

        pub fn edit_conv_create(w: i32, h: i32, dst_fmt: i32) -> *mut EditConv;
        pub fn edit_conv_free(c: *mut EditConv);
        pub fn edit_conv_bgra(
            c: *mut EditConv,
            bgra: *const u8,
            bgra_stride: i32,
            dst: *mut u8,
        ) -> i32;
    }
}

pub struct Decoder {
    #[cfg(has_libav)]
    raw: *mut ffi::EditDecoder,
    pub width: i32,
    pub height: i32,
    pub fmt: PixFmt,
}

// Each Decoder owns an independent AVFormatContext/AVCodecContext/SwsContext.
unsafe impl Send for Decoder {}

impl Decoder {
    #[cfg(has_libav)]
    pub fn open(
        path: &Path,
        rate: [u32; 2],
        size: [u32; 2],
        fmt: PixFmt,
        fast_scale: bool,
        threads: i32,
    ) -> Option<Self> {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        let c_path = CString::new(path.as_os_str().as_bytes()).ok()?;
        let raw = unsafe {
            ffi::edit_dec_open(
                c_path.as_ptr(),
                rate[0] as i32,
                rate[1] as i32,
                size[0] as i32,
                size[1] as i32,
                fmt as i32,
                i32::from(fast_scale),
                threads,
            )
        };
        if raw.is_null() {
            return None;
        }
        Some(Self {
            raw,
            width: size[0] as i32,
            height: size[1] as i32,
            fmt,
        })
    }

    #[cfg(not(has_libav))]
    pub fn open(
        _path: &Path,
        _rate: [u32; 2],
        _size: [u32; 2],
        _fmt: PixFmt,
        _fast_scale: bool,
        _threads: i32,
    ) -> Option<Self> {
        None
    }

    #[cfg(has_libav)]
    pub fn read_into(&mut self, index: u64, out: &mut [u8], stride: i32) -> bool {
        let needed = match self.fmt {
            PixFmt::Bgra => (stride as usize) * (self.height as usize),
            PixFmt::Nv12 | PixFmt::Yuv420p => (self.width as usize) * (self.height as usize) * 3 / 2,
        };
        if out.len() < needed {
            return false;
        }
        unsafe { ffi::edit_dec_read(self.raw, index as i64, out.as_mut_ptr(), stride) == 0 }
    }

    #[cfg(not(has_libav))]
    pub fn read_into(&mut self, _index: u64, _out: &mut [u8], _stride: i32) -> bool {
        false
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        #[cfg(has_libav)]
        unsafe {
            ffi::edit_dec_close(self.raw);
        }
    }
}

pub struct ColorConv {
    #[cfg(has_libav)]
    raw: *mut ffi::EditConv,
    pub width: i32,
    pub height: i32,
    pub fmt: PixFmt,
}

unsafe impl Send for ColorConv {}

impl ColorConv {
    pub fn new(width: i32, height: i32, fmt: PixFmt) -> Option<Self> {
        if width <= 0 || height <= 0 || width % 2 != 0 || height % 2 != 0 {
            return None;
        }
        #[cfg(has_libav)]
        {
            let raw = unsafe { ffi::edit_conv_create(width, height, fmt as i32) };
            if raw.is_null() {
                return None;
            }
            Some(Self {
                raw,
                width,
                height,
                fmt,
            })
        }
        #[cfg(not(has_libav))]
        {
            Some(Self { width, height, fmt })
        }
    }

    pub fn convert(&mut self, bgra: &[u8], stride: i32, dst: &mut [u8]) -> bool {
        let needed = (self.width as usize) * (self.height as usize) * 3 / 2;
        if dst.len() < needed || bgra.len() < (stride as usize) * (self.height as usize) {
            return false;
        }
        #[cfg(has_libav)]
        {
            unsafe { ffi::edit_conv_bgra(self.raw, bgra.as_ptr(), stride, dst.as_mut_ptr()) == 0 }
        }
        #[cfg(not(has_libav))]
        {
            bgra_to_yuv_scalar(
                bgra,
                stride as usize,
                self.width as usize,
                self.height as usize,
                self.fmt,
                dst,
            );
            true
        }
    }
}

impl Drop for ColorConv {
    fn drop(&mut self) {
        #[cfg(has_libav)]
        unsafe {
            ffi::edit_conv_free(self.raw);
        }
    }
}

#[cfg(not(has_libav))]
fn bgra_to_yuv_scalar(
    bgra: &[u8],
    stride: usize,
    w: usize,
    h: usize,
    fmt: PixFmt,
    dst: &mut [u8],
) {
    let y_len = w * h;
    let (y_plane, uv_plane) = dst.split_at_mut(y_len);
    // BT.601 limited range integer coefficients
    for row in 0..h {
        let src = &bgra[row * stride..row * stride + w * 4];
        let y_row = &mut y_plane[row * w..(row + 1) * w];
        for x in 0..w {
            let b = src[x * 4] as i32;
            let g = src[x * 4 + 1] as i32;
            let r = src[x * 4 + 2] as i32;
            y_row[x] = (((66 * r + 129 * g + 25 * b + 128) >> 8) + 16).clamp(16, 235) as u8;
        }
    }
    let uv_w = w / 2;
    let uv_h = h / 2;
    match fmt {
        PixFmt::Nv12 => {
            for row in 0..uv_h {
                let s0 = &bgra[(row * 2) * stride..];
                let s1 = &bgra[(row * 2 + 1) * stride..];
                let uv = &mut uv_plane[row * w..(row + 1) * w];
                for x in 0..uv_w {
                    let i0 = x * 8;
                    let i1 = i0 + 4;
                    let b = (s0[i0] as i32 + s0[i1] as i32 + s1[i0] as i32 + s1[i1] as i32 + 2) >> 2;
                    let g = (s0[i0 + 1] as i32 + s0[i1 + 1] as i32 + s1[i0 + 1] as i32 + s1[i1 + 1] as i32 + 2) >> 2;
                    let r = (s0[i0 + 2] as i32 + s0[i1 + 2] as i32 + s1[i0 + 2] as i32 + s1[i1 + 2] as i32 + 2) >> 2;
                    uv[x * 2] = (((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128).clamp(16, 240) as u8;
                    uv[x * 2 + 1] = (((112 * r - 94 * g - 18 * b + 128) >> 8) + 128).clamp(16, 240) as u8;
                }
            }
        }
        PixFmt::Yuv420p => {
            let (u_plane, v_plane) = uv_plane.split_at_mut(uv_w * uv_h);
            for row in 0..uv_h {
                let s0 = &bgra[(row * 2) * stride..];
                let s1 = &bgra[(row * 2 + 1) * stride..];
                let u_row = &mut u_plane[row * uv_w..(row + 1) * uv_w];
                let v_row = &mut v_plane[row * uv_w..(row + 1) * uv_w];
                for x in 0..uv_w {
                    let i0 = x * 8;
                    let i1 = i0 + 4;
                    let b = (s0[i0] as i32 + s0[i1] as i32 + s1[i0] as i32 + s1[i1] as i32 + 2) >> 2;
                    let g = (s0[i0 + 1] as i32 + s0[i1 + 1] as i32 + s1[i0 + 1] as i32 + s1[i1 + 1] as i32 + 2) >> 2;
                    let r = (s0[i0 + 2] as i32 + s0[i1 + 2] as i32 + s1[i0 + 2] as i32 + s1[i1 + 2] as i32 + 2) >> 2;
                    u_row[x] = (((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128).clamp(16, 240) as u8;
                    v_row[x] = (((112 * r - 94 * g - 18 * b + 128) >> 8) + 128).clamp(16, 240) as u8;
                }
            }
        }
        PixFmt::Bgra => {}
    }
}
