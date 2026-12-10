//! A cube floating over a ground plane, with its shadows traced by hardware ray
//! tracing.
//!
//! # Responsibilities
//!
//! - Load `res/models/cube.obj` and `res/materials/cube.material` through the
//!   project's asset store.
//! - Place the camera, the light, the ground plane and the cube, so the light
//!   throws the cube's shadow across the plane where the camera can see it.
//!
//! # Design
//!
//! The scene exists for the renderer's ray tracing path, and its shape is what
//! makes that path observable. A convex object cannot shadow itself, so the
//! cube alone traces to a mask with nothing shadowed in it: the plane it floats
//! over is the surface the shadow lands on, and the light comes from the side
//! the camera is on and high up, so the shadow falls to the left of the cube
//! and stays in frame.
//!
//! The cube's mesh is reused, scaled flat, for the plane rather than shipped as
//! a second model: the path only needs a lit surface to receive the shadow, and
//! the scale is a transform's, not a new asset's.
//!
//! The project's `project_settings.yaml` sets `ray_tracing` under the
//! renderer's build options, which is what makes the path exist in the built
//! module. Without it this scene traces nothing and the renderer's `ray
//! tracing` line says why.
//!
//! `init` runs again on every hot reload, against the live world. Both setup
//! steps can run twice without adding a second copy: the asset store hands back
//! an already-loaded path, and each entity is only added when the world has
//! none of that kind yet. So a reload finds the running scene.

// Standard library
use std::path::{Path, PathBuf};

// External crates
use pill_engine::{pill_project, AssetLoader, AssetManager, Engine, Handle, Query, World};
use pill_rendering::{
    AmbientLightComponent, CameraComponent, DirectionalLightComponent, Material, Mesh,
    MeshRendererComponent, TransformComponent,
};

/// The path to the cube's model, relative to `res`.
const CUBE_MESH_PATH: &str = "models/cube.obj";

/// The path to the cube's material, relative to `res`.
const CUBE_MATERIAL_PATH: &str = "materials/cube.material";

/// Where the camera stands: above and in front of the cube, looking at it.
const CAMERA_TRANSLATION: [f32; 3] = [0.0, 1.6, 6.5];

/// What the camera aims at: the middle of the cube, rather than the middle of
/// the scene, so the shadow on the plane stays in frame below it.
const CAMERA_TARGET: [f32; 3] = [0.0, 0.3, 0.0];

/// How far the cube floats above the ground plane. A gap is what lets the
/// light put a shadow beside the cube instead of underneath it, where the cube
/// itself would hide it.
const CUBE_TRANSLATION: [f32; 3] = [0.0, 0.4, 0.0];

/// Where the ground plane sits. The cube's mesh is two units tall, so the
/// plane's top edge is at `-1.0` and the cube floats half a unit above it.
const GROUND_TRANSLATION: [f32; 3] = [0.0, -1.05, 0.0];

/// How flat and how wide the ground plane is: the cube's mesh squashed into a
/// slab, wide enough for the whole shadow to land on it.
const GROUND_SCALE: [f32; 3] = [4.0, 0.05, 4.0];

/// The direction the scene's light travels: down, to the left and slightly away
/// from the camera, which puts the cube's shadow on the visible side of it.
const LIGHT_TRAVEL_DIRECTION: [f32; 3] = [-0.9, -1.2, -0.35];

/// How strong the scene's fill light is, so the shadowed part of the plane is
/// darker than the lit part without going black.
const AMBIENT_INTENSITY: f32 = 0.05;

/// Registers the renderer's data, loads the cube's files and builds the scene.
///
/// Returns `0` when the scene is ready, or `1` after logging why loading the
/// files or building the scene failed.
#[pill_project]
pub fn init(engine: &mut Engine) -> u32 {
    // Step 1: Register the renderer's data and point the asset store at this
    // project's `res`. The material names the PBR shader by guid, so the chain
    // has to be installed before the material is imported.
    pill_rendering::register(engine);
    AssetLoader::set_root(res_directory());

    // Step 2: Load the mesh and the material.
    let (mesh_handle, material_handle) = match load_assets(engine.world_mut()) {
        Ok(asset_handles) => asset_handles,
        Err(error) => {
            pill_engine::tracing::error!("asset loading failed: {error}");
            return 1;
        }
    };

    // Step 3: Add the camera, the plane and the cube to the world.
    if let Err(error) = create_scene(engine.world_mut(), &mesh_handle, &material_handle) {
        pill_engine::tracing::error!("scene creation failed: {error}");
        return 1;
    }
    0
}

