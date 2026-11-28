mod app;
mod model;
mod pdf;

use std::path::PathBuf;

use app::CropScanApp;
use gpui::{
    App, AppContext as _, Bounds, KeyBinding, TitlebarOptions, WindowBounds, WindowOptions,
    actions, px, size,
};
use gpui_platform::application;

actions!(cropscan, [Quit]);

fn main() {
    env_logger::init();
    let initial_pdf = std::env::args_os().nth(1).map(PathBuf::from);

    application().run(move |cx: &mut App| {
        cx.bind_keys([KeyBinding::new("ctrl-q", Quit, None)]);
        cx.on_action(|_: &Quit, cx| cx.quit());

        let bounds = Bounds::centered(None, size(px(1360.0), px(900.0)), cx);
        let handle = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitlebarOptions {
                        title: Some("CropScan".into()),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                |_window, cx| {
                    let app = cx.new(CropScanApp::new);
                    if let Some(path) = initial_pdf.clone() {
                        app.update(cx, |app, cx| app.open_pdf_path(path, cx));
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
