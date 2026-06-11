use bevy::prelude::*;
use bevy::render::mesh::shape;
use bevy::window::{Window, PresentMode, WindowResolution};
use dioxus::prelude::{use_signal, use_effect, rsx, Element};
use wasm_bindgen::prelude::*;
use web_sys::{window, HtmlCanvasElement};

#[derive(Resource, Default)]
struct AppState {
    show_chat: bool,
}

#[derive(Resource)]
struct CubeEntity(Entity);

fn main() {
    #[cfg(target_arch = "wasm32")]
    {
        console_error_panic_hook::set_once();
        // console_log::init_with_level(log::Level::Debug).ok();
    }
    dioxus::web::launch(app);
}

fn app() -> Element {
    // We'll use a signal to trigger Bevy initialization after the canvas is mounted
    let mut bevy_initialized = use_signal(|| false);
    let canvas_ref = use_signal(|| None::<HtmlCanvasElement>);

    // When the canvas element is available, initialize Bevy
    use_effect(move || {
        if let Some(canvas) = canvas_ref() {
            // Initialize Bevy with this canvas
            spawn_bevy_app(canvas);
            bevy_initialized.set(true);
        }
    });

    rsx! {
        div {
            style: "position: relative; width: 100%; max-width: 900px; height: 600px; margin: 20px auto; background: #1e1e1e; border-radius: 12px; overflow: hidden; box-shadow: 0 4px 24px rgba(0,0,0,0.5);",
            canvas {
                id: "bevy-canvas",
                width: "100%",
                height: "100%",
                ref: move |canvas| {
                    if let Some(canvas) = canvas {
                        canvas_ref.set(Some(canvas));
                    }
                }
            }
            // Overlay UI
            div {
                style: "position: absolute; inset: 0; pointer-events: none; display: flex; flex-direction: column; align-items: center; justify-content: flex-start; padding: 20px; color: white; text-shadow: 0 0 2px black;",
                h1 {
                    style: "font-size: 2rem; margin-bottom: 10px;",
                    "Nina Avatar"
                }
                // Chat log placeholder
                div {
                    style: "margin-top: 20px; width: 100%; max-width: 500px; background: rgba(0,0,0,0.4); border-radius: 8px; padding: 10px; max-height: 300px; overflow-y: auto;",
                    // Example messages
                    div { style: "margin-bottom: 8px;", "[System] Welcome to Nina Avatar." }
                    div { style: "margin-bottom: 8px; opacity: 0.8;", "Nina: Hello! How can I assist you today?" }
                }
                // Input area
                div {
                    style: "margin-top: 20px; display: flex; gap: 10px; width: 100%; max-width: 500px;",
                    input {
                        placeholder: "Type a message...",
                        style: "flex: 1; padding: 8px; border: none; border-radius: 4px; background: rgba(255,255,255,0.1); color: white; font-size: 1rem;",
                        // We cannot handle input here without event handlers; placeholder only.
                    }
                    button {
                        style: "padding: 8px 16px; background: #4a90e2; border: none; border-radius: 4px; color: white; cursor: pointer; font-size: 1rem;",
                        "Send"
                    }
                }
            }
        }
    }
}
fn spawn_bevy_app(canvas: HtmlCanvasElement) {
    // Convert the canvas element into a Bevy window configuration
    use bevy::window::{WindowTheme, WindowLevel};

    // We need to create a Bevy App that uses the provided canvas.
    // Bevy's Window plugin creates its own canvas by default; we need to tell it to use an existing canvas.
    // In Bevy 0.17, we can use `WindowResolution::from_canvas(canvas_id_string)`.
    // However, we need to get the canvas's ID as a string.
    let canvas_id = canvas.id();
    if canvas_id.is_empty() {
        // If the canvas doesn't have an ID, set one.
        canvas.set_id("bevy_canvas");
    }
    let canvas_id = canvas.id(); // Now it should have an ID

    // Build the Bevy app
    App::new()
        .insert_resource(Msaa::Off)
        .insert_resource(WindowResolution::from_canvas(canvas_id))
        .insert_resource(Window {
            present_mode: PresentMode::AutoVsync,
            enabled_buttons: bevy::window::EnabledButtons::default(),
            // We don't want Bevy to manage the window; we just want the canvas.
            // Setting resolution to canvas should make it use the existing canvas.
            ..default()
        })
        .add_plugins(DefaultPlugins.set(WindowPlugin {
            // We override the window creation to avoid creating a second canvas.
            // The `Window` resource we provided will be used.
            ..default()
        }))
        .insert_resource(AppState { show_chat: false })
        .add_startup_system(setup)
        .add_system(rotate_cube)
        .run();
}

/// Set up a simple scene: a rotating cube.
fn setup(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut cube_entity: ResMut<CubeEntity>,
) {
    // Camera
    commands.spawn(Camera3dBundle {
        transform: Transform::from_xyz(0.0, 0.0, 5.0).looking_at(Vec3::ZERO, Vec3::Y),
        ..default()
    });
    // Light
    commands.spawn(PointLightBundle {
        point_light: PointLight {
            intensity: 1500.0,
            radius: 5.0,
            ..default()
        },
        transform: Transform::from_xyz(4.0, 8.0, 4.0),
        ..default()
    });
    // Cube
    let cube = commands
        .spawn(PbrBundle {
            mesh: meshes.add(Mesh::from(shape::Cube { size: 1.0 })),
            material: materials.add(Color::rgb_u8(124, 144, 255).into()),
            transform: Transform::from_xyz(0.0, 0.0, 0.0),
            ..default()
        })
        .id();
    cube_entity.0 = cube;
}

/// Rotates the cube over time.
fn rotate_cube(time: Res<Time>, mut cube_entity: ResMut<CubeEntity>, mut query: Query<&mut Transform>) {
    if let Ok(mut transform) = query.get_mut(cube_entity.0) {
        transform.rotate_y(0.5 * time.delta_secs());
    }
}