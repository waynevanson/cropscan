use super::*;

impl CropScanApp {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let appearance_subscription = cx.observe_window_appearance(window, |_, _, cx| cx.notify());
        let bounds_subscription = cx.observe_window_bounds(window, |this, window, cx| {
            this.remember_window_bounds(window, cx)
        });
        let activation_subscription = cx.observe_window_activation(window, |_, _, cx| cx.notify());
        let last_window_bounds = Some(window.window_bounds());
        window.on_window_should_close(cx, |window, _| {
            if let Err(err) = window_state::save(window.window_bounds()) {
                log::warn!("failed to save window state: {err:#}");
            }
            true
        });
        let release_subscription = cx.on_release(|this, _| {
            if let Some(bounds) = this.last_window_bounds
                && let Err(err) = window_state::save(bounds)
            {
                log::warn!("failed to save window state: {err:#}");
            }
        });

        let mut app = Self {
            project_dir: None,
            dirty: false,
            revision: 0,
            project_generation: 0,
            undo_history: Vec::new(),
            redo_history: Vec::new(),
            documents: Vec::new(),
            current_document_id: None,
            next_document_id: 1,
            current_page: 0,
            document_pages: HashMap::new(),
            page_generation: 0,
            page_loading: false,
            page_error: None,
            page_preview: None,
            preview_scale: preview_scale_for(window),
            selection_page_preview: None,
            selection_preview_generation: 0,
            buffers: vec![BufferSection::new(0)],
            crops: Vec::new(),
            thumbnails: HashMap::new(),
            detail_cache: DetailCache::new(),
            detail_placeholder: None,
            detail_loading: None,
            detail_generation: 0,
            next_crop_id: 1,
            pending_drag: None,
            active_resize: None,
            active_move: None,
            active_rotate: None,
            hover_handle: None,
            hover_rotate: None,
            hover_crop: None,
            context_menu: None,
            canvas_bounds: Rc::new(RefCell::new(None)),
            tilt_slider_bounds: Rc::new(RefCell::new(None)),
            tilt_drag_crop: None,
            zoom_slider_bounds: Rc::new(RefCell::new(None)),
            zoom_drag_crop: None,
            selection_viewer_bounds: Rc::new(RefCell::new(None)),
            selection_pan: None,
            selection_resize: None,
            selection_handle_hover: None,
            open_selection: None,
            open_buffer: None,
            buffer_scope: BufferScope::All,
            view_history: Vec::new(),
            project_output_expanded: true,
            pdf_files_expanded: true,
            buffer_selections_expanded: true,
            sidebar_width: 400.0,
            sidebar_resize_start: None,
            accordion_heights: [260.0, 240.0, 380.0],
            accordion_resize: None,
            save_dir: default_output_dir(),
            busy: false,
            saving_project: false,
            status: "Open or create a project, then import one or more scanned PDFs.".into(),
            last_title: None,
            last_window_bounds,
            window_bounds_save_task: None,
            _appearance_subscription: appearance_subscription,
            _bounds_subscription: bounds_subscription,
            _activation_subscription: activation_subscription,
            _release_subscription: release_subscription,
        };
        app.reset_undo_history();
        app
    }

    pub(super) fn remember_window_bounds(&mut self, window: &Window, cx: &mut Context<Self>) {
        let bounds = window.window_bounds();
        self.last_window_bounds = Some(bounds);
        self.window_bounds_save_task = Some(cx.spawn(async move |_this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(350))
                .await;
            cx.background_executor()
                .spawn(async move {
                    if let Err(err) = window_state::save(bounds) {
                        log::warn!("failed to save window state: {err:#}");
                    }
                })
                .await;
        }));
    }
}
