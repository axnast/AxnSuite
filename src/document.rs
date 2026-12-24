use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hayro::hayro_syntax::Pdf;

#[derive(Clone, Copy, Debug)]
pub struct PageInfo {
    pub width: f32,
    #[allow(dead_code)]
    pub height: f32,
}

pub struct Document {
    pub id: u64,
    pub path: PathBuf,
    pub bytes: Arc<Vec<u8>>,
    pub pages: Vec<PageInfo>,
    pub page_index: usize,
}

impl Document {
    pub fn open(path: &Path, id: u64) -> Result<Self, String> {
        let bytes: Arc<Vec<u8>> = Arc::new(
            fs::read(path).map_err(|e| format!("Could not read {}: {e}", path.display()))?,
        );

        let pdf = Pdf::new(Arc::clone(&bytes))
            .map_err(|e| format!("Could not open {}: {e}", path.display()))?;

        let pages: Vec<PageInfo> = pdf
            .pages()
            .iter()
            .map(|page| {
                let (width, height) = page.render_dimensions();
                PageInfo { width, height }
            })
            .collect();

        if pages.is_empty() {
            return Err(format!("{} has no pages", path.display()));
        }

        Ok(Self {
            id,
            path: path.to_path_buf(),
            bytes,
            pages,
            page_index: 0,
        })
    }

    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    pub fn current_page(&self) -> PageInfo {
        self.pages[self.page_index]
    }

    pub fn title(&self) -> String {
        let name = self
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Untitled.pdf".to_string());
        format!("{name} - AxnSuite")
    }
}
