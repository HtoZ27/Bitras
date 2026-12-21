# Shared WGSL fragments

Byte-identical WGSL helper functions shared by the Vulkan and WebGPU
backends (`backends/vulkan/src/shaders.rs`,
`backends/webgpu/src/shaders.rs`).

Each `fragments/<name>.wgsl` file holds exactly one function whose
text was identical in every backend shader that used it. Backends
`include_str!` them inside their own `concat!`-built shader sources;
pipelines, bindings, layouts and entry points stay backend-owned.
No crate dependency is involved -- this directory is plain text
shared at compile time, so neither backend depends on the other.

A function belongs here only while its text stays identical across
all uses. If a backend needs a variant, inline the variant in that
backend's shader instead of forking the fragment.
