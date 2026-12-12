use fore::bounds::file_model_id;
use fore::wire::Model;
use sha2::Digest;

#[test]
fn identity_covers_mesh_bytes_and_accepts_digests_only_for_unused_visuals() {
    let directory = std::path::Path::new("target").join(format!("identity-{}", std::process::id()));
    std::fs::create_dir_all(&directory).expect("fixture directory");
    let urdf = directory.join("model.urdf");
    let xml = "<robot name='fixture'><link name='base'>\
        <visual><geometry><mesh filename='visual.stl'/></geometry></visual>\
        <collision><geometry><mesh filename='collision.stl'/></geometry></collision>\
        </link></robot>";
    std::fs::write(&urdf, xml).expect("URDF");
    std::fs::write(directory.join("visual.stl"), b"visual bytes").expect("visual");
    std::fs::write(directory.join("collision.stl"), b"collision bytes").expect("collision");
    let original = file_model_id(&urdf, Model::RebotArm).expect("identity");
    std::fs::write(directory.join("visual.stl"), b"changed visual").expect("changed visual");
    assert_ne!(
        original,
        file_model_id(&urdf, Model::RebotArm).expect("changed id")
    );
    std::fs::write(directory.join("visual.stl"), b"visual bytes").expect("restore visual");
    std::fs::write(directory.join("collision.stl"), b"changed collision").expect("collision");
    assert_ne!(
        original,
        file_model_id(&urdf, Model::RebotArm).expect("changed id")
    );
    std::fs::write(directory.join("collision.stl"), b"collision bytes").expect("restore");
    let digest = format!("{:x}", sha2::Sha256::digest(b"visual bytes"));
    std::fs::write(
        urdf.with_extension("mesh-digests"),
        format!("visual.stl\t12\t{digest}\n"),
    )
    .expect("manifest");
    std::fs::remove_file(directory.join("visual.stl")).expect("omit unused visual");
    assert_eq!(
        original,
        file_model_id(&urdf, Model::RebotArm).expect("deployed identity")
    );
    std::fs::write(&urdf, format!("{xml}\n")).expect("URDF whitespace");
    assert_ne!(
        original,
        file_model_id(&urdf, Model::RebotArm).expect("changed id")
    );
    std::fs::write(&urdf, xml).expect("restore URDF");
    std::fs::remove_file(directory.join("collision.stl")).expect("missing collision");
    assert!(file_model_id(&urdf, Model::RebotArm).is_err());
    std::fs::remove_dir_all(directory).expect("fixture cleanup");
}
