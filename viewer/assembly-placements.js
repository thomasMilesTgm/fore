// Cinema exposes each body's occurrence below the named link group. Every body follows
// that link; a single find(name) would move only its first body and leave covers behind.
export function placementTargets(model, links) {
  const paths = [], indices = [];
  const byName = new Map(links.map((link, i) => [link.name, i]));
  model.traverse(node => {
    if (!('part' in node)) return;
    const index = byName.get(node.parent?.name);
    if (index === undefined) throw Error(`No robot link for ${node.name}`);
    paths.push(node.path); indices.push(index);
  });
  return { paths, indices, matrices: new Float64Array(paths.length * 16) };
}
export function place(model, targets, placements) {
  targets.indices.forEach((link, i) => {
    for (let j = 0; j < 16; j++) targets.matrices[i * 16 + j] = placements[link * 16 + j];
  });
  model.setPlacements(targets.paths, targets.matrices);
}

