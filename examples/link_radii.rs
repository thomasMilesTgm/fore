//! Measures a robot's meshes for the size tables in `src/cone.rs`.
//!
//! Prints, for each link of a URDF, a `LinkSize` row: the largest distance from any vertex of the
//! link's visual meshes to the link's segment and to the link's origin, each rounded up to a
//! millimetre, and for a link with no child joint the vertex farthest from its origin, which
//! becomes the end of its segment. Then the height of the root link above the lowest vertex with
//! every joint at zero.
//!
//! ```sh
//! scripts/fetch-models
//! cargo run --example link_radii -- models/rebot_arm/urdf/ReBot_Arm_DM.urdf
//! cargo run --example link_radii -- models/rpo/urdf/rpo.urdf
//! ```

use std::path::Path;
use std::path::PathBuf;

use anyhow::Context;
use anyhow::bail;
use fore::cone::far_end;
use fore::kinematics::Tree;
use golf::spaces::Isometry3;
use golf::spaces::Vector3;
use golf::spaces::segment_distance;

const MILLIMETRES_PER_METRE: f64 = 1000.;

fn main() -> anyhow::Result<()> {
    let path = PathBuf::from(
        std::env::args()
            .nth(1)
            .context("usage: link_radii <urdf>")?,
    );
    let urdf = std::fs::read_to_string(&path).with_context(|| format!("reading {path:?}"))?;
    let folder = path.parent().context("the URDF path has no folder")?;
    let tree = Tree::from_urdf(&urdf)?;
    let document = roxmltree::Document::parse(&urdf)?;
    let frames = tree.link_frames(&vec![0.; tree.joint_count()], Isometry3::IDENTITY)?;

    let mut lowest = f64::INFINITY;
    for (index, (link, frame)) in tree.links().iter().zip(&frames).enumerate() {
        let vertices = link_vertices(&document, folder, &link.name)?;
        let is_leaf = tree.child_joints(index).next().is_none();
        let tip = is_leaf
            .then(|| {
                vertices
                    .iter()
                    .copied()
                    .max_by(|a, b| a.length().total_cmp(&b.length()))
            })
            .flatten()
            .map(|tip| {
                // Rounded as it is printed, so that the radius is measured from the segment the
                // table gives.
                tip.to_array().map(|value| {
                    ((value * MILLIMETRES_PER_METRE).round() / MILLIMETRES_PER_METRE) as f32
                })
            });
        let segment = [Vector3::ZERO, far_end(&tree, index, tip)];
        let radius = vertices
            .iter()
            .map(|&vertex| segment_distance(&segment, vertex))
            .fold(0., f64::max);
        let extent = vertices.iter().map(|vertex| vertex.length());
        let [radius, extent] = [radius, extent.fold(0., f64::max)]
            .map(|length| (length * MILLIMETRES_PER_METRE).ceil() / MILLIMETRES_PER_METRE);
        lowest = vertices
            .iter()
            .map(|&vertex| (frame * vertex).z)
            .fold(lowest, f64::min);
        let tip = match tip {
            Some([x, y, z]) => format!("Some([{x:.3}, {y:.3}, {z:.3}])"),
            None => "None".to_owned(),
        };
        println!(
            "    LinkSize::new({:?}, {radius:.3}, {extent:.3}, {tip}),",
            link.name
        );
    }
    println!("base_height: {:.3}", -lowest);
    Ok(())
}

/// The vertices of every visual mesh of a link, in the link's frame.
fn link_vertices(
    document: &roxmltree::Document,
    folder: &Path,
    name: &str,
) -> anyhow::Result<Vec<Vector3>> {
    let named = |name: &'static str| {
        move |node: &roxmltree::Node| node.is_element() && node.tag_name().name() == name
    };
    let link = document
        .root_element()
        .children()
        .filter(named("link"))
        .find(|node| node.attribute("name") == Some(name))
        .with_context(|| format!("link {name} is not in the URDF"))?;
    let mut vertices = Vec::new();
    for visual in link.children().filter(named("visual")) {
        let placed = visual
            .children()
            .filter(named("origin"))
            .flat_map(|origin| [origin.attribute("xyz"), origin.attribute("rpy")])
            .flatten()
            .flat_map(str::split_whitespace)
            .any(|value| value.parse() != Ok(0.));
        if !visual.descendants().any(|node| named("mesh")(&node)) {
            bail!(
                "link {name} has a visual that is not a mesh, which this program does not measure"
            );
        }
        for mesh in visual.descendants().filter(named("mesh")) {
            let file = mesh.attribute("filename").context("a mesh has no file")?;
            if placed || mesh.attribute("scale").is_some() {
                bail!("{file} is moved or scaled in its link, which this program does not do");
            }
            vertices.extend(stl_vertices(&folder.join(file))?);
        }
    }
    if vertices.is_empty() {
        bail!("link {name} has no visual mesh to measure");
    }
    Ok(vertices)
}

/// The length of a binary STL's header: 80 bytes of text, then the triangle count.
const STL_HEADER: usize = 84;
/// The length of one triangle: a normal and three vertices of three floats, then two bytes.
const STL_TRIANGLE: usize = 50;
/// Where a triangle's vertices start and end, after its normal.
const STL_VERTICES: std::ops::Range<usize> = 12..48;

fn stl_vertices(path: &Path) -> anyhow::Result<Vec<Vector3>> {
    let bytes = std::fs::read(path).with_context(|| format!("reading {path:?}"))?;
    let triangles = bytes
        .get(STL_HEADER..)
        .with_context(|| format!("{path:?} is too short for a binary STL"))?;
    let count = u32::from_le_bytes([bytes[80], bytes[81], bytes[82], bytes[83]]) as usize;
    if triangles.len() != count * STL_TRIANGLE {
        bail!("{path:?} is not a binary STL: its length does not match its triangle count");
    }
    Ok(triangles
        .as_chunks::<STL_TRIANGLE>()
        .0
        .iter()
        .flat_map(|triangle| triangle[STL_VERTICES].as_chunks::<4>().0)
        .map(|coordinate| f64::from(f32::from_le_bytes(*coordinate)))
        .collect::<Vec<_>>()
        .as_chunks::<3>()
        .0
        .iter()
        .map(|&vertex| Vector3::from_array(vertex))
        .collect())
}
