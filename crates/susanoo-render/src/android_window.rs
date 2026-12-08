//! An `ANativeWindow` as a `wgpu` surface target.
//!
//! Android hands native code a `Surface` only as an `ANativeWindow` pointer
//! (`ANativeWindow_fromSurface`). `raw-window-handle` has a value type for it
//! (`AndroidNdkWindowHandle`) but no `HasWindowHandle` implementation — the
//! pointer is borrowed and the caller owns the reference — so the handle goes to
//! `wgpu` through its documented `unsafe` surface constructor, which is what
//! that constructor is for. The safe wrapper is here, in one module, so the rest
//! of the renderer keeps its `#![deny(unsafe_code)]`.
//!
//! The caller keeps the `ANativeWindow` reference alive for as long as the
//! surface exists: `wgpu` copies the handle into its swapchain and does not own
//! the platform reference.

#![allow(unsafe_code)]

use std::ffi::c_void;
use std::ptr::NonNull;

use raw_window_handle::{
    AndroidDisplayHandle, AndroidNdkWindowHandle, RawDisplayHandle, RawWindowHandle,
};

/// A borrowed `ANativeWindow`, for one surface.
#[derive(Clone, Copy, Debug)]
pub struct AndroidWindow {
    window: NonNull<c_void>,
}

impl AndroidWindow {
    /// The window a `Surface` stands for.
    ///
    /// # Safety
    /// `window` must be a live `ANativeWindow` reference that stays alive until
    /// every surface made from it is dropped.
    pub unsafe fn from_raw(window: NonNull<c_void>) -> Self {
        Self { window }
    }

    /// The `wgpu` target for this window.
    ///
    /// The Android display handle is explicit: the renderer's instance has no
    /// display of its own (`InstanceDescriptor::new_without_display_handle_from_env`),
    /// and `wgpu` refuses a surface whose display handle is missing on both
    /// sides. Android's own handle carries no connection — an `ANativeWindow`
    /// is all the swapchain needs — but it is the value `wgpu`'s contract asks
    /// for.
    pub(crate) fn target(self) -> wgpu::SurfaceTargetUnsafe {
        wgpu::SurfaceTargetUnsafe::RawHandle {
            raw_display_handle: Some(RawDisplayHandle::Android(AndroidDisplayHandle::new())),
            raw_window_handle: RawWindowHandle::AndroidNdk(AndroidNdkWindowHandle::new(
                self.window,
            )),
        }
    }
}
