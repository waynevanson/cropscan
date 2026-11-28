//! On-disk project format.
//!
//! A project is a folder containing a `cropscan-project.json` manifest and a
//! `pdfs/` directory with a copy of every imported PDF. Keeping the PDFs
//! alongside the manifest means a project can be moved or backed up as a
//! single folder and reopened later even if the originals were moved.

use std::{
    collections::HashMap,
    fs,
    path::{Component, Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::{
    model::{BufferSection, MAX_ZOOM, MIN_ZOOM, NormRect, Transform},
    pdf,
};

pub const PROJECT_FILE_NAME: &str = "cropscan-project.json";
const PROJECT_FORMAT: &str = "cropscan-project";
const PROJECT_VERSION: u32 = 1;
const PDF_DIRECTORY: &str = "pdfs";

/// The serialized contents of `cropscan-project.json`.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectFile {
    pub format: String,
    pub version: u32,
    pub documents: Vec<ProjectDocument>,
    pub buffers: Vec<BufferSection>,
    pub selections: Vec<ProjectSelection>,
    pub next_selection_id: u64,
    pub next_document_id: u64,
    pub selected_document_id: Option<u64>,
    pub selected_buffer: usize,
    pub current_page: usize,
    pub output_dir: Option<PathBuf>,
}

impl Default for ProjectFile {
    fn default() -> Self {
        Self {
            format: PROJECT_FORMAT.into(),
            version: PROJECT_VERSION,
            documents: Vec::new(),
            buffers: vec![BufferSection::new(0)],
            selections: Vec::new(),
            next_selection_id: 1,
            next_document_id: 1,
            selected_document_id: None,
            selected_buffer: 0,
            current_page: 0,
            output_dir: None,
        }
    }
}

/// One imported PDF in the manifest.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectDocument {
    pub id: u64,
    pub name: String,
    pub source_path: Option<PathBuf>,
    /// Project-relative path to the PDF copy, for example `pdfs/0001.pdf`.
    pub file: Option<PathBuf>,
    pub page_sizes: Vec<(f32, f32)>,
}

/// A saved crop.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct ProjectSelection {
    pub id: u64,
    pub document_id: u64,
    pub page: usize,
    pub rect: NormRect,
    pub buffer: usize,
    /// Output transformations for this selection. Older projects omitted this
    /// and stored the orientation on the buffer instead.
    #[serde(default)]
    pub transform: Option<Transform>,
}

/// Runtime form of a document loaded from a project.
pub struct LoadedDocument {
    pub id: u64,
    pub name: String,
    pub source_path: Option<PathBuf>,
    pub bytes: Arc<Vec<u8>>,
    pub page_sizes: Vec<(f32, f32)>,
}

/// Everything needed to rebuild the editor from disk.
pub struct LoadedProject {
    pub dir: PathBuf,
    pub documents: Vec<LoadedDocument>,
    pub buffers: Vec<BufferSection>,
    pub selections: Vec<ProjectSelection>,
    pub next_selection_id: u64,
    pub next_document_id: u64,
    pub selected_document_id: Option<u64>,
    pub selected_buffer: usize,
    pub current_page: usize,
    pub output_dir: Option<PathBuf>,
}

/// A document to write while saving.
pub struct ProjectDocumentSnapshot {
    pub id: u64,
    pub name: String,
    pub source_path: Option<PathBuf>,
    pub bytes: Arc<Vec<u8>>,
    pub page_sizes: Vec<(f32, f32)>,
}

/// The current editor state to persist.
pub struct ProjectSnapshot {
    pub documents: Vec<ProjectDocumentSnapshot>,
    pub buffers: Vec<BufferSection>,
    pub selections: Vec<ProjectSelection>,
    pub next_selection_id: u64,
    pub next_document_id: u64,
    pub selected_document_id: Option<u64>,
    pub selected_buffer: usize,
    pub current_page: usize,
    pub output_dir: Option<PathBuf>,
}

