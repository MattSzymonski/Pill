//! What wgpu 31's own ray tracing pipeline API accepts from this renderer.
//!
//! # Responsibilities
//!
//! - Offer the shadow pass's cooked `.spv` stages to
//!   [`wgpu::Device::create_shader_module`] with
//!   [`wgpu::Features::PASSTHROUGH_SHADERS`] on a device that can trace, and
//!   report what wgpu says about them.
//! - Keep that answer as a test, so a later wgpu release that changes it turns
//!   this test red instead of leaving the answer to a note.
//!
//! # Design
//!
//! `shadow_pass` records its dispatch through raw Vulkan because wgpu 30 could
//! not create a ray tracing pipeline. wgpu 31 can, so the question is whether
//! the pass can move onto that API with its stages unchanged.
//!
//! It cannot, and this test is the evidence: wgpu parses SPIR-V through naga,
//! and naga's SPIR-V frontend has no `RayTracingKHR` capability, so the module
//! is refused before a pipeline is ever described:
//!
//! ```text
//! Shader '...' parsing error: UnsupportedCapability(RayTracingKHR)
//! ```
//!
//! All three stages answer the same way. A safe ray tracing pipeline therefore
//! needs its stages in WGSL, which is the language naga does parse ray tracing
//! from - a rewrite of the pass's shaders, not a port of its plumbing.
//!
//! The test is `#[ignore]`d because it needs a Vulkan adapter with the ray
//! tracing extensions; on a machine without them it prints the reason and
//! skips rather than failing.

// Standard library
use std::borrow::Cow;

// External crates
use wgpu::{
    Features, InstanceDescriptor, InstanceFlags, QueueDescriptor, RequestAdapterOptions,
    ShaderModuleDescriptor, ShaderSource, Trace,
};

// =============================================================================
// Constants
// =============================================================================

/// The cooked ray generation stage, the file the raw pass embeds.
const RAYGEN_STAGE: &[u8] = include_bytes!("../../res/shaders/raytracing/shadow_raygen.spv");
/// The cooked miss stage.
const MISS_STAGE: &[u8] = include_bytes!("../../res/shaders/raytracing/shadow_miss.spv");
/// The cooked closest-hit stage.
const CLOSEST_HIT_STAGE: &[u8] =
    include_bytes!("../../res/shaders/raytracing/shadow_closesthit.spv");

/// The device features the proof needs on top of what the renderer asks for.
const PROOF_FEATURES: Features = Features::EXPERIMENTAL_RAY_QUERY
    .union(Features::EXPERIMENTAL_RAY_TRACING_PIPELINES)
    .union(Features::PASSTHROUGH_SHADERS);

/// The capability naga has no support for, which is what makes a safe pipeline
/// of this renderer's stages impossible today.
const REFUSAL_TOKEN: &str = "RayTracingKHR";

// =============================================================================
// Free Functions
// =============================================================================

/// The `u32` words of a cooked `.spv` file.
fn spirv_words(bytes: &[u8]) -> Vec<u32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|word| u32::from_le_bytes(*word))
        .collect()
}

/// Offers one cooked stage to wgpu, and returns why it was refused.
///
/// The parse error is only readable through the compilation info, so a refusal
/// comes back as its messages rather than as a bare "parsing error".
fn refusal_of(device: &wgpu::Device, label: &str, bytes: &[u8]) -> Option<String> {
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let module = device.create_shader_module(ShaderModuleDescriptor {
        label: Some(label),
        source: ShaderSource::SpirV(Cow::Owned(spirv_words(bytes))),
    });
    pollster::block_on(scope.pop())?;
    let compilation_info = pollster::block_on(module.get_compilation_info());
    let reasons: Vec<String> = compilation_info
        .messages
        .iter()
        .map(|message| message.message.clone())
        .collect();
    Some(reasons.join("; "))
}

// =============================================================================
// The proof
// =============================================================================

/// Offers each of the shadow pass's stages to wgpu 31 and records the refusal.
///
/// Ignored by default: it needs a Vulkan adapter with
/// `VK_KHR_ray_tracing_pipeline` and `VK_KHR_acceleration_structure`. Run it
/// where one exists:
///
/// ```text
/// cargo test -p pill_renderer --features ray_tracing -- --ignored safe_pipeline
/// ```
#[test]
#[ignore = "needs a Vulkan adapter with the ray tracing extensions"]
fn safe_pipeline_refuses_the_cooked_stages() {
    // Step 1: An adapter that can trace. Anything else is a skip that names the
    // reason, not a failure.
    let instance = wgpu::Instance::new(InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        flags: InstanceFlags::from_build_config(),
        backend_options: wgpu::BackendOptions::default(),
        ..InstanceDescriptor::new_without_display_handle()
    });
    let adapter = match pollster::block_on(instance.request_adapter(&RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::default(),
        compatible_surface: None,
        force_fallback_adapter: false,
        apply_limit_buckets: false,
    })) {
        Ok(adapter) => adapter,
        Err(error) => {
            eprintln!("skipped: no Vulkan adapter to trace on: {error}");
            return;
        }
    };
    if !adapter.features().contains(PROOF_FEATURES) {
        let missing = adapter.features().difference(PROOF_FEATURES);
        eprintln!("skipped: no ray tracing pipeline support here ({missing:?} missing)");
        return;
    }

    // Step 2: A device that can trace, with SPIR-V passthrough allowed.
    let (device, _queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("ray tracing proof device"),
        required_features: PROOF_FEATURES,
        required_limits: adapter.limits(),
        memory_hints: wgpu::MemoryHints::default(),
        trace: Trace::default(),
        // SAFETY: the opt-in token wgpu asks for before a caller may use an
        // in-progress API. This test is the only user.
        experimental_features: unsafe { wgpu::ExperimentalFeatures::enabled() },
        default_queue: QueueDescriptor::default(),
    }))
    .expect("the ray tracing device opens");

    // Step 3: Every stage the shadow pass has. Each one is a ray tracing stage,
    // so each one carries the capability naga cannot parse.
    let stages = [
        ("ray generation", RAYGEN_STAGE),
        ("miss", MISS_STAGE),
        ("closest hit", CLOSEST_HIT_STAGE),
    ];
    for (name, bytes) in stages {
        let Some(refusal) = refusal_of(&device, name, bytes) else {
            panic!("wgpu accepted the {name} stage: the pass can move onto the safe API");
        };
        eprintln!("the {name} stage was refused: {refusal}");
        assert!(
            refusal.contains(REFUSAL_TOKEN),
            "the {name} stage was refused for another reason: {refusal}"
        );
    }
    eprintln!("all three cooked stages need {REFUSAL_TOKEN} support or a WGSL rewrite");
}
