#![cfg(feature = "bridge")]
#[test]
fn daemon_and_demo_agree_on_identity_and_cells() -> anyhow::Result<()> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let config = fore::config::Config::read(&root.join("demos/figure8/daemon.json"))?;
    let models = config.load_models(&root)?;
    let scene = fore_figure8::scene::with_models(models.clone())?;
    assert_eq!(config.cells, scene.cells);
    for model in &scene.models {
        assert_eq!(
            model.id(),
            models
                .iter()
                .find(|other| other.model() == model.model())
                .unwrap()
                .id()
        );
    }
    Ok(())
}