/// Reads a project folder, loading every PDF into memory.
pub fn load(dir: &Path) -> Result<LoadedProject> {
    let dir = dir.to_path_buf();
    let manifest_path = dir.join(PROJECT_FILE_NAME);
    let json = fs::read_to_string(&manifest_path).with_context(|| {
        format!(
            "could not read the project file {}",
            manifest_path.display()
        )
    })?;
    let mut file: ProjectFile = serde_json::from_str(&json)
        .with_context(|| format!("could not parse {}", manifest_path.display()))?;

    if file.format != PROJECT_FORMAT {
        bail!(
            "{} is not a CropScan project (unexpected format)",
            manifest_path.display()
        );
    }
    if file.version > PROJECT_VERSION {
        bail!(
            "this project was created by a newer version of CropScan (project version {})",
            file.version
        );
    }

    let mut documents = Vec::with_capacity(file.documents.len());
    for document in file.documents.drain(..) {
        let relative = match document.file {
            Some(path) => validate_relative_path(&path)?,
            None => default_document_path(document.id),
        };
        let path = dir.join(&relative);
        let bytes = Arc::new(
            fs::read(&path)
                .with_context(|| format!("could not read the PDF at {}", path.display()))?,
        );
        let page_sizes = pdf::inspect(&bytes)
            .with_context(|| format!("could not read the PDF at {}", path.display()))?;
        let name = if document.name.trim().is_empty() {
            path.file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("Document.pdf")
                .to_string()
        } else {
            document.name
        };

        documents.push(LoadedDocument {
            id: document.id,
            name,
            source_path: document.source_path,
            bytes,
            page_sizes,
        });
    }

    if file.buffers.is_empty() {
        file.buffers.push(BufferSection::new(0));
    }
    for buffer in &mut file.buffers {
        if buffer.name.trim().is_empty() {
            buffer.name = "Buffer".into();
        }
        buffer.transform = sanitized_transform(buffer.transform);
    }

    let page_counts = documents
        .iter()
        .map(|document| (document.id, document.page_sizes.len()))
        .collect::<HashMap<_, _>>();
    let buffer_count = file.buffers.len();
    let buffer_transforms = file
        .buffers
        .iter()
        .map(|buffer| buffer.transform)
        .collect::<Vec<_>>();
    let mut selections = Vec::with_capacity(file.selections.len());
    for selection in file.selections {
        let Some(page_count) = page_counts.get(&selection.document_id) else {
            continue;
        };
        if selection.page >= *page_count {
            continue;
        }
        let Some(rect) = sanitize_rect(selection.rect) else {
            continue;
        };
        let buffer = selection.buffer.min(buffer_count - 1);
        let transform =
            sanitized_transform(selection.transform.unwrap_or(buffer_transforms[buffer]));
        selections.push(ProjectSelection {
            id: selection.id,
            document_id: selection.document_id,
            page: selection.page,
            rect,
            buffer,
            transform: Some(transform),
        });
    }

    let next_selection_id = file.next_selection_id.max(
        selections
            .iter()
            .map(|selection| selection.id)
            .max()
            .unwrap_or(0)
            + 1,
    );
    let next_document_id = file.next_document_id.max(
        documents
            .iter()
            .map(|document| document.id)
            .max()
            .unwrap_or(0)
            + 1,
    );
    let selected_document_id = file
        .selected_document_id
        .filter(|id| documents.iter().any(|document| document.id == *id))
        .or_else(|| documents.first().map(|document| document.id));

    Ok(LoadedProject {
        dir,
        documents,
        buffers: file.buffers,
        selections,
        next_selection_id,
        next_document_id,
        selected_document_id,
        selected_buffer: file.selected_buffer.min(buffer_count - 1),
        current_page: file.current_page,
        output_dir: file.output_dir,
    })
}

