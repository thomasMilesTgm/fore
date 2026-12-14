//! Data supplied by an application to the demo-agnostic twin daemon.
use std::path::Path;

use anyhow::Context;
use serde::Deserialize;
use serde::Serialize;

use crate::bounds::Shape;
use crate::cells::Cell;
use crate::wire::Model;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub models: Vec<ModelConfig>,
    pub cells: Vec<Cell>,
    /// Trusted environment contract: all bodies are listed; the only other obstacle is ground.
    #[serde(default)]
    pub ground_z: Option<f64>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelConfig {
    pub model: String,
    #[serde(default)]
    pub urdf: Option<String>,
    #[serde(default)]
    pub base_height: Option<f32>,
    /// XML appended to the base humanoid before its closing robot tag. Included in identity.
    #[serde(default)]
    pub extension: Option<String>,
}

impl Config {
    pub fn read(path: &Path) -> anyhow::Result<Self> {
        let config: Self = serde_json::from_slice(&std::fs::read(path)?)
            .with_context(|| format!("reading daemon config {}", path.display()))?;
        anyhow::ensure!(
            !config.models.is_empty() && !config.cells.is_empty(),
            "config needs models and cells"
        );
        anyhow::ensure!(
            config.ground_z.is_none_or(f64::is_finite),
            "ground must be finite"
        );
        let mut ids = std::collections::BTreeSet::new();
        for cell in &config.cells {
            anyhow::ensure!(
                ids.insert(cell.id) && cell.id < 32,
                "duplicate or invalid cell id"
            );
            anyhow::ensure!(
                [cell.x, cell.y, cell.w, cell.d]
                    .into_iter()
                    .all(f64::is_finite)
                    && cell.w > 0.
                    && cell.d > 0.,
                "invalid cell rectangle"
            );
        }
        Ok(config)
    }

    pub fn load_models(&self, root: &Path) -> anyhow::Result<Vec<Shape>> {
        let mut kinds = std::collections::BTreeSet::new();
        self.models
            .iter()
            .map(|spec| {
                let model: Model = spec.model.parse()?;
                anyhow::ensure!(
                    kinds.insert(spec.model.clone()),
                    "duplicate model {}",
                    spec.model
                );
                if model == Model::GolfBall {
                    anyhow::ensure!(
                        spec.urdf.is_none()
                            && spec.extension.is_none()
                            && spec.base_height.is_none(),
                        "ball uses its intrinsic geometry"
                    );
                    return Ok(crate::ballistic::shape()?);
                }
                let path = root.join(spec.urdf.as_ref().context("articulated model needs urdf")?);
                if let Some(extension) = &spec.extension {
                    anyhow::ensure!(
                        spec.base_height.is_none(),
                        "XML variants carry their own mounting"
                    );
                    return Ok(Shape::humanoid_variant(model, &path, extension)?);
                }
                let mut sizes = *crate::model::Sizes::of(model);
                if let Some(height) = spec.base_height {
                    anyhow::ensure!(height.is_finite(), "mounting height must be finite");
                    sizes.base_height = height;
                }
                Ok(Shape::load_urdf_with_sizes(model, &path, &sizes)?)
            })
            .collect()
    }
}
