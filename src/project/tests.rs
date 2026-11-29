use std::sync::atomic::{AtomicU64, Ordering};

use super::*;

static NEXT_TEMP: AtomicU64 = AtomicU64::new(1);

fn temp_project_dir() -> PathBuf {
    let id = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("cropscan-test-{}-{id}", std::process::id()))
}

#[test]
fn rejects_absolute_project_paths() {
    assert!(validate_relative_path(Path::new("/etc/passwd")).is_err());
    assert!(validate_relative_path(Path::new("../outside.pdf")).is_err());
    assert!(validate_relative_path(Path::new("pdfs/0001.pdf")).is_ok());
}

#[test]
fn empty_project_round_trips() {
    let dir = temp_project_dir();
    let snapshot = ProjectSnapshot {
        documents: Vec::new(),
        buffers: vec![BufferSection::new(0)],
        selections: Vec::new(),
        next_selection_id: 3,
        next_document_id: 2,
        selected_document_id: None,
        selected_buffer: 0,
        current_page: 0,
        output_dir: Some(PathBuf::from("/tmp/output")),
    };

    save(&dir, &snapshot, false).expect("save project");
    assert!(dir.join(PROJECT_FILE_NAME).is_file());

    let loaded = load(&dir).expect("load project");
    assert!(loaded.documents.is_empty());
    assert_eq!(loaded.buffers.len(), 1);
    assert_eq!(loaded.next_selection_id, 3);
    assert_eq!(loaded.next_document_id, 2);
    assert_eq!(loaded.output_dir, Some(PathBuf::from("/tmp/output")));

    fs::remove_dir_all(&dir).ok();
}

#[test]
fn saves_document_copies_and_manifest() {
    let dir = temp_project_dir();
    let snapshot = ProjectSnapshot {
        documents: vec![ProjectDocumentSnapshot {
            id: 7,
            name: "Scan.pdf".into(),
            source_path: Some(PathBuf::from("/tmp/Scan.pdf")),
            bytes: Arc::new(b"fake pdf bytes".to_vec()),
            page_sizes: vec![(612.0, 792.0)],
        }],
        buffers: vec![BufferSection::new(0)],
        selections: vec![ProjectSelection {
            id: 3,
            document_id: 7,
            page: 0,
            rect: NormRect {
                x: 0.1,
                y: 0.2,
                w: 0.3,
                h: 0.4,
            },
            buffer: 0,
            transform: Some(Transform {
                quarter_turns: 1,
                tilt_degrees: 2.5,
                zoom: 1.2,
            }),
        }],
        next_selection_id: 4,
        next_document_id: 8,
        selected_document_id: Some(7),
        selected_buffer: 0,
        current_page: 0,
        output_dir: None,
    };

    save(&dir, &snapshot, true).expect("save project");
    assert_eq!(
        fs::read(dir.join("pdfs/0007.pdf")).expect("read copied PDF"),
        b"fake pdf bytes"
    );

    let json = fs::read_to_string(dir.join(PROJECT_FILE_NAME)).expect("read manifest");
    let file: ProjectFile = serde_json::from_str(&json).expect("parse manifest");
    assert_eq!(file.documents.len(), 1);
    assert_eq!(file.documents[0].name, "Scan.pdf");
    assert_eq!(file.documents[0].file, Some(PathBuf::from("pdfs/0007.pdf")));
    assert_eq!(file.selections.len(), 1);
    assert_eq!(file.selections[0].document_id, 7);
    assert_eq!(
        file.selections[0].transform,
        Some(Transform {
            quarter_turns: 1,
            tilt_degrees: 2.5,
            zoom: 1.2,
        })
    );

    fs::remove_dir_all(&dir).ok();
}

#[test]
fn older_transforms_default_zoom_to_one() {
    let transform: Transform =
        serde_json::from_str(r#"{"quarter_turns":1,"tilt_degrees":2.0}"#).expect("parse transform");
    assert_eq!(transform.zoom, 1.0);
}

#[test]
fn older_selections_without_a_transform_still_load() {
    let selection: ProjectSelection = serde_json::from_str(
        r#"{"id":1,"document_id":2,"page":0,"rect":{"x":0.1,"y":0.2,"w":0.3,"h":0.4},"buffer":0}"#,
    )
    .expect("parse selection");
    assert!(selection.transform.is_none());
}

#[test]
fn clamps_saved_rectangles() {
    let rect = sanitize_rect(NormRect {
        x: -0.5,
        y: 0.75,
        w: 2.0,
        h: 0.5,
    })
    .expect("valid rectangle");
    assert_eq!(rect.x, 0.0);
    assert_eq!(rect.y, 0.75);
    assert_eq!(rect.w, 1.0);
    assert!((rect.h - 0.25).abs() < 1e-6);
    assert!(sanitize_rect(NormRect::default()).is_none());
}