/// Writes the manifest and any PDFs that are not already in the project folder.
///
/// When `copy_pdfs` is true every PDF is written again. This is used for
/// "Save as" so a new project folder cannot accidentally reuse a stale copy
/// from a different project.
pub fn save(dir: &Path, snapshot: &ProjectSnapshot, copy_pdfs: bool) -> Result<()> {
    fs::create_dir_all(dir)
        .with_context(|| format!("could not create the project folder {}", dir.display()))?;
    fs::create_dir_all(dir.join(PDF_DIRECTORY))
        .with_context(|| format!("could not create the PDF folder in {}", dir.display()))?;

    let mut documents = Vec::with_capacity(snapshot.documents.len());
    for document in &snapshot.documents {
        let relative = default_document_path(document.id);
        let target = dir.join(&relative);
        let needs_copy = copy_pdfs
            || match fs::metadata(&target) {
                Ok(metadata) => metadata.len() != document.bytes.len() as u64,
                Err(_) => true,
            };
        if needs_copy {
            write_atomic(&target, &document.bytes)
                .with_context(|| format!("could not save the PDF at {}", target.display()))?;
        }

        documents.push(ProjectDocument {
            id: document.id,
            name: document.name.clone(),
            source_path: document.source_path.clone(),
            file: Some(relative),
            page_sizes: document.page_sizes.clone(),
        });
    }

    let file = ProjectFile {
        format: PROJECT_FORMAT.into(),
        version: PROJECT_VERSION,
        documents,
        buffers: snapshot.buffers.clone(),
        selections: snapshot.selections.clone(),
        next_selection_id: snapshot.next_selection_id,
        next_document_id: snapshot.next_document_id,
        selected_document_id: snapshot.selected_document_id,
        selected_buffer: snapshot.selected_buffer,
        current_page: snapshot.current_page,
        output_dir: snapshot.output_dir.clone(),
    };
    let json = serde_json::to_vec_pretty(&file).context("could not serialize the project")?;
    let manifest_path = dir.join(PROJECT_FILE_NAME);
    write_atomic(&manifest_path, &json)
        .with_context(|| format!("could not save {}", manifest_path.display()))?;

    Ok(())
}

fn default_document_path(id: u64) -> PathBuf {
    PathBuf::from(PDF_DIRECTORY).join(format!("{id:04}.pdf"))
}

fn validate_relative_path(path: &Path) -> Result<PathBuf> {
    if path.as_os_str().is_empty() {
        bail!("the project refers to an empty PDF path");
    }

    let mut cleaned = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => cleaned.push(part),
            _ => bail!(
                "the project refers to an unsafe PDF path: {}",
                path.display()
            ),
        }
    }
    Ok(cleaned)
}

fn sanitize_rect(rect: NormRect) -> Option<NormRect> {
    if !rect.x.is_finite() || !rect.y.is_finite() || !rect.w.is_finite() || !rect.h.is_finite() {
        return None;
    }
    let x0 = rect.x.clamp(0.0, 1.0);
    let y0 = rect.y.clamp(0.0, 1.0);
    let x1 = (rect.x + rect.w).clamp(0.0, 1.0);
    let y1 = (rect.y + rect.h).clamp(0.0, 1.0);
    if x1 <= x0 || y1 <= y0 {
        None
    } else {
        Some(NormRect {
            x: x0,
            y: y0,
            w: x1 - x0,
            h: y1 - y0,
        })
    }
}

fn write_atomic(path: &Path, contents: &[u8]) -> Result<()> {
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("project");
    let temporary = path.with_file_name(format!(".{file_name}.{}.tmp", std::process::id()));

    fs::write(&temporary, contents)
        .with_context(|| format!("could not write {}", temporary.display()))?;
    match fs::rename(&temporary, path) {
        Ok(()) => Ok(()),
        Err(rename_error) => {
            // Windows does not replace an existing file during rename.
            fs::remove_file(path).ok();
            fs::rename(&temporary, path).with_context(|| {
                format!("could not replace {} after: {rename_error}", path.display())
            })
        }
    }
}

/// Repairs a transform that may have been loaded from an older project.
fn sanitized_transform(transform: Transform) -> Transform {
    Transform {
        quarter_turns: transform.quarter_turns % 4,
        tilt_degrees: if transform.tilt_degrees.is_finite() {
            transform.tilt_degrees.clamp(-45.0, 45.0)
        } else {
            0.0
        },
        zoom: if transform.zoom.is_finite() {
            transform.zoom.clamp(MIN_ZOOM, MAX_ZOOM)
        } else {
            1.0
        },
    }
}

#[cfg(test)]
mod tests {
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
            serde_json::from_str(r#"{"quarter_turns":1,"tilt_degrees":2.0}"#)
                .expect("parse transform");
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
}
