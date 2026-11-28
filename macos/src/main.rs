#![cfg_attr(all(test, not(target_os = "macos")), allow(dead_code))]

#[cfg(any(target_os = "macos", test))]
mod capture;
#[cfg(any(target_os = "macos", test))]
mod config;
#[cfg(any(target_os = "macos", test))]
mod solver;

#[cfg(target_os = "macos")]
mod native {
    use std::ffi::{c_char, CString};
    use std::slice;

    use image::RgbImage;

    extern "C" {
        pub fn qs_run_app();
    }

    // The native capture buffer remains valid for this whole synchronous call.
    // The caller takes ownership of the returned string and releases it below.
    #[no_mangle]
    unsafe extern "C" fn qs_solve(
        pixels: *const u8,
        length: usize,
        width: u32,
        height: u32,
        success: &mut bool,
    ) -> *mut c_char {
        let result = std::panic::catch_unwind(|| {
            let rgb = slice::from_raw_parts(pixels, length)
                .chunks_exact(4)
                .flat_map(|pixel| [pixel[0], pixel[1], pixel[2]])
                .collect();
            let image = RgbImage::from_raw(width, height, rgb).ok_or("Capture failed")?;
            let uri = crate::capture::prepare_data_uri(&image).map_err(|_| "Capture failed")?;
            crate::solver::solve_screenshot(&uri)
                .map_err(|reason| match reason.as_str() {
                    "Invalid response" => "Invalid response",
                    "Empty response" => "Empty response",
                    _ => "Request failed",
                })
                .and_then(|answer| {
                    // NSString receives a NUL-terminated UTF-8 string.
                    CString::new(answer).map_err(|_| "Invalid response")
                })
        })
        .unwrap_or(Err("Request failed"));

        *success = result.is_ok();
        result
            .unwrap_or_else(|message| CString::new(message).unwrap())
            .into_raw()
    }

    #[no_mangle]
    unsafe extern "C" fn qs_free_result(result: *mut c_char) {
        drop(CString::from_raw(result));
    }
}

#[cfg(target_os = "macos")]
fn main() {
    unsafe { native::qs_run_app() };
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("This app requires macOS 14 or later.");
}