/// Returns the path to this project's `res` directory.
///
/// In a normal build, `file!()` gives this source's path relative to the
/// project manifest. When the dev host builds the project from a generated
/// crate elsewhere in the engine workspace, the manifest lives elsewhere and
/// `file!()` gives an absolute path instead. Joining it onto
/// `CARGO_MANIFEST_DIR` gives this file's real location in both cases.
fn res_directory() -> PathBuf {
    let source_file_path = Path::new(env!("CARGO_MANIFEST_DIR")).join(file!());
    source_file_path
        .parent()
        .and_then(Path::parent)
        .expect("this file lives in the project's `src`")
        .join("res")
}

/// Imports the model and the material file, in that order.
///
/// The order matters: the material names its shader by guid, and a reference
/// to a shader that is not loaded yet resolves to the renderer's built-in
/// shader instead.
///
/// # Errors
///
/// Returns the engine's message when no asset types are registered, when a
/// file cannot be read, does not decode as its type, or names an asset of
/// another type. It returns its own message when the world has no
/// `AssetManager` resource.
fn load_assets(world: &mut World) -> Result<(Handle<Mesh>, Handle<Material>), String> {
    let mesh_handle = world.load_asset::<Mesh>(CUBE_MESH_PATH)?;
    let asset_manager = world
        .get_resource_mut::<AssetManager>()
        .ok_or("the engine AssetManager resource is missing")?;
    let material_handle = asset_manager
        .import_standalone::<Material>(Path::new(CUBE_MATERIAL_PATH))
        .map_err(|error| error.to_string())?
        .handle;
    Ok((mesh_handle, material_handle))
}

/// Adds the camera, the light, the ground plane and the cube, unless the world
/// already has them.
///
/// A scene is lit only by what it declares, so the light entity is what makes
/// the cube visible: its rotation aims the light, which shines along the
/// entity's forward axis.
///
/// # Errors
///
/// Returns the engine's entity-creation error as text.
fn create_scene(
    world: &mut World,
    mesh_handle: &Handle<Mesh>,
    material_handle: &Handle<Material>,
) -> Result<(), String> {
    // Step 1: Add a camera unless the world already has one.
    if Query::<&CameraComponent>::new(world)
        .iter_mut()
        .next()
        .is_none()
    {
        let look_direction =
            glam::Vec3::from_array(CAMERA_TARGET) - glam::Vec3::from_array(CAMERA_TRANSLATION);
        world
            .create_entity()
            .with(CameraComponent::default())
            .with(TransformComponent {
                translation: CAMERA_TRANSLATION,
                rotation: glam::Quat::from_rotation_arc(
                    glam::Vec3::NEG_Z,
                    look_direction.normalize(),
                )
                .to_array(),
                ..Default::default()
            })
            .build()
            .map_err(|error| error.to_string())?;
    }

    // Step 2: Add the ground plane and the cube unless an entity is already
    // drawn. The plane goes first so it exists on the first frame, which is
    // when the renderer starts counting the pixels its traced mask shadowed.
    if Query::<&MeshRendererComponent>::new(world)
        .iter_mut()
        .next()
        .is_none()
    {
        world
            .create_entity()
            .with(TransformComponent {
                translation: GROUND_TRANSLATION,
                scale: GROUND_SCALE,
                ..Default::default()
            })
            .with(
                MeshRendererComponent::builder()
                    .mesh(mesh_handle)
                    .material(material_handle)
                    .build(),
            )
            .build()
            .map_err(|error| error.to_string())?;
        world
            .create_entity()
            .with(TransformComponent {
                translation: CUBE_TRANSLATION,
                ..Default::default()
            })
            .with(
                MeshRendererComponent::builder()
                    .mesh(mesh_handle)
                    .material(material_handle)
                    .build(),
            )
            .build()
            .map_err(|error| error.to_string())?;
    }

    // Step 3: Add the light and the fill light, unless the world already has
    // them. The light's rotation is what aims it: it shines along its own
    // forward axis, which is `-Z` turned by the rotation.
    if Query::<&DirectionalLightComponent>::new(world)
        .iter_mut()
        .next()
        .is_none()
    {
        let travel_direction = glam::Vec3::from_array(LIGHT_TRAVEL_DIRECTION).normalize();
        let rotation = glam::Quat::from_rotation_arc(glam::Vec3::NEG_Z, travel_direction);
        world
            .create_entity()
            .with(TransformComponent {
                rotation: rotation.to_array(),
                ..Default::default()
            })
            .with(DirectionalLightComponent {
                color: [1.0, 0.97, 0.92],
                intensity: 3.0,
                casts_shadows: true,
            })
            .build()
            .map_err(|error| error.to_string())?;
    }
    if Query::<&AmbientLightComponent>::new(world)
        .iter_mut()
        .next()
        .is_none()
    {
        world
            .create_entity()
            .with(AmbientLightComponent {
                color: [1.0; 3],
                intensity: AMBIENT_INTENSITY,
            })
            .build()
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}
