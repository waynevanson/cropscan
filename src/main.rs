mod app;
mod model;
mod pdf;
mod project;
mod window_state;

use std::path::PathBuf;

use app::CropScanApp;
use gpui::{
    App, AppContext as _, Bounds, KeyBinding, TitlebarOptions, WindowBounds, WindowDecorations,
    WindowOptions, actions, px, size,
};
use gpui_platform::application;

actions!(
    cropscan,
    [Quit, SaveProjectAs, OpenProject, ImportPdf, Undo, Redo]
);

fn main() {
    env_logger::init();
    let initial_path = std::env::args_os().nth(1).map(PathBuf::from);

    application().run(move |cx: &mut App| {
        cx.bind_keys([
            KeyBinding::new("ctrl-q", Quit, None),
            KeyBinding::new("ctrl-shift-s", SaveProjectAs, None),
            KeyBinding::new("ctrl-o", OpenProject, None),
            KeyBinding::new("ctrl-i", ImportPdf, None),
            KeyBinding::new("ctrl-z", Undo, None),
            KeyBinding::new("ctrl-shift-z", Redo, None),
            KeyBinding::new("ctrl-y", Redo, None),
        ]);
        cx.on_action(|_: &Quit, cx| cx.quit());

        let default_bounds = Bounds::centered(None, size(px(1360.0), px(900.0)), cx);
        let bounds = window_state::load().unwrap_or(WindowBounds::Windowed(default_bounds));
        let handle = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(bounds),
                    titlebar: Some(TitlebarOptions {
                        title: Some("CropScan".into()),
                        appears_transparent: false,
                        traffic_light_position: None,
                    }),
                    is_movable: true,
                    is_resizable: true,
                    is_minimizable: true,
                    window_min_size: Some(size(px(900.0), px(600.0))),
                    window_decorations: Some(WindowDecorations::Server),
                    app_id: Some("cropscan".into()),
                    ..Default::default()
                },
                |window, cx| {
                    let app = cx.new(|cx| CropScanApp::new(window, cx));
                    let weak = app.downgrade();

                    let save_as_app = weak.clone();
                    cx.on_action(move |_: &SaveProjectAs, cx| {
                        save_as_app
                            .update(cx, |app, cx| app.pick_save_project_as(cx))
                            .ok();
                    });

                    let open_app = weak.clone();
                    cx.on_action(move |_: &OpenProject, cx| {
                        open_app
                            .update(cx, |app, cx| app.pick_open_project(cx))
                            .ok();
                    });

                    let undo_app = weak.clone();
                    cx.on_action(move |_: &Undo, cx| {
                        undo_app.update(cx, |app, cx| app.undo(cx)).ok();
                    });

                    let redo_app = weak.clone();
                    cx.on_action(move |_: &Redo, cx| {
                        redo_app.update(cx, |app, cx| app.redo(cx)).ok();
                    });

                    let import_app = weak;
                    cx.on_action(move |_: &ImportPdf, cx| {
                        import_app.update(cx, |app, cx| app.pick_pdfs(cx)).ok();
                    });

                    let startup_path = initial_path
                        .clone()
                        .or_else(window_state::load_recent_project);
                    if let Some(path) = startup_path {
                        app.update(cx, |app, cx| app.open_any_path(path, cx));
                    }
                    app
                },
            )
            .expect("failed to open the CropScan window");

        handle
            .update(cx, |_, window, _| window.activate_window())
            .ok();
        cx.activate(true);
    });
}
