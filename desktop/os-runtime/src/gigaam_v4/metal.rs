//! The packaged GigaAM GGUF executes on Metal without a Core ML prediction.
use super::Device;
use crate::recognition::{Cancellation, Failure};
use std::{
    ffi::{c_char, c_void, CStr, CString},
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    ptr::NonNull,
};

extern "C" {
    fn govorun_metal_open(library: *const c_char, model: *const c_char) -> *mut c_void;
    fn govorun_metal_close(session: *mut c_void);
    fn govorun_metal_decode(
        session: *mut c_void,
        samples: *const f32,
        length: i32,
        abort: extern "C" fn(*mut c_void) -> bool,
        data: *mut c_void,
    ) -> *const c_char;
}

fn assets(runtime: &Path) -> Option<(PathBuf, PathBuf)> {
    let frameworks = runtime.parent()?;
    let library = frameworks.join("TranscribeMetal/libtranscribe.dylib");
    let model = frameworks.parent()?.join("Resources/GigaAM-Metal/gigaam-v4-e2e-rnnt-Q8_0.gguf");
    (library.is_file() && model.is_file()).then_some((library, model))
}

pub(super) fn device(runtime: &Path) -> Option<Device> {
    assets(runtime)?;
    Some(Device {
        id: "gpu-2".into(),
        name: "Apple GPU · Metal".into(),
        backend: "metal".into(),
    })
}

pub(super) struct Session(NonNull<c_void>);

// The recognizer owns the session behind its mutex. No native calls overlap.
unsafe impl Send for Session {}

impl Session {
    pub(super) fn open(runtime: &Path) -> Result<Self, &'static str> {
        let (library, model) = assets(runtime).ok_or("recognition_devices_unavailable")?;
        let path = |value: PathBuf| {
            CString::new(value.as_os_str().as_bytes()).map_err(|_| "recognition_model_path_invalid")
        };
        let library = path(library)?;
        let model = path(model)?;
        NonNull::new(unsafe { govorun_metal_open(library.as_ptr(), model.as_ptr()) })
            .map(Self)
            .ok_or("recognition_engine_backend_failed")
    }

    pub(super) fn decode(&mut self, samples: &[f32], cancel: &Cancellation) -> Result<String, Failure> {
        extern "C" fn cancelled(data: *mut c_void) -> bool {
            // The bridge clears the synchronous callback before returning.
            unsafe { &*data.cast::<Cancellation>() }.is_cancelled()
        }
        let count = i32::try_from(samples.len()).map_err(|_| Failure::Decode)?;
        let text = unsafe {
            govorun_metal_decode(
                self.0.as_ptr(),
                samples.as_ptr(),
                count,
                cancelled,
                std::ptr::from_ref(cancel).cast_mut().cast(),
            )
        };
        if cancel.is_cancelled() {
            return Err(Failure::Cancelled);
        }
        if text.is_null() {
            return Err(Failure::Backend);
        }
        Ok(unsafe { CStr::from_ptr(text) }.to_string_lossy().trim().to_owned())
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        unsafe { govorun_metal_close(self.0.as_ptr()) };
    }
}
