//! `BitrasCompositor` construction (explicit-backend entry
//! point), split from `compositor.rs` (WP-19 pure move).

use super::*;

impl BitrasCompositor {
    /// Bitras-specific constructor with an explicit backend request (used by
    /// the presentation harness examples). The iced trait entry point is
    /// [`CompositorTrait::new`], which resolves the backend from
    /// `BITRAS_BACKEND`.
    pub async fn with_backend(
        settings: backend::Settings,
        display: impl compositor::Display + Clone,
        compatible_window: impl compositor::Window + Clone,
        _shell: Shell,
        backend: Option<&str>,
    ) -> Result<Self, Error> {
        // `settings`/`compatible_window` only feed the EGL window-surface
        // host; the software path keeps its zero-system-dependency build.
        #[cfg(not(feature = "opengl"))]
        let _ = (&settings, &compatible_window);
        // D-03: the softbuffer context backs the copy present
        // path, which is also the EGL fallback -- so it is still
        // created up front for every backend. The change is that
        // its failure no longer unconditionally aborts backend
        // creation: an OpenGL backend can present via EGL alone
        // (copy then reports `Lost`), while software/Vulkan/
        // WebGPU (copy-only present) keep the hard error.
        // G12/G1: explicit "software" stays the zero-system-dependency path.
        // B-001: otherwise auto prefers a compiled GPU backend when a display
        // server exists (OpenGL, else Vulkan), falling back to software with
        // a logged reason. An explicit "opengl"/"vulkan" builds the real
        // backend behind the same Box<dyn BackendSurface>; when that backend
        // is not compiled in, the explicit request fails cleanly instead of
        // pretending to succeed.
        #[cfg(feature = "software")]
        fn software_backend() -> Result<Box<dyn BackendSurface>, Error> {
            Ok(Box::new(SoftwareBackend::new(1, 1).ok_or_else(|| {
                Error::GraphicsAdapterNotFound {
                    backend: "softbuffer",
                    reason: Reason::RequestFailed("Failed to create SoftwareBackend".into()),
                }
            })?))
        }
        #[cfg(not(feature = "software"))]
        fn software_backend() -> Result<Box<dyn BackendSurface>, Error> {
            Err(Error::GraphicsAdapterNotFound {
                backend: "softbuffer",
                reason: Reason::RequestFailed(
                    "Software backend not compiled in — enable the integration's `software` feature or pick a compiled backend via BITRAS_BACKEND".into(),
                ),
            })
        }

        /// CPU fallback for auto-selected GPU backends: prefer the
        /// performance CPU path (`vello-cpu`) whenever compiled in,
        /// then plain software.
        #[allow(dead_code)] // only called from the opengl/vulkan branches
        fn auto_cpu_backend() -> Result<Box<dyn BackendSurface>, Error> {
            #[cfg(feature = "vello-cpu")]
            {
                match VelloCpuBackend::new(1, 1) {
                    Some(b) => return Ok(Box::new(b)),
                    None => {
                        bitras_core::bitras_warn!(
                            "[bitras] auto backend 'vello-cpu' unavailable; falling back to software"
                        );
                    }
                }
            }
            software_backend()
        }

        // B-001: explicit request (parameter or env) wins. `auto`/empty mean
        // auto: on a display server the compositor picks a compiled GPU
        // backend and falls back to the CPU path with a logged reason,
        // instead of silently staying on software unless BITRAS_BACKEND
        // is set.
        let env_request = std::env::var("BITRAS_BACKEND").ok();
        let requested = resolve_backend_request(backend.or(env_request.as_deref()));
        let auto_gpu = requested.is_none();
        let display_present =
            std::env::var_os("DISPLAY").is_some() || std::env::var_os("WAYLAND_DISPLAY").is_some();
        let want = requested.clone().or_else(|| {
            resolve_auto_backend(
                auto_gpu,
                display_present,
                auto_gpu_backend(),
                cfg!(feature = "vello-cpu"),
            )
        });

        // iced 0.15 keeps `HasDisplayHandle` on the `Display`, not the
        // window -- capture the raw connection before `display` is moved into
        // the softbuffer context below.
        #[cfg(any(feature = "opengl", feature = "vulkan", feature = "webgpu"))]
        let raw_display = crate::raw_handles::capture_display(&display);

        let context = match softbuffer::Context::new(Box::new(display) as _) {
            Ok(c) => Some(c),
            Err(e)
                if matches!(
                    want.as_deref(),
                    Some("opengl") | Some("vulkan") | Some("webgpu")
                ) =>
            {
                bitras_core::bitras_warn!(
                    "[bitras] softbuffer context unavailable ({e}); \
                     GPU present continues without the copy path"
                );
                None
            }
            Err(e) => {
                return Err(Error::GraphicsAdapterNotFound {
                    backend: "softbuffer",
                    reason: Reason::RequestFailed(e.to_string()),
                })
            }
        };

        #[cfg(feature = "opengl")]
        let mut gl_host = None;
        #[cfg(feature = "opengl")]
        let window_for_gl: Option<&dyn compositor::Window> = Some(&compatible_window);
        let backend: Box<dyn BackendSurface> = match want.as_deref() {
            #[cfg(feature = "opengl")]
            Some("opengl") => {
                match crate::opengl_context::create_gl_backend(
                    1,
                    1,
                    window_for_gl,
                    raw_display,
                    settings.vsync,
                ) {
                    Ok((b, host)) => {
                        gl_host = Some(Rc::new(host));
                        b
                    }
                    Err(e) => {
                        if auto_gpu {
                            bitras_core::bitras_warn!(
                                "[bitras] auto backend 'opengl' unavailable ({e}); \
                                 falling back to CPU backend"
                            );
                            auto_cpu_backend()?
                        } else {
                            return Err(Error::GraphicsAdapterNotFound {
                                backend: "opengl (egl)",
                                reason: Reason::RequestFailed(e),
                            });
                        }
                    }
                }
            }
            #[cfg(not(feature = "opengl"))]
            Some("opengl") => {
                return Err(Error::GraphicsAdapterNotFound {
                    backend: "opengl",
                    reason: Reason::RequestFailed(
                        "OpenGL integration not compiled in — enable the integration's `opengl` feature".into(),
                    ),
                });
            }
            #[cfg(feature = "vulkan")]
            Some("vulkan") => match crate::vulkan_context::create_vulkan_backend(1, 1) {
                Ok(b) => b,
                Err(e) => {
                    if auto_gpu {
                        bitras_core::bitras_warn!(
                            "[bitras] auto backend 'vulkan' unavailable ({e}); \
                             falling back to CPU backend"
                        );
                        auto_cpu_backend()?
                    } else {
                        return Err(Error::GraphicsAdapterNotFound {
                            backend: "vulkan",
                            reason: Reason::RequestFailed(e),
                        });
                    }
                }
            },
            #[cfg(not(feature = "vulkan"))]
            Some("vulkan") => {
                return Err(Error::GraphicsAdapterNotFound {
                    backend: "vulkan",
                    reason: Reason::RequestFailed(
                        "Vulkan integration not compiled in — enable the integration's `vulkan` feature".into(),
                    ),
                });
            }
            #[cfg(feature = "webgpu")]
            Some("webgpu") => match crate::webgpu_context::create_webgpu_backend(1, 1) {
                Ok(b) => b,
                Err(e) => {
                    if auto_gpu {
                        bitras_core::bitras_warn!(
                            "[bitras] auto backend 'webgpu' unavailable ({e});                              falling back to CPU backend"
                        );
                        auto_cpu_backend()?
                    } else {
                        return Err(Error::GraphicsAdapterNotFound {
                            backend: "webgpu",
                            reason: Reason::RequestFailed(e),
                        });
                    }
                }
            },
            #[cfg(not(feature = "webgpu"))]
            Some("webgpu") => {
                return Err(Error::GraphicsAdapterNotFound {
                    backend: "webgpu",
                    reason: Reason::RequestFailed(
                        "WebGPU integration not compiled in — enable the integration's `webgpu` feature".into(),
                    ),
                });
            }
            #[cfg(feature = "vello-cpu")]
            Some("vello-cpu") => match VelloCpuBackend::new(1, 1) {
                Some(b) => Box::new(b),
                None => {
                    if auto_gpu {
                        bitras_core::bitras_warn!(
                            "[bitras] auto backend 'vello-cpu' unavailable; falling back to software"
                        );
                        software_backend()?
                    } else {
                        return Err(Error::GraphicsAdapterNotFound {
                            backend: "vello-cpu",
                            reason: Reason::RequestFailed(
                                "Failed to create VelloCpuBackend".into(),
                            ),
                        });
                    }
                }
            },
            #[cfg(not(feature = "vello-cpu"))]
            Some("vello-cpu") => {
                return Err(Error::GraphicsAdapterNotFound {
                    backend: "vello-cpu",
                    reason: Reason::RequestFailed(
                        "vello-cpu integration not compiled in — enable the integration's `vello-cpu` feature".into(),
                    ),
                });
            }
            Some("software") => software_backend()?,
            Some(other) => {
                return Err(Error::GraphicsAdapterNotFound {
                    backend: "unknown",
                    reason: Reason::RequestFailed(format!(
                        "unknown backend '{other}' requested via BITRAS_BACKEND;                          known backends: software, vello-cpu, opengl, vulkan, webgpu, auto"
                    )),
                });
            }
            None => {
                if auto_gpu {
                    if display_present {
                        bitras_core::bitras_warn!(
                            "[bitras] no GPU backend compiled in; using software"
                        );
                    } else {
                        bitras_core::bitras_warn!("[bitras] no display server; using software");
                    }
                }
                software_backend()?
            }
        };
        bitras_core::bitras_info!("[bitras] backend: {} (auto: {auto_gpu})", backend.name());
        let pending_exit = std::env::var("BITRAS_SCREENSHOT")
            .is_ok()
            .then(|| {
                std::env::var("BITRAS_FRAMES")
                    .ok()
                    .and_then(|f| f.parse::<u64>().ok())
            })
            .flatten();

        #[cfg(feature = "opengl")]
        {
            Ok(Self {
                context,
                frame_count: 0,
                backend,
                gl_host,
                raw_display,
                #[cfg(any(feature = "vulkan", feature = "webgpu"))]
                wsi_owner: None,
                pending_screenshot: None,
                pending_exit,
                screenshot_written: false,
                layout_meta: LayoutMeta::default(),
                last_commands: None,
                skipped_frames: 0,
                adaptive: AdaptiveFrameStats::new(),
                last_stats: None,
                backend_frame_owner: None,
            })
        }
        #[cfg(not(feature = "opengl"))]
        {
            Ok(Self {
                context,
                frame_count: 0,
                backend,
                #[cfg(any(feature = "opengl", feature = "vulkan", feature = "webgpu"))]
                raw_display,
                #[cfg(any(feature = "vulkan", feature = "webgpu"))]
                wsi_owner: None,
                pending_screenshot: None,
                pending_exit,
                screenshot_written: false,
                layout_meta: LayoutMeta::default(),
                last_commands: None,
                skipped_frames: 0,
                adaptive: AdaptiveFrameStats::new(),
                last_stats: None,
                backend_frame_owner: None,
            })
        }
    }
}
