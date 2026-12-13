/* tslint:disable */
/* eslint-disable */

/**
 * Where a box is placed against a point along one axis.
 */
export enum Align {
    Min = 0,
    Centre = 1,
    Max = 2,
}

/**
 * A line through a point along a direction.
 */
export class Axis {
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The angle between the two axes' lines in degrees, from 0 (parallel either way) to 90.
     */
    angle_to(other: Axis): number;
    /**
     * The point of the axis nearest the point: the same for any origin along the axis.
     */
    closest_point(p: Float64Array): Float64Array;
    direction(): Float64Array;
    moved(location: Location): Axis;
    constructor(origin: Float64Array, direction: Float64Array);
    origin(): Float64Array;
    /**
     * How far the point is along the axis from its origin.
     */
    position_of(p: Float64Array): number;
    static readonly X: Axis;
    static readonly Y: Axis;
    static readonly Z: Axis;
}

export class Body {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    colour(part: Part): Float64Array | undefined;
    /**
     * r" Whether the two are the same, however they were found.
     */
    equals(other: Body): boolean;
    id(): string;
    /**
     * Turns this body into sheets in its part, one for each shell, or for each set of a shell's
     * faces that join, and returns them.
     */
    into_sheet(part: Part): Sheet[];
    /**
     * Moves this body in its part and returns its revised handle.
     */
    move_by(part: Part, location: Location): Body;
}

/**
 * The box round a part or face, along the axes.
 */
export class BoundingBox {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    centre(): Float64Array;
    max(): Float64Array;
    min(): Float64Array;
    size(): Float64Array;
}

/**
 * Curves in a plane joined end to end into one open chain, which bounds no area: a profile the
 * open builders sweep into a sheet.
 */
export class Chain {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The curves from the chain's start to its end.
     */
    curves(): SketchCurveList;
    /**
     * The sheet the chain sweeps carried `distance` along the plane's normal.
     */
    extrude_open(distance: number): Part;
    /**
     * The chain the curves make, joined end to end. Curves that close a loop or make more than
     * one chain are refused.
     */
    static from_curves(curves: SketchCurveList): Chain;
    moved(location: Location): Chain;
    /**
     * Moved `distance` to its left, seen from the side the plane's normal points to, or to its
     * right where `distance` is negative, with the gaps at the corners the moved curves part at
     * filled by `corners` and nothing at its ends. The moved curves are cut where they cross,
     * the parts nearer the chain than the distance are left out, and the rest join into chains
     * that run its way, and into loops, each a sketch: none where nothing is left.
     */
    offset(distance: number, corners: Corners): ChainOffset;
    /**
     * `offset` to both sides at once, the two sides cut against each other. A distance that is
     * not positive is refused.
     */
    offset_both(distance: number, corners: Corners): ChainOffset;
    /**
     * The same chain, on another plane.
     */
    placed_on(plane: Plane): Chain;
    plane(): Plane;
    /**
     * The straight lines through the points in order.
     */
    static polyline(points: Float64Array): Chain;
    /**
     * The sheet the chain sweeps turned about the axis by `angle` degrees.
     */
    revolve_open(axis: Axis, angle?: number | null): Part;
    /**
     * Turned about the plane's origin by `angle` degrees.
     */
    rotated(angle: number): Chain;
    /**
     * The sheet the chain sweeps carried along the path, by a Frenet frame where `frenet`, and
     * otherwise by one that turns as little as it can.
     */
    sweep_open(path: Path, frenet?: boolean | null): Part;
    /**
     * The sheet the chain sweeps along the path without turning: each point of the chain follows
     * the path moved to start there. The path must keep rising along the chain's normal, or keep
     * falling; a helix is not supported.
     */
    sweep_translated_open(path: Path): Part;
    translated(x: number, y: number): Chain;
}

/**
 * r" A list of the class, filled by `push`, which leaves each value usable.
 */
export class ChainList {
    free(): void;
    [Symbol.dispose](): void;
    get(index: number): Chain | undefined;
    constructor();
    /**
     * r" Adds a copy of `item`, which stays usable.
     */
    push(item: Chain): void;
    to_array(): Chain[];
    readonly length: number;
}

/**
 * What a chain's offset leaves: the parts that join into open chains, and those that join into
 * loops.
 */
export class ChainOffset {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The open chains, each running the way the chain offset does.
     */
    chains(): ChainList;
    /**
     * A sketch for each loop, its curves running the way the chain offset does.
     */
    loops(): SketchList;
}

/**
 * What two parts enclose together, as `Part.overlap` finds it.
 */
export class Clash {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * Why the exact intersection was not used, for the mesh method.
     */
    fallback(): string | undefined;
    /**
     * `"exact"` where the kernel's intersection made the regions, `"mesh"` where the meshes' did.
     */
    method(): string;
    /**
     * Each solid the parts enclose together, largest first. For the mesh method, each region's
     * `sources()` gives the face of either part each of its faces lies on.
     */
    regions(): DiffRegion[];
    /**
     * Zero for exact intersections; otherwise each triangle's area times its source face's mesh
     * deviation, which is zero for flat faces.
     */
    uncertainty(): number;
    volume(): number;
}

/**
 * Which Boolean `Part.cookie_cut` keeps the part's faces of.
 */
export enum Combine {
    Fuse = 0,
    Cut = 1,
    Intersect = 2,
}

/**
 * How an offset fills the corners its outline moves away from: an arc about the corner, or two
 * lines on along the moved sides to where they meet.
 */
export enum Corners {
    Round = 0,
    Extend = 1,
}

/**
 * Which way a face bends against its outward normal.
 */
export enum Curvature {
    Flat = 0,
    /**
     * Away from the normal, as a boss or ball does.
     */
    Convex = 1,
    /**
     * Towards the normal, as a bore or an inside fillet does.
     */
    Concave = 2,
    Saddle = 3,
    /**
     * One of the others at some points and another at others.
     */
    Varies = 4,
}

export enum CurveKind {
    Line = 0,
    Circle = 1,
    Ellipse = 2,
    Nurbs = 3,
    /**
     * A helix, of one radius or tapered.
     */
    Helix = 4,
    Polyline = 5,
    Other = 6,
}

/**
 * An edge's length and the integrals along it, by arc length, of its points and of the products
 * of their coordinates, in the part's frame.
 */
export class CurveMoments {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * Whether every integral is exact or agreed to golf's measuring agreement.
     */
    converged(): boolean;
    /**
     * The integral of the point.
     */
    first(): Float64Array;
    length(): number;
    /**
     * The integrals of yz, zx and xy.
     */
    products(): Float64Array;
    /**
     * The integrals of x², y² and z².
     */
    squares(): Float64Array;
}

/**
 * Where two parts differ and what they share, each as its solids, largest first.
 */
export class Diff {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * Inside the second part and outside the first.
     */
    added(): DiffRegion[];
    /**
     * The chord the regions were meshed at.
     */
    chord(): number;
    /**
     * Inside both. With `removed` it makes up the first part, so the removed and added regions
     * can be drawn on it.
     */
    common(): DiffRegion[];
    /**
     * For the mesh Booleans, how far either part's mesh may be from its faces.
     */
    deviation(): number | undefined;
    face_matching_fallback(): string | undefined;
    /**
     * Why the exact Booleans were not used, where `method="auto"` fell back to the meshes.
     */
    fallback(): string | undefined;
    /**
     * How many removed or added regions of the mesh Booleans were left out: those no deeper than
     * `deviation()`, those of no volume, and pairs of a removed and an added region that fill the
     * same space, with each mesh vertex within twice `deviation()` of the other's triangles.
     */
    ignored(): number;
    /**
     * Whether no region is in one part only, and none was left out as too shallow.
     */
    is_same(): boolean;
    /**
     * `"exact"` where the kernel's Booleans made the regions, `"mesh"` where Booleans of the
     * parts' meshes did.
     */
    method(): string;
    /**
     * Inside the first part and outside the second.
     */
    removed(): DiffRegion[];
    /**
     * How the difference was computed, each kind of region's count and total volume, then each
     * region's summary, at most twenty of each kind.
     */
    summary(): string;
    /**
     * The volumes of the added, removed and common regions in mm³, and added minus removed.
     */
    totals(): DiffTotals;
}

/**
 * One solid of a difference: a closed mesh in the parts' coordinates, with its measurements.
 * Each call of `points` or `triangles` gives a new list.
 */
export class DiffRegion {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    bounding_box(): BoundingBox;
    centre(): Float64Array;
    /**
     * For a removed or added region of the mesh Booleans, the furthest the corners, side
     * midpoints and centres of its triangles are from the other part's mesh.
     */
    depth(): number | undefined;
    /**
     * The region as a part: the exact solid where the exact Booleans made it, otherwise a part
     * of mesh faces.
     */
    part(): Part;
    /**
     * In JavaScript, one flat array of x, y and z.
     */
    points(): Float64Array;
    /**
     * Each mesh-region face with its source faces, grouping faces of both parts on one surface.
     * Empty for an exact region.
     */
    sources(): RegionFace[];
    /**
     * The region's volume, depth, centre and box, in one line.
     */
    summary(): string;
    /**
     * Three point indices each, anticlockwise from outside; in JavaScript, one flat array.
     */
    triangles(): Uint32Array;
    volume(): number;
}

/**
 * The volumes of a difference's regions in mm³.
 */
export class DiffTotals {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    added(): number;
    common(): number;
    /**
     * Added minus removed.
     */
    net(): number;
    removed(): number;
}

/**
 * The nearest points of two parts or faces, the faces they are on, and the distance between
 * them, measured on the faces.
 */
export class Distance {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    distance(): number;
    /**
     * The ids of the faces the points are on, in the same order.
     */
    faces(): string[];
    /**
     * The point on the first part or face, then the one on the second.
     */
    points(): Float64Array;
}

/**
 * An edge of a part. Two edges are equal when they are the same entity of the same part.
 */
export class Edge {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The axis of a circle or arc, through its centre, about which the edge runs anticlockwise;
     * none otherwise.
     */
    axis(part: Part): Axis | undefined;
    /**
     * The point half way along the edge, on the curve: for a circle or arc, not its centre,
     * which is `axis().origin()`.
     */
    centre(part: Part): Float64Array;
    /**
     * The start and end; in JavaScript, one flat array of six.
     */
    ends(part: Part): Float64Array;
    /**
     * r" Whether the two are the same, however they were found.
     */
    equals(other: Edge): boolean;
    faces(part: Part): FaceList;
    id(): string;
    /**
     * Whether one face uses the edge once, as along the edge of a sheet; a seam is not.
     */
    is_boundary(part: Part): boolean;
    /**
     * Whether the two edges are circles or arcs about one axis, within their tolerances.
     */
    is_coaxial(part: Part, other: Edge, other_part?: Part): boolean;
    /**
     * Whether no face uses the edge, as for an edge of a wire.
     */
    is_free(part: Part): boolean;
    kind(part: Part): CurveKind;
    length(part: Part): number;
    /**
     * The edge's length and the integrals along it of its points and of the products of their
     * coordinates: the mass properties of a wire of unit mass per unit length.
     */
    moments(part: Part): CurveMoments;
    /**
     * The point `t` of the way along the edge, from 0 at its start to 1 at its end.
     */
    point_at(part: Part, t: number): Float64Array;
    /**
     * The radius of a circle or arc; none otherwise.
     */
    radius(part: Part): number | undefined;
    tangent_at(part: Part, t: number): Float64Array;
    toString(): string;
    vertices(part: Part): VertexList;
}

/**
 * r" A selection of edges, with selectors that each give a new selection.
 */
export class EdgeList {
    free(): void;
    [Symbol.dispose](): void;
    /**
     * These shapes that are not among those of `other`, in order.
     */
    difference(other: EdgeList): EdgeList;
    /**
     * r" Whether the two are the same, however they were found.
     */
    equals(other: EdgeList): boolean;
    /**
     * The shapes the filter matches, in order. In Python the filter may be a function
     * given each shape, which matches where it returns a true value.
     */
    filter_by(part: Part, filter: Filter): EdgeList;
    /**
     * The shapes placed from `min` to `max` along the axis, both included, sorted along it.
     */
    filter_by_position(part: Part, axis: Axis, min: number, max: number): EdgeList;
    /**
     * The shapes the filter does not match, in order. In Python the filter may be a
     * function given each shape, which matches where it returns a true value.
     */
    filter_out(part: Part, filter: Filter): EdgeList;
    get(index: number): Edge | undefined;
    /**
     * Groups at the same place along the axis, in order along it.
     */
    group_along(part: Part, axis: Axis): EdgeList[];
    /**
     * Groups of equal measure, in order.
     */
    group_by(part: Part, by: SortBy): EdgeList[];
    /**
     * The ones furthest along the axis.
     */
    highest(part: Part, axis: Axis): EdgeList;
    ids(): string[];
    /**
     * The ones least far along the axis.
     */
    lowest(part: Part, axis: Axis): EdgeList;
    constructor();
    of_kind(part: Part, kind: CurveKind): EdgeList;
    /**
     * r" The straight edges along the axis either way.
     */
    parallel_to(part: Part, axis: Axis): EdgeList;
    /**
     * r" The edges that lie in a plane parallel to the plane.
     */
    parallel_to_plane(part: Part, plane: Plane): EdgeList;
    /**
     * r" Adds a copy of `item`, which stays usable.
     */
    push(item: Edge): void;
    reversed(): EdgeList;
    /**
     * Sorted by how far each one's centre is along the axis.
     */
    sort_along(part: Part, axis: Axis): EdgeList;
    sort_by(part: Part, by: SortBy): EdgeList;
    to_array(): Edge[];
    /**
     * These shapes, then those of `other` that are not among them, in order.
     */
    union(other: EdgeList): EdgeList;
    readonly length: number;
}

/**
 * What a spline does at one of its ends.
 */
export class EndCondition {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * This derivative, with respect to the parameters.
     */
    static derivative(derivative: Float64Array): EndCondition;
    /**
     * The derivative of the polynomial through the points nearest the end, one more than the
     * degree, at their parameters.
     */
    static readonly ESTIMATED: EndCondition;
    static readonly FREE: EndCondition;
}

/**
 * A face of a part. Two faces are equal when they are the same entity of the same part.
 */
export class Face {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * How far round its axis, in degrees, a face of a cylinder, cone, sphere, torus or surface
     * of revolution turns; none otherwise.
     */
    angular_range(part: Part): number | undefined;
    area(part: Part): number;
    /**
     * The axis of a cylinder, cone, torus or surface of revolution, its origin where the centre of
     * the face's bounding box is nearest; none otherwise.
     */
    axis(part: Part): Axis | undefined;
    bounding_box(part: Part): BoundingBox;
    centre(part: Part): Float64Array;
    /**
     * The point of the face nearest `p`: on its edges where the nearest point of its surface is
     * outside it.
     */
    closest_point(part: Part, p: Float64Array): Float64Array;
    colour(part: Part): Float64Array | undefined;
    /**
     * Which way the face bends against its outward normal; none for a mesh face or a surface
     * with no second derivatives.
     */
    curvature(part: Part): Curvature | undefined;
    /**
     * The nearest points of this face and another, of this part or another, measured on the
     * faces.
     */
    distance_to(part: Part, other: Face, other_part?: Part): Distance;
    edges(part: Part): EdgeList;
    /**
     * r" Whether the two are the same, however they were found.
     */
    equals(other: Face): boolean;
    /**
     * The lowest and highest positions of the face's points along the axis, from its origin.
     */
    extent_along(part: Part, axis: Axis): Float64Array;
    id(): string;
    /**
     * Whether the two faces turn about one axis, within their tolerances over the box round
     * both; a sphere turns about every axis through its centre.
     */
    is_coaxial(part: Part, other: Face, other_part?: Part): boolean;
    kind(part: Part): SurfaceKind;
    /**
     * The face's marks, in order: curves on it that bound nothing.
     */
    marks(part: Part): Mark[];
    /**
     * The normal at the face's centre, pointing out of the part.
     */
    normal(part: Part): Float64Array;
    /**
     * The normal at the point of the face nearest `p`.
     */
    normal_at(part: Part, p: Float64Array): Float64Array;
    /**
     * The face's plane, for a flat face.
     */
    plane(part: Part): Plane;
    /**
     * The radius of a cylinder or sphere; none otherwise.
     */
    radius(part: Part): number | undefined;
    toString(): string;
    vertices(part: Part): VertexList;
}

/**
 * How a face of one part is in another, as `match_faces` finds it.
 */
export enum FaceChange {
    /**
     * One face each side, on one surface, facing the same way, with the same edges, and a point
     * inside the first inside the second.
     */
    Identical = 0,
    /**
     * One face each side, on one surface, facing the same way, that are not `Identical`.
     */
    Reshaped = 1,
    /**
     * One face each side, on one surface, facing opposite ways.
     */
    Flipped = 2,
    /**
     * One face of the first part on the surface of several of the second.
     */
    Split = 3,
    /**
     * Several faces of the first part on the surface of one of the second.
     */
    Merged = 4,
    /**
     * Several faces each side on surfaces they share.
     */
    Regrouped = 5,
    /**
     * A face of the second part on no surface of the first.
     */
    Added = 6,
    /**
     * A face of the first part on no surface of the second.
     */
    Removed = 7,
}

/**
 * r" A selection of faces, with selectors that each give a new selection.
 */
export class FaceList {
    free(): void;
    [Symbol.dispose](): void;
    /**
     * These shapes that are not among those of `other`, in order.
     */
    difference(other: FaceList): FaceList;
    /**
     * r" Whether the two are the same, however they were found.
     */
    equals(other: FaceList): boolean;
    /**
     * The shapes the filter matches, in order. In Python the filter may be a function
     * given each shape, which matches where it returns a true value.
     */
    filter_by(part: Part, filter: Filter): FaceList;
    /**
     * The shapes placed from `min` to `max` along the axis, both included, sorted along it.
     */
    filter_by_position(part: Part, axis: Axis, min: number, max: number): FaceList;
    /**
     * The shapes the filter does not match, in order. In Python the filter may be a
     * function given each shape, which matches where it returns a true value.
     */
    filter_out(part: Part, filter: Filter): FaceList;
    get(index: number): Face | undefined;
    /**
     * Groups at the same place along the axis, in order along it.
     */
    group_along(part: Part, axis: Axis): FaceList[];
    /**
     * Groups of equal measure, in order.
     */
    group_by(part: Part, by: SortBy): FaceList[];
    /**
     * The ones furthest along the axis.
     */
    highest(part: Part, axis: Axis): FaceList;
    ids(): string[];
    /**
     * The ones least far along the axis.
     */
    lowest(part: Part, axis: Axis): FaceList;
    constructor();
    of_kind(part: Part, kind: SurfaceKind): FaceList;
    /**
     * r" The flat faces whose normal is along the axis either way.
     */
    parallel_to(part: Part, axis: Axis): FaceList;
    /**
     * r" The flat faces parallel to the plane.
     */
    parallel_to_plane(part: Part, plane: Plane): FaceList;
    /**
     * r" Adds a copy of `item`, which stays usable.
     */
    push(item: Face): void;
    reversed(): FaceList;
    /**
     * Sorted by how far each one's centre is along the axis.
     */
    sort_along(part: Part, axis: Axis): FaceList;
    sort_by(part: Part, by: SortBy): FaceList;
    to_array(): Face[];
    /**
     * These shapes, then those of `other` that are not among them, in order.
     */
    union(other: FaceList): FaceList;
    readonly length: number;
}

/**
 * Faces of two parts that are the same, or a face of one alone, and how it changed.
 */
export class FaceMatch {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    change(): FaceChange;
    /**
     * The ids of the faces of the first part, the one `match_faces` was called on, for 0, or of
     * the second for 1, each in key order.
     */
    faces(part: number): string[];
}

export class FeatureDiagnostic {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    entity(): string;
    message(): string;
    stage(): FeatureStage;
}

export class FeatureFaces {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    faces(): string[];
}

export enum FeatureStage {
    Hints = 0,
    Groups = 1,
    Approaches = 2,
}

/**
 * Holes and thin walls found in one part.
 */
export class Features {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    belongs_to(part: Part): boolean;
    holes(): HoleList;
    occluded(): FeatureFaces[];
    pockets(): Pocket[];
    preparation_skipped(): FeatureDiagnostic[];
    sharp_corners(): SharpCorner[];
    skipped(): string[];
    thin_walls(): ThinWallList;
    threads(): Thread[];
}

/**
 * The arc of a circular section of `Part.fillet_between`, between the ball's two contacts: the
 * ball's shorter arc; that arc mirrored about the line between the contacts, a groove of the same
 * radius; the ball's longer arc; or the mirrored circle's longer arc.
 */
export enum FilletArc {
    Short = 0,
    Mirror = 1,
    Complement = 2,
    MirrorComplement = 3,
}

/**
 * The cross section of `Part.fillet_between`: an arc of the ball, or the straight line between
 * its two contacts.
 */
export enum FilletSection {
    Circle = 0,
    Flat = 1,
}

/**
 * Which side of a face the ball of `Part.fillet_between` is on: `Front` is the side the face's
 * outward normal points to.
 */
export enum FilletSide {
    Front = 0,
    Back = 1,
}

/**
 * What a selection keeps.
 */
export class Filter {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    static curve(kind: CurveKind): Filter;
    /**
     * Flat faces whose normal, and straight edges whose direction, is along the axis either way.
     */
    static parallel(axis: Axis): Filter;
    /**
     * Flat faces parallel to the plane, and edges that lie in a plane parallel to it.
     */
    static parallel_to_plane(plane: Plane): Filter;
    static surface(kind: SurfaceKind): Filter;
}

/**
 * Parts and groups of parts under one name: an assembly in a STEP file.
 */
export class Group {
    free(): void;
    [Symbol.dispose](): void;
    /**
     * An independent fork of the part at this position.
     */
    fork_part(index: number): Part;
    /**
     * Returns independently editable forks of the direct parts in order.
     */
    fork_parts(): Part[];
    groups(): Group[];
    name(): string;
    constructor(name: string);
    num_parts(): number;
    /**
     * The group with the other group added as its last member.
     */
    with_group(group: Group): Group;
    /**
     * Add a part. An optional instance name labels this placement and preserves the part's own name.
     */
    with_part(part: Part, name?: string | null): Group;
}

/**
 * A hole found in a part.
 */
export class Hole {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    axis(): Axis;
    belongs_to(part: Part): boolean;
    depth(): number;
    diameter(): number;
    entry(): Float64Array;
    entry_occluded(): boolean;
    exit_occluded(): boolean;
    faces(): FaceList;
    kind(): string;
    steps(): HoleStep[];
}

/**
 * r" A list of the class, filled by `push`, which leaves each value usable.
 */
export class HoleList {
    free(): void;
    [Symbol.dispose](): void;
    get(index: number): Hole | undefined;
    constructor();
    /**
     * r" Adds a copy of `item`, which stays usable.
     */
    push(item: Hole): void;
    to_array(): Hole[];
    readonly length: number;
}

/**
 * One section of a hole, in order from its entry.
 */
export class HoleStep {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    belongs_to(part: Part): boolean;
    depth(): number | undefined;
    faces(): FaceList;
    half_angle(): number | undefined;
    kind(): string;
    length(): number;
    max_radius(): number | undefined;
    min_radius(): number | undefined;
    start(): number;
    tip_angle(): number | undefined;
}

/**
 * What `imprint` made, as entities of the imprinted part.
 */
export class Imprinted {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The edges along the other part's faces and edges.
     */
    edges(): EdgeList;
    /**
     * The pieces of each face cut.
     */
    faces(): FaceList;
    /**
     * The marks made where a cut ends inside a face.
     */
    marks(): Mark[];
}

export class Inspection {
    free(): void;
    [Symbol.dispose](): void;
    add_part(part: Part, placement: Location): number;
    axis(axis: Axis, occurrence?: number | null): number;
    clear_pairs(): void;
    edge_point(occurrence: number, entity: string, u: number): number;
    entity(occurrence: number, entity: string): number;
    face_point(occurrence: number, entity: string, uv: Float64Array): number;
    limits(search: number, integration: number): void;
    maximum(enabled: boolean): void;
    constructor();
    pair(first: number, second: number): void;
    part(occurrence: number): number;
    path(path: Path, occurrence?: number | null): number;
    plane(plane: Plane, occurrence?: number | null): number;
    point(point: Float64Array, occurrence?: number | null): number;
    /**
     * Increments left out keep their current values.
     */
    precision(significant_figures: number, length_increment?: number | null, area_increment?: number | null, volume_increment?: number | null): void;
    properties(enabled: boolean, integrals?: boolean | null): void;
    relations(distance_tolerance: number, angular_tolerance: number): void;
    run(): InspectionReport;
    trust_solid(occurrence: number): void;
}

export class InspectionDiagnostic {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    kind(): InspectionDiagnosticKind;
    message(): string;
    selection(): number | undefined;
}

export enum InspectionDiagnosticKind {
    MissingOccurrence = 0,
    MissingEntity = 1,
    InvalidParameter = 2,
    Domain = 3,
    IntegrationLimit = 4,
    SearchLimit = 5,
    Empty = 6,
    UncheckedSolid = 7,
}

export enum InspectionField {
    Length = 0,
    Area = 1,
    Volume = 2,
    SignedVolume = 3,
    CentreX = 4,
    CentreY = 5,
    CentreZ = 6,
    Radius = 7,
    Diameter = 8,
    MajorRadius = 9,
    MinorRadius = 10,
    IncludedAngle = 11,
    MinimumRadius = 12,
    MaximumRadius = 13,
    ExtentX = 14,
    ExtentY = 15,
    ExtentZ = 16,
    AxialSpan = 17,
    AngularCoverage = 18,
    Inward = 19,
    MinimumDistance = 20,
    MaximumDistance = 21,
    PlaneSeparation = 22,
    AxisSeparation = 23,
    CentreDistance = 24,
    AxialOffset = 25,
    RadiusDifference = 26,
    Angle = 27,
    DeltaX = 28,
    DeltaY = 29,
    DeltaZ = 30,
    VertexCount = 31,
    EdgeCount = 32,
    FaceCount = 33,
    ShellCount = 34,
}

export class InspectionItem {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    curvature(): Curvature | undefined;
    direction(): Float64Array | undefined;
    endpoints(): Float64Array;
    kind(): InspectionShapeKind | undefined;
    measurements(): InspectionMeasurement[];
    position(): Float64Array | undefined;
    selection(): number;
    tolerance(): number | undefined;
}

export class InspectionMeasurement {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    estimated_error(): number | undefined;
    field(): InspectionField;
    sources(): Float64Array;
    status(): InspectionStatus;
    unit(): string;
    value(): number | undefined;
    witnesses(): InspectionWitness[];
}

export class InspectionPair {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    measurements(): InspectionMeasurement[];
    selections(): Float64Array;
}

export class InspectionReport {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    diagnostics(): InspectionDiagnostic[];
    integrations(): number;
    items(): InspectionItem[];
    pairs(): InspectionPair[];
    search_used(): number;
    totals(): InspectionMeasurement[];
}

export enum InspectionShapeKind {
    Point = 0,
    Axis = 1,
    Plane = 2,
    Part = 3,
    Line = 4,
    Circle = 5,
    Ellipse = 6,
    Helix = 7,
    Polyline = 8,
    Nurbs = 9,
    Cylinder = 10,
    Cone = 11,
    Sphere = 12,
    Torus = 13,
    Extrusion = 14,
    Revolution = 15,
    Loft = 16,
    Sweep = 17,
    Offset = 18,
    Mesh = 19,
    Other = 20,
}

export enum InspectionStatus {
    ClosedForm = 0,
    Estimated = 1,
    EstimatedTargetMet = 2,
    WorkLimit = 3,
    Unavailable = 4,
    Unbounded = 5,
    Unchecked = 6,
    Incomplete = 7,
}

export class InspectionWitness {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    boundary_by_construction(): boolean;
    coedge(): number | undefined;
    derived(): boolean;
    entity(): string | undefined;
    local(): Float64Array;
    loop_index(): number | undefined;
    occurrence(): number | undefined;
    point(): Float64Array;
    selection(): number;
    tolerance(): number | undefined;
    triangle(): number | undefined;
    u(): number | undefined;
    uv(): Float64Array | undefined;
}

/**
 * Something wrong with a part, and the entities it is about.
 */
export class Issue {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    entities(): string[];
    kind(): IssueKind;
    message(): string;
}

/**
 * What kind of disagreement an `Issue` is.
 */
export enum IssueKind {
    /**
     * Shells touch, cross or have the wrong containment.
     */
    ShellContainment = 0,
    /**
     * An edge names a vertex the part does not have.
     */
    MissingVertex = 1,
    /**
     * A face's loop names an edge the part does not have.
     */
    MissingEdge = 2,
    /**
     * A shell names a face the part does not have.
     */
    MissingFace = 3,
    /**
     * An edge's range does not increase, or leaves its curve.
     */
    EdgeRange = 4,
    /**
     * An edge's curve ends further from its vertex than their tolerances allow.
     */
    VertexOff = 5,
    /**
     * A face's loop does not join up.
     */
    OpenLoop = 6,
    /**
     * The faces recorded for an edge differ from the faces whose loops use it.
     */
    EdgeIndex = 7,
    /**
     * An edge is used by other than two faces.
     */
    EdgeUses = 8,
    /**
     * An edge is used twice the same way, so the faces either side face opposite ways.
     */
    Flipped = 9,
    /**
     * An edge, face or curve names a curve or surface the part does not have.
     */
    MissingGeometry = 10,
    /**
     * A curve on a surface is not on the surface the part records for it.
     */
    CurveSupport = 11,
    /**
     * A record holds a copy of an edge, face or shell other than the one the part has under its
     * key.
     */
    StaleHandle = 12,
    /**
     * What the part records about which records use which differs from the records.
     */
    CacheIndex = 13,
    /**
     * A sheet holds a shell that is not a face shell with at least one face.
     */
    SheetShell = 14,
    /**
     * A sheet's faces do not all join through edges they share.
     */
    DisconnectedSheet = 15,
    /**
     * A wireframe holds a shell that is not a wire or point shell.
     */
    WireframeShell = 16,
    /**
     * A face's mark leaves the face, meets its loops or another of its marks other than at its
     * ends, runs along one of its edges, or is held for a face the part does not have.
     */
    Mark = 17,
}

/**
 * Which side of a plane `Part.split` keeps.
 */
export enum Keep {
    Above = 0,
    Below = 1,
    Both = 2,
}

/**
 * Where a spline's knots go.
 */
export enum Knots {
    AtParameters = 0,
    Averaged = 1,
}

/**
 * A rotation then a translation, which moves locations, parts, sketches, planes and axes.
 */
export class Location {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * Turns about the axis by the angle in degrees.
     */
    static about(axis: Axis, angle: number): Location;
    /**
     * Locations on a grid in the xy plane, centred on the origin, running along y for each x in
     * turn.
     */
    static grid(x_spacing: number, y_spacing: number, x_count: number, y_count: number): LocationList;
    inverse(): Location;
    /**
     * The rotation's matrix, by rows; in JavaScript one flat array of nine.
     */
    matrix(): Float64Array;
    /**
     * Moves by `other`, then by this.
     */
    mul(other: Location): Location;
    point(p: Float64Array): Float64Array;
    /**
     * Locations on a circle about z, from `start_angle` over `angular_range` degrees, each
     * turned to face out from the centre where `rotate`.
     */
    static polar(radius: number, count: number, start_angle?: number | null, angular_range?: number | null, rotate?: boolean | null): LocationList;
    position(): Float64Array;
    /**
     * Turns by `x` degrees about the x axis, then `y` about the turned y axis, then `z` about the
     * turned z axis.
     */
    static rotation(x: number, y: number, z: number): Location;
    static translation(x: number, y: number, z: number): Location;
    vector(v: Float64Array): Float64Array;
    static readonly IDENTITY: Location;
}

/**
 * r" A list of the class, filled by `push`, which leaves each value usable.
 */
export class LocationList {
    free(): void;
    [Symbol.dispose](): void;
    get(index: number): Location | undefined;
    constructor();
    /**
     * r" Adds a copy of `item`, which stays usable.
     */
    push(item: Location): void;
    to_array(): Location[];
    readonly length: number;
}

/**
 * A curve on a face that bounds nothing: it is in none of the face's loops, so the face's area,
 * mass, mesh and edges do not include it. A mark is named by its face and its place in the
 * face's marks, which an operation on the part may change. Two marks are equal when they have
 * the same face and place.
 */
export class Mark {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The start and end; in JavaScript, one flat array of six.
     */
    ends(part: Part): Float64Array;
    /**
     * r" Whether the two are the same, however they were found.
     */
    equals(other: Mark): boolean;
    /**
     * The face the mark is on.
     */
    face(): Face;
    /**
     * Its id, such as `Mark(Face(3v1), 0)`: its face's id and its place in the face's marks.
     */
    id(): string;
    /**
     * Its place in the face's marks.
     */
    index(): number;
    /**
     * Whether it ends where it starts, within its tolerance, as a circle drawn on a face does.
     */
    is_closed(part: Part): boolean;
    /**
     * The point `t` of the way along the mark's parameter, from 0 at its start to 1 at its end.
     */
    point_at(part: Part, t: number): Float64Array;
}

/**
 * Triangles of a part's faces. Each call of `points`, `triangles`, `faces` or `open_edges`
 * gives a new list, so keep the list to use it many times.
 */
export class Mesh {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * How far the triangles may be from the faces, where a bound was found.
     */
    deviation(): number | undefined;
    /**
     * The id of each triangle's face.
     */
    faces(): string[];
    /**
     * What keeps the mesh from being a closed surface: none where it is one.
     */
    issues(): MeshIssue[];
    /**
     * The sides of triangles, as two point indices each, that leave the mesh open; in
     * JavaScript, one flat array.
     */
    open_edges(): Uint32Array;
    /**
     * In JavaScript, one flat array of x, y and z.
     */
    points(): Float64Array;
    /**
     * Three point indices each; in JavaScript, one flat array.
     */
    triangles(): Uint32Array;
}

/**
 * Something that keeps a mesh from being a closed surface, where it is, the faces whose
 * triangles it is in, and the edge it is on where it is on one.
 */
export class MeshIssue {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    edges(): string[];
    faces(): string[];
    kind(): MeshIssueKind;
    message(): string;
    position(): Float64Array | undefined;
}

/**
 * What kind of defect a `MeshIssue` is.
 */
export enum MeshIssueKind {
    /**
     * A triangle names a point the mesh does not have, or one point twice.
     */
    BadTriangle = 0,
    /**
     * A point has a coordinate that is not a finite number.
     */
    NotFinite = 1,
    /**
     * A triangle's corners lie on one line.
     */
    Collapsed = 2,
    /**
     * A side of a triangle is not used once each way.
     */
    Side = 3,
    /**
     * The triangles round a point form more than one fan.
     */
    Fans = 4,
    /**
     * A face could not be meshed, so it has no triangles.
     */
    FaceNotMeshed = 5,
    /**
     * A face could not take a point the faces beside it put on their edge, so the mesh has a gap
     * between them there.
     */
    PointNotJoined = 6,
    /**
     * Two points of the mesh are one point in single precision (`f32`), as STL and GLB files hold
     * them, so the mesh is not closed in such a file.
     */
    SamePointInF32 = 7,
}

/**
 * Which side of its outlines and holes `Sketch.outline` puts the band on; `Both` puts the width
 * on each side.
 */
export enum OutlineSide {
    Inside = 0,
    Outside = 1,
    Both = 2,
}

/**
 * A file a reply made, and the name the reply's JSON gives it, such as `parts/plate.step`.
 */
export class Output {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    bytes(): Uint8Array;
    /**
     * `step`, `stl`, `glb` or `png`.
     */
    kind(): string;
    name(): string;
}

/**
 * A solid with its name and the record of the operation that produced it.
 */
export class Part {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * Adds the parts of the curves of `chain` that lie inside `face` to it as marks, and returns
     * them. The curves must lie on the face's surface. A curve is split where it crosses the
     * face's loops or its other marks, which are split there too; parts outside the face or along
     * its edges or other marks are left out. A chain with no part inside the face raises
     * `InvalidArgumentError`.
     */
    add_mark(face: Face, chain: Chain): Mark[];
    /**
     * The same as `add_mark`, with the closed curves of `sketch`, such as a circle drawn on a
     * face.
     */
    add_mark_sketch(face: Face, sketch: Sketch): Mark[];
    /**
     * Moved so that its box is placed against the origin as asked, along x, y and z.
     */
    align(x?: Align | null, y?: Align | null, z?: Align | null): void;
    area(): number;
    /**
     * The bodies of this part in ascending body-key order.
     */
    bodies(): Body[];
    body(id: string): Body;
    bounding_box(): BoundingBox;
    /**
     * The centre of mass.
     */
    centre(): Float64Array;
    /**
     * The edges bevelled `distance` back along each face: lines between planes and chains of
     * lines and arcs on a plane. Use `chamfer_offsets` for other pairs of faces and sheets.
     */
    chamfer(edges: EdgeList, distance: number): void;
    /**
     * Each edge bevelled back along each face by a distance that follows a B-spline law along it,
     * with `knots` and control `distances` taken as `fillet_law` takes its radii. Equal distances
     * bevel the edges as `chamfer` does; otherwise each edge must be a line between two planes
     * whose end faces are square to it, ending at vertices of three planes no other edge shares.
     */
    chamfer_law(edges: EdgeList, knots: Float64Array, distances: Float64Array): void;
    /**
     * The edges bevelled by a face `first` from `reference` and `second` from each edge's other
     * face, measured along each face's normal, on edges between faces of any kind that `fillet`
     * rounds. Two different distances need a reference face each edge bounds.
     */
    chamfer_offsets(edges: EdgeList, first: number, second: number, reference?: Face): void;
    /**
     * The edges bevelled back `first` along `reference` and `second` along each edge's other
     * face, which must bound `reference`.
     */
    chamfer_two_distances(edges: EdgeList, first: number, second: number, reference: Face): void;
    /**
     * `mesh` where the mesh is a closed surface, with points that are one in single precision
     * joined so that it is closed in an STL or GLB file too; otherwise an error naming its issues'
     * faces and edges.
     */
    closed_mesh(chord: number, angle: number): Mesh;
    colour(): Float64Array | undefined;
    /**
     * A cone along z, centred on the origin.
     */
    static cone(bottom_radius: number, top_radius: number, height: number, at?: Location): Part;
    /**
     * Whether every face's integrals agreed before halving ran out or stopped lowering their
     * errors.
     */
    converged(): boolean;
    /**
     * The part's faces that `op` with `tool` keeps, cut where `tool`'s faces cross them, as
     * sheets in place of its solids, without `tool`'s faces. Returns the sheets; none where `op`
     * keeps no face of the part, which leaves it empty. No part of a face of `tool` is kept, where
     * `op` joins it with one of the part's faces too.
     */
    cookie_cut(tool: Part, op: Combine): Sheet[];
    /**
     * A hole with a counterbore of `bore_radius`, `bore_depth` deep, at each location.
     */
    counter_bore_hole(locations: LocationList, radius: number, bore_radius: number, bore_depth: number, depth?: number | null): void;
    /**
     * A hole with a countersink of `sink_radius`, its sides `angle` degrees apart, at each
     * location.
     */
    counter_sink_hole(locations: LocationList, radius: number, sink_radius: number, depth?: number | null, angle?: number | null): void;
    /**
     * A box of the given sizes along x, y and z, centred on the origin.
     */
    static cuboid(length: number, width: number, height: number, at?: Location): Part;
    cut(other: Part): void;
    cut_all(others: PartList): void;
    /**
     * The area inside this part's sheets and outside `other`'s, in one plane.
     */
    cut_sheets(other: Part): void;
    /**
     * A cylinder along z, centred on the origin.
     */
    static cylinder(radius: number, height: number, at?: Location): Part;
    /**
     * Where `other` differs from this part: what is removed (in this part, not `other`), added
     * (in `other`, not this part) and common to both. `method="auto"` takes the exact Booleans
     * where their results pass the kernel's checks and their volumes add up, and otherwise the
     * Booleans of the parts' meshes; `"exact"` or `"mesh"` takes just one. `chord` defaults to a
     * thousandth of the larger part's box diagonal, from 0.001 to 0.25.
     */
    diff(other: Part, chord?: number | null, angle?: number | null, method?: string | null): Diff;
    /**
     * Cuts the tools from a fork of the first part.
     */
    static difference(first: Part, tools: PartList): Part;
    /**
     * An independent difference at the supplied placements, without editing either input.
     */
    difference_at(location: Location, other: Part, other_location: Location): Part;
    /**
     * The nearest points of the two parts, the faces they are on and the distance between them,
     * measured on the faces.
     */
    distance_to(other: Part): Distance;
    /**
     * The faces turned by `angle` degrees about where they meet the neutral plane. Planes turn,
     * and cylinders along the plane's normal become cones; the faces next to them must meet them
     * in lines and circles.
     */
    draft(faces: FaceList, neutral: Plane, angle: number): void;
    edge(id: string): Edge;
    edges(): EdgeList;
    exclusive_or(other: Part): void;
    /**
     * A new part of this part with the faces, edges and vertices swept `distance` along
     * `direction` beside it: each face a solid, each edge a sheet and each vertex a wireframe
     * line. Each face's solid is a piece of its own, split where it overlaps another's or this
     * part's, as `pieces` splits two parts; a face of a sheet becomes what it sweeps. A face moved
     * along its plane sweeps a sheet in it, and an edge moved along its line a longer line. An
     * edge of a face swept, and a vertex of a face or edge swept, add nothing. Faces must be
     * planar, and edges lines or arcs. This part does not change.
     */
    extrude_entities(faces: FaceList, edges: EdgeList, vertices: VertexList, direction: Float64Array, distance: number): Pieces;
    /**
     * The face with this id, such as `"Face(3v1)"`.
     */
    face(id: string): Face;
    faces(): FaceList;
    /**
     * Analyze this part's holes, thin walls and other recognized features.
     * Positive finite `chord` (mm) and `angle` (degrees) control mesh preparation.
     */
    features(chord?: number | null, angle?: number | null): Features;
    /**
     * The edges rounded to `radius`, convex or concave. Supported: lines between planes, at
     * vertices of three edges whose faces are planes; whole circles between a plane and a cylinder
     * or cone about the circle's axis; and chains of lines and arcs that meet tangentially on a
     * plane, as round an extruded rounded rectangle; and other edges between faces of any kind
     * (ellipses, splines, where two cylinders meet), alone or in chains through vertices where the
     * faces beside them meet smoothly, corners of two or three of them, ends at vertices of more
     * faces or where a face runs on smoothly, convex and concave edges meeting at a vertex (the
     * concave ones first), and edges of sheets; seams are left as they are. Not supported: a
     * radius larger than a chain's arc's, which would reach past its axis; one equal to it closes
     * the corner with a sphere. A whole circle's fillet must not reach its axis. Raises
     * `UnsupportedError` for those; try `fillet_cut` then.
     */
    fillet(edges: EdgeList, radius: number): void;
    /**
     * A new part holding, as sheets, the fillet of `radius` between face `a` of `first` and face
     * `b` of `second`: the face a ball makes while it is on the given sides of the faces and
     * touches both inside their bounds. `Flat` gives the straight section between the ball's
     * contacts. `arc` picks the arc of a circular section: `Mirror` reflects the ball's arc about
     * the line between the contacts, giving a groove, and `Complement` takes the longer arc. The
     * faces are not changed.
     */
    static fillet_between(first: Part, a: Face, second: Part, b: Face, radius: number, side_a?: FilletSide | null, side_b?: FilletSide | null, section?: FilletSection | null, arc?: FilletArc | null): Part;
    /**
     * The edges rounded to `radius` by cutting or adding Boolean tools; `fillet` blends faces and
     * never retries this strategy. Supported: lines and arcs, convex ones alone or in chains that
     * meet at sharp corners, and concave ones that meet no other chosen edge. Not supported: more
     * than two blends at a vertex, concave blends meeting at a vertex, and convex and concave
     * edges in one call.
     */
    fillet_cut(edges: EdgeList, radius: number): void;
    /**
     * Each edge rounded by a radius that follows a B-spline law along it: `radii` are the law's
     * control values over the clamped `knots`, of degree 1 to 3, whose first knot is at the
     * edge's start, the first of `Edge.ends`, and last at its end, in proportion to length
     * between. Equal radii round the edges as `fillet` does; otherwise each edge must be a line
     * between two planes, ending at vertices of three planes no other edge shares.
     */
    fillet_law(edges: EdgeList, knots: Float64Array, radii: Float64Array): void;
    /**
     * Each edge rounded by a radius that changes linearly from `start_radius` at the edge's
     * start, the first of `Edge.ends`, to `end_radius` at its end. Equal radii round the edges as
     * `fillet` does; with different radii each edge must be a line between two planes, ending at
     * vertices of three planes no other edge shares.
     */
    fillet_varying(edges: EdgeList, start_radius: number, end_radius: number): void;
    /**
     * Returns an independently editable part from the current version.
     */
    fork(): Part;
    fuse(other: Part): void;
    fuse_all(others: PartList): void;
    /**
     * The area inside either part's sheets, as sheets in their plane. Every face of both parts'
     * sheets must lie in one plane. The part's solids are kept as they are.
     */
    fuse_sheets(other: Part): void;
    /**
     * The same shape with faces on one surface, and edges along one curve, joined, and seams
     * taken out, as an imported part often needs before other operations accept it.
     */
    heal(): void;
    /**
     * A hole of `radius` at each location, along its -z, `depth` deep or through the part.
     */
    hole(locations: LocationList, radius: number, depth?: number | null): void;
    /**
     * The part with its faces cut where `other`'s faces cross them, and along `other`'s edges
     * that lie on them, keeping every piece; its volume does not change, nor does `other`. Returns
     * the new edges and the pieces of the faces cut, to select from. `heal` joins the pieces again.
     * Either part may hold sheets. A wire in either part raises `UnsupportedError`. A cut that
     * ends inside a face, such as along a sheet's edge, becomes a mark there.
     */
    imprint(other: Part): Imprinted;
    intersect(other: Part): void;
    /**
     * The area inside both parts' sheets, in one plane.
     */
    intersect_sheets(other: Part): void;
    /**
     * Intersects two parts in an independent stream.
     */
    static intersection(first: Part, second: Part): Part;
    /**
     * An independent intersection at the supplied placements, without editing either input.
     */
    intersection_at(location: Location, other: Part, other_location: Location): Part;
    is_valid(): boolean;
    /**
     * The solid joining the sketches, one region each, in order. Their outlines are matched at
     * equal shares of their lengths, or, where `match_curves`, curve to curve, so that lines are
     * ruled to lines and arcs to arcs: then every sketch needs as many curves. Through more than
     * two sketches the sides follow a smooth spline, or where `ruled` are ruled from each sketch
     * to the next, with edges at the sketches between.
     */
    static loft(sections: SketchList, match_curves?: boolean | null, ruled?: boolean | null): Part;
    /**
     * The side faces of `loft` without its caps, as one sheet.
     */
    static loft_open(sections: SketchList, match_curves?: boolean | null): Part;
    /**
     * The sheet through the chains in order, matched end to end; each chain after the first runs
     * the way that puts its ends nearer the one before's.
     */
    static loft_open_chains(sections: ChainList, match_curves?: boolean | null): Part;
    /**
     * Every mark of the part, grouped by face. A mark is a curve on a face that bounds
     * nothing; operations carry marks along with their faces.
     */
    marks(): Mark[];
    /**
     * Each face of this part and of `other`, in the same place, sorted by how it is in the other:
     * faces on one surface, within `tolerance` mm or their own tolerances, are the same. Groups of
     * faces come first, then this part's faces alone, then `other`'s. The tolerance is a number of
     * millimetres above zero or a `Tolerance`; by default it is golf's base tolerance, or more for
     * a very large model.
     */
    match_faces(other: Part, tolerance?: number | Tolerance): FaceMatch[];
    /**
     * Triangles within `chord` of the faces, each side turning by at most `angle` degrees. A face
     * that cannot be meshed has no triangles, and `issues` lists it.
     */
    mesh(chord: number, angle: number): Mesh;
    mirror_by(plane: Plane): void;
    move_by(location: Location): void;
    name(): string | undefined;
    num_edges(): number;
    num_faces(): number;
    /**
     * How many sheets the part holds: connected face shells, open or closed, with no inside.
     */
    num_sheets(): number;
    /**
     * How many solids the part is: its shells that face out, each with any voids inside it.
     */
    num_solids(): number;
    num_vertices(): number;
    /**
     * How many wireframes the part holds: wires and lone points.
     */
    num_wireframes(): number;
    /**
     * Every face moved out by `distance`, in where it is negative, the edges it opens rounded.
     * Supported: faces that are planes, cylinders, cones, spheres, tori or turned arcs, with edges
     * that are lines and circles, at vertices of three faces, or of more where the moved faces
     * still meet in one point and the move rounds no edge there. Not supported: other edges, loft
     * and sweep faces, and other vertices of more than three faces. Each sheet moves `distance`
     * along its normals and stays a sheet, as `thicken` moves it.
     */
    offset(distance: number): void;
    /**
     * Every face moved out by `distance`, in where it is negative, with each edge and corner where
     * the moved faces, extended, meet, so that a box stays a box. Supported faces and edges are as
     * for `offset`; a corner of more than three faces is supported where its moved faces still
     * meet in one point. Refused: a face moved to nothing or past a neighbour, and a sheet crease
     * whose faces move apart.
     */
    offset_sharp(distance: number): void;
    /**
     * The intersection where kernel checks pass, otherwise the meshes' intersection, as a `Clash`.
     * Default chord is 3e-5 of the larger box diagonal, clamped to 0.001–0.05 mm.
     */
    overlap(other: Part, chord?: number | null): Clash;
    /**
     * The part's complete stream slot and version, used to qualify record sources.
     */
    part_key(): string;
    /**
     * A new part of this part less `other`, what they share, and `other` less this part, each a
     * solid of its own, with the pairs of their faces that lie on each other. Neither input
     * changes. Where `other` holds only sheets, the pieces are this part's solids cut by them, as
     * `split_by` cuts them, and `sheets()` the parts of the sheets outside this part; what
     * `split_by` refuses raises `UnsupportedError`. Sheets in this part raise `UnsupportedError`.
     */
    pieces(other: Part): Pieces;
    /**
     * A copy at each location.
     */
    placed_at(locations: LocationList): Part[];
    /**
     * The part with each face split where the placed sketch's curves, projected along the normal
     * of the sketch's plane either way, land on it first, keeping every piece; a sheet stays one
     * sheet and a solid stays closed. A projection that lands on no face raises
     * `InvalidArgumentError`; one that ends inside a face becomes a mark there.
     */
    project(sketch: Sketch): void;
    /**
     * The accepted operation's made, changed and removed entities and qualified sources.
     * None where no operation report is attached.
     */
    record(): Record | undefined;
    /**
     * The part without the feature `faces` make, such as a hole, boss or pocket: each face beside
     * it closes over where it was. The faces must meet the rest of the part only along whole inner
     * loops of the faces beside them, as a hole's or a boss's do.
     */
    remove_faces(faces: FaceList): void;
    /**
     * The same as `extrude_entities`, with each turned `angle` degrees about `axis`, anticlockwise
     * looking against it: all the way round for 360 or more. A vertex sweeps an arc, or stays a
     * point on the axis. A face turned about its normal sweeps a sheet in its plane, and an edge
     * skew to the axis part of a hyperboloid. An arc across an axis through its centre, turned
     * more than 180 degrees, is refused as unsupported.
     */
    revolve_entities(faces: FaceList, edges: EdgeList, vertices: VertexList, axis: Axis, angle: number): Pieces;
    /**
     * A new part, this one scaled by `factor` about the origin. Planes, cylinders, cones,
     * spheres, tori and NURBS surfaces scale; a part with other surfaces, such as lofts, sweeps
     * and extruded or turned splines, raises `UnsupportedError`.
     */
    scaled(factor: number): Part;
    /**
     * Sets or clears the part's colour.
     */
    set_colour(colour?: Float64Array | null): void;
    /**
     * Sets or clears the face's own colour. The record lists the face under its unchanged id.
     */
    set_face_colour(face: Face, colour?: Float64Array | null): void;
    set_name(name: string): void;
    /**
     * A new part of the sheets that every face of the parts sews into, edges and vertices within
     * `tolerance` of each other made one. An edge on one face is first split at each vertex
     * within `tolerance` of a point inside it. Each set of joined faces is one sheet, facing one
     * way, and a closed sheet faces out. The tolerance is a number of millimetres above zero or a
     * `Tolerance`; by default golf picks it.
     */
    static sew(parts: PartList, tolerance?: number | Tolerance): Part;
    /**
     * The same as `sew`, where two vertices join only if one of them is in `vertices`, and two
     * edges only if one of them is in `edges`; a vertex or edge that joins a listed one is listed
     * from then on. Only an edge in `edges` is split at a vertex on it. Listing every vertex and
     * edge of the parts is `sew`. Each vertex and edge must
     * be of one of the parts.
     */
    static sew_limited(parts: PartList, tolerance: number | Tolerance, vertices: VertexList, edges: EdgeList): Part;
    /**
     * The same as `sew`, splitting edges at vertices as it does, with each sheet made a solid.
     * Where a sheet is open, the error is `Opened`, holding the result with its open sheets.
     */
    static sew_solid(parts: PartList, tolerance?: number | Tolerance): Part;
    sheet(id: string): Sheet;
    /**
     * The sheets of this part in ascending key order.
     */
    sheets(): Sheet[];
    /**
     * Hollowed to walls `thickness` thick, open at the faces given. It moves faces as `offset`
     * does, with the same limits, and an opening may not be tangent to a wall.
     * With openings, only their solid owners are shelled. Without openings, every solid is
     * shelled. Sheets stay unchanged. Any failure rolls back the entire edit.
     */
    shell(thickness: number, openings: FaceList): void;
    /**
     * Walled outside its faces by walls `thickness` thick, open at the faces given, so that the
     * solid becomes the cavity. The wall is the part's outward offset, with the edges it opens
     * rounded. As for `offset`, the faces must be planes, cylinders, cones, spheres, tori or
     * turned arcs, with edges that are lines and circles, at vertices of three faces, or of more
     * where the moved faces still meet in one point and the wall rounds no edge there.
     * Selection, sheets and rollback are as for `shell`.
     */
    shell_outward(thickness: number, openings: FaceList): void;
    /**
     * Walled outside its faces by walls `thickness` thick, open at the faces given, so that the
     * solid becomes the cavity. The wall's outside is the part's `offset_sharp`, with its limits:
     * its edges and corners stay sharp. Selection, sheets and rollback are as for `shell`.
     */
    shell_outward_sharp(thickness: number, openings: FaceList): void;
    /**
     * The solid through closed loops of paths in space, in order, matched and joined as `loft`
     * matches and joins sketches. A section's paths may close several loops, the largest the
     * outer one and the rest holes; sections of one open run each give an uncapped sheet. Where
     * `capped`, each end is closed by a plane where its paths lie in one, and otherwise by an
     * exact NURBS surface: the ruled surface between two paths,
     * or a Coons patch of one path's quarters, of three paths, or of more with the paths between
     * the four sharpest corners as its sides; a cap whose surface may fold is refused. Without
     * caps the sides are one sheet.
     */
    static skin(sections: PathLoopList, match_curves?: boolean | null, ruled?: boolean | null, capped?: boolean | null): Part;
    /**
     * Each solid as a part of its own, with the voids inside it, keeping the part's ids and name.
     */
    solids(): Part[];
    static sphere(radius: number, at?: Location): Part;
    /**
     * The part's solids cut by the plane, keeping the side asked for; `Keep.Both` keeps each side
     * as a solid of its own in the one part. Sheets and wires stay as they are.
     */
    split(plane: Plane, keep: Keep): void;
    /**
     * The part's solids cut by `tool`'s sheets, keeping the side asked for, `Keep.Above` being
     * the side the sheets' faces point to; `Keep.Both` keeps each side as solids of their own.
     * Sheets that stop inside a solid, only touch it or lie along one of its faces, and solids or
     * wires in `tool`, and a tool that cuts no solid, raise `UnsupportedError`. With `Keep.Above`
     * or `Keep.Below`, so does a solid between two sheets that face the same way, which is on both
     * sides of the tool; `Keep.Both` takes it. A solid the sheets do not cut takes the side of the
     * tool face whose surface, extended past the face's edges, is nearest it. Sheets and wires in
     * the part stay as they are.
     */
    split_by(tool: Part, keep: Keep): void;
    /**
     * The part with `face` split along the curves of `sketch` where they are inside it, keeping
     * every piece; a sheet stays one sheet and a solid stays closed. The curves must lie on the
     * face's surface; their parts outside the face or along its edges are left out. A curve, or
     * the part of one, that does not reach the face's edges at both ends becomes a mark: a curve
     * on the face that bounds nothing. Returns the marks made, so a split that cut nothing off is
     * seen.
     */
    split_face(face: Face, sketch: Sketch): Mark[];
    /**
     * Each sheet replaced by a solid between it and its faces moved `distance` along their
     * normals, against them where negative. Solids stay as they are. At a crease the moved faces
     * are rounded where they move apart and trimmed where they move into each other. Supported:
     * boundary edges that are lines or circles on planes, cylinders or cones, or any edges on
     * planes, and creases that are lines or circles. Not supported: a corner where a crease that
     * opens meets one that closes. A part with no sheets is refused.
     */
    thicken(distance: number): void;
    /**
     * A torus about z.
     */
    static torus(major_radius: number, minor_radius: number, at?: Location): Part;
    /**
     * Joins the parts in an independent stream. One part gives a fork.
     */
    static union(parts: PartList): Part;
    /**
     * What is wrong with the part: none for a valid part.
     */
    validate(): Issue[];
    vertex(id: string): Vertex;
    vertices(): VertexList;
    volume(): number;
    wireframe(id: string): Wireframe;
    /**
     * The wireframes of this part in ascending key order.
     */
    wireframes(): Wireframe[];
}

export class PartList {
    free(): void;
    [Symbol.dispose](): void;
    /**
     * r" A new editable fork of the part at this position.
     */
    get(index: number): Part | undefined;
    constructor();
    /**
     * r" Keeps this version of the part.
     */
    push(part: Part): void;
    /**
     * r" A new editable fork of each part.
     */
    to_array(): Part[];
    readonly length: number;
}

/**
 * Lines, arcs, a helix or a spline, end to end: what a sketch is swept along.
 */
export class Path {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The arc about the axis through `centre` along `axis`, from `start`, turning by `angle`
     * degrees.
     */
    static arc(centre: Float64Array, axis: Float64Array, start: Float64Array, angle: number): Path;
    static arc_through(a: Float64Array, b: Float64Array, c: Float64Array): Path;
    end(): Float64Array | undefined;
    /**
     * The helix about the axis through `centre` along `direction`, `radius` from it, rising
     * `pitch` each turn to `height`.
     */
    static helix(pitch: number, height: number, radius: number, centre?: Float64Array | null, direction?: Float64Array | null): Path;
    /**
     * The helix about `axis` of `radius`, rising `pitch` each turn to `height`, starting from
     * the axis's origin towards `start`.
     */
    static helix_about(axis: Axis, start: Float64Array, radius: number, pitch: number, height: number): Path;
    /**
     * The helix of `radius` rising `pitch` each turn to `height`, about the z axis from
     * `(radius, 0, 0)` turning anticlockwise, then moved by `placement`.
     */
    static helix_placed(radius: number, pitch: number, height: number, placement: Location): Path;
    /**
     * The helix of `helix` whose distance from the axis changes linearly with the angle, from
     * `start_radius` at its start to `end_radius` at its end.
     */
    static helix_tapered(pitch: number, height: number, start_radius: number, end_radius: number, centre?: Float64Array | null, direction?: Float64Array | null): Path;
    /**
     * The helix of `helix_about` whose distance from the axis changes linearly with the angle,
     * from `start_radius` at its start to `end_radius` at `height`.
     */
    static helix_tapered_about(axis: Axis, start: Float64Array, start_radius: number, end_radius: number, pitch: number, height: number): Path;
    /**
     * The helix of `helix_placed` whose distance from its axis changes linearly with the angle,
     * from `start_radius` at its start to `end_radius` at `height`.
     */
    static helix_tapered_placed(start_radius: number, end_radius: number, pitch: number, height: number, placement: Location): Path;
    static line(start: Float64Array, end: Float64Array): Path;
    /**
     * The NURBS curve of `degree` through the control `points`, with `weights` where it is
     * rational, over the whole clamped knot vector `knots`: as many knots as points and `degree`
     * and one more.
     */
    static nurbs(degree: number, points: Float64Array, weights: Float64Array | null | undefined, knots: Float64Array): Path;
    static polyline(points: Float64Array): Path;
    /**
     * The spline through the points in order, leaving the first and reaching the last along the
     * two tangents where given.
     */
    static spline(points: Float64Array, tangents?: Float64Array | null): Path;
    /**
     * The spline the builder describes.
     */
    static spline_from(builder: PathSplineBuilder): Path;
    start(): Float64Array | undefined;
    start_direction(): Float64Array | undefined;
    /**
     * This path, then `next` from where this one ends.
     */
    then(next: Path): Path;
}

/**
 * r" A list of the class, filled by `push`, which leaves each value usable.
 */
export class PathList {
    free(): void;
    [Symbol.dispose](): void;
    get(index: number): Path | undefined;
    constructor();
    /**
     * r" Adds a copy of `item`, which stays usable.
     */
    push(item: Path): void;
    to_array(): Path[];
    readonly length: number;
}

/**
 * Paths end to end round a closed loop, each run either way along: a section of `Part.skin`.
 */
export class PathLoop {
    free(): void;
    [Symbol.dispose](): void;
    constructor(paths: PathList);
}

/**
 * r" A list of the class, filled by `push`, which leaves each value usable.
 */
export class PathLoopList {
    free(): void;
    [Symbol.dispose](): void;
    get(index: number): PathLoop | undefined;
    constructor();
    /**
     * r" Adds a copy of `item`, which stays usable.
     */
    push(item: PathLoop): void;
    to_array(): PathLoop[];
    readonly length: number;
}

/**
 * The points and settings of a spline through points. It starts cubic, with chord-length
 * parameters, knots at the parameters and free ends; each setting gives a new builder.
 */
export class PathSplineBuilder {
    free(): void;
    [Symbol.dispose](): void;
    degree(degree: number): PathSplineBuilder;
    end(condition: EndCondition): PathSplineBuilder;
    knots(knots: Knots): PathSplineBuilder;
    constructor();
    /**
     * The parameter of each point: those given, or else spaced from the first at zero.
     */
    parameters(): Float64Array;
    point(point: Float64Array): PathSplineBuilder;
    /**
     * Adds `point` at `parameter`. Either every point has a parameter or none has.
     */
    point_at(point: Float64Array, parameter: number): PathSplineBuilder;
    points(points: Float64Array): PathSplineBuilder;
    spacing(spacing: Spacing): PathSplineBuilder;
    start(condition: EndCondition): PathSplineBuilder;
}

/**
 * One solid of `Pieces` and the parts it lies inside.
 */
export class Piece {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    body(): Body;
    /**
     * Whether the piece lies inside the part `pieces` was called on.
     */
    in_target(): boolean;
    /**
     * Whether the piece lies inside the other part.
     */
    in_tool(): boolean;
}

/**
 * Two parts as the solids of one part: the first less the second, what they share, and the
 * second less the first, with the pairs of their faces that lie on each other.
 */
export class Pieces {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The part holding every piece as a solid of its own: a new fork on each call, to edit, whose
     * entities the pieces' bodies and shared faces name until it is edited.
     */
    part(): Part;
    /**
     * Each piece in that order, the empty ones left out.
     */
    pieces(): Piece[];
    /**
     * The pairs of faces of different pieces on one surface, facing opposite ways, over the same
     * area.
     */
    shared(): SharedFaces[];
    /**
     * Where the other part holds only sheets, the parts of its sheets outside the part `pieces`
     * was called on, as sheets of `part()`; otherwise none.
     */
    sheets(): Sheet[];
}

/**
 * A plane: an origin, and x and z directions, z its normal.
 */
export class Plane {
    free(): void;
    [Symbol.dispose](): void;
    static from_location(location: Location): Plane;
    location(): Location;
    moved(location: Location): Plane;
    /**
     * Moved by the location given in the plane's own coordinates.
     */
    moved_local(location: Location): Plane;
    constructor(origin?: Float64Array | null, x_dir?: Float64Array | null, z_dir?: Float64Array | null);
    /**
     * Moved along its normal by the distance.
     */
    offset(distance: number): Plane;
    origin(): Float64Array;
    to_local(p: Float64Array): Float64Array;
    to_world(p: Float64Array): Float64Array;
    x_dir(): Float64Array;
    y_dir(): Float64Array;
    z_dir(): Float64Array;
    static readonly BACK: Plane;
    static readonly BOTTOM: Plane;
    static readonly FRONT: Plane;
    static readonly LEFT: Plane;
    static readonly RIGHT: Plane;
    static readonly TOP: Plane;
    static readonly XY: Plane;
    static readonly XZ: Plane;
    static readonly YX: Plane;
    static readonly YZ: Plane;
    static readonly ZX: Plane;
    static readonly ZY: Plane;
}

export class Pocket {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    faces(): string[];
    floors(): string[];
    region(): number;
    up(): Float64Array;
}

/**
 * What an operation made, changed and removed, by entity id.
 */
export class Record {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    changed(): string[];
    /**
     * How many marks each face of `dropped_marks` lost.
     */
    dropped_mark_counts(): Float64Array;
    /**
     * The faces of the parts operated on whose marks the operation left out: those of a face
     * removed or rebuilt on another surface, and those now part of a boundary. How many each
     * lost is in `dropped_mark_counts`, in the same order.
     */
    dropped_marks(): RecordSource[];
    made(): string[];
    removed(): string[];
    /**
     * Where each made or changed entity came from.
     */
    sources(): RecordSource[];
    /**
     * The target bodies that contributed to each Boolean result body.
     */
    target_bodies(): RecordSource[];
    /**
     * The tool bodies that contributed to each Boolean result body.
     */
    tool_bodies(): RecordSource[];
}

/**
 * A made or changed entity, its source part version, and the source entity.
 */
export class RecordSource {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    entity(): string;
    /**
     * The entity it came from, in its source part version.
     */
    from_entity(): string;
    /**
     * The source part's complete stream slot and version.
     */
    part(): string;
}

/**
 * A face of a mesh region's part and the faces of the two parts it lies on.
 */
export class RegionFace {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    face(): string;
    /**
     * Source face ids in key order: the first operand's for 0, the second's for 1.
     */
    sources(part: number): string[];
}

/**
 * A reply: its JSON, `{"ok": ...}` or `{"error": ...}`, and the files it made, each named in the
 * JSON.
 */
export class Reply {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    is_ok(): boolean;
    json(): string;
    outputs(): Output[];
}

/**
 * The parts one run of a script showed.
 */
export class Run {
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The names of the parts shown, in order.
     */
    names(): string[];
    constructor();
    /**
     * Sets the display options for this run from JSON. A later call replaces the earlier one.
     */
    set_display(display_json: string): void;
    /**
     * Marks a part as an output, with a name, a colour, a group to put it in when written
     * together, and the numbers of solids and sheets it should have. Without a name it takes the
     * part's own name, else `part`, `part_2` and so on. A part shown twice, or two parts with one
     * name, is an error.
     */
    show(part: Part, name?: string | null, colour?: Float64Array | null, group?: string | null, solids?: number | null, faint?: boolean | null, hidden?: boolean | null, highlight?: string[] | null, opaque?: boolean | null, sheets?: number | null): void;
    /**
     * Shows clash regions as `<name>[0]` and so on, grouped under `name`, defaulting to `clash`,
     * `clash_2`, and so on. An empty clash shows no part.
     */
    show_clash(clash: Clash, name?: string | null, colour?: Float64Array | null): void;
    /**
     * Marks each region of a diff as an output, in red where removed, green where added and the
     * usual colour where common, named `<name>/removed[0]` and so on. Without a name it is `diff`,
     * `diff_2` and so on.
     */
    show_diff(diff: Diff, name?: string | null): void;
    /**
     * Shows the group's parts in their nesting, under `name` or the group's own name.
     */
    show_group(group: Group, name?: string | null, colour?: Float64Array | null): void;
}

/**
 * The parts of the committed run of a script, and what is asked about them, in requests and
 * replies of JSON.
 */
export class Session {
    free(): void;
    [Symbol.dispose](): void;
    /**
     * Checks the run's parts: metrics, validation and STEP, with no preview. The session is
     * unchanged. `events` is called with each phase's name as it starts.
     */
    check_run(run: Run, events?: Function | null): Reply;
    /**
     * Makes the run's parts the session's, leaving the run empty.
     */
    commit(run: Run): void;
    /**
     * The names of the run's parts, and their transfer file, without checking them.
     */
    extras(run: Run): Reply;
    /**
     * A fork of the part shown as `name`: edits to it never change the session's part.
     */
    fork_part(name: string): Part;
    /**
     * Answers a request, as JSON with `method` and `params`: `inspect`, `features`, `validate`,
     * `contacts`, `export` or `describe`. It draws no images: `render` gets a bad-request reply.
     */
    handle(request: string, events?: Function | null): Reply;
    names(): string[];
    constructor();
    /**
     * Makes the run's parts the session's if the run has parts.
     */
    restore(run: Run, events?: Function | null): Reply;
    /**
     * A run that collects shown parts. Nothing it does changes the session.
     */
    start_run(): Run;
}

/**
 * Two faces of two pieces that lie on each other, facing opposite ways.
 */
export class SharedFaces {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The face of the piece listed first.
     */
    a(): Face;
    b(): Face;
}

export class SharpCorner {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    edges(): string[];
    faces(): string[];
    vertices(): string[];
}

/**
 * A sheet of a part: one connected face shell, open or closed, with no inside. Two sheets are
 * equal when they are the same entity of the same part.
 */
export class Sheet {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The sum of its faces' areas.
     */
    area(part: Part): number;
    bounding_box(part: Part): BoundingBox;
    colour(part: Part): Float64Array | undefined;
    /**
     * Its edges, each once.
     */
    edges(part: Part): EdgeList;
    /**
     * r" Whether the two are the same, however they were found.
     */
    equals(other: Sheet): boolean;
    /**
     * Its faces, in the order of its shell.
     */
    faces(part: Part): FaceList;
    /**
     * A new part holding copies of the faces, all of one part, as sheets: one for each set of
     * faces that join. The copies keep the faces' ids; the part is unchanged.
     */
    static from_faces(part: Part, faces: FaceList): Part;
    id(): string;
    /**
     * Replaces this sheet in its part with a solid, its free edges first sewn within
     * `tolerance` as `Part.sew` sews them, and returns the solid. Where the sheet does not close,
     * the error is `Opened`, holding the part as it was and this sheet; the part is unchanged.
     * The tolerance is a number of millimetres above zero or a `Tolerance`; by default golf picks
     * it.
     */
    into_solid(part: Part, tolerance?: number | Tolerance): Body;
    /**
     * Whether every edge of its faces is used twice, so that it has no free edges.
     */
    is_closed(part: Part): boolean;
    /**
     * Moves this sheet in its part and returns its revised handle.
     */
    move_by(part: Part, location: Location): Sheet;
    /**
     * Where it is placed in its part.
     */
    placement(part: Part): Location;
    /**
     * Trims this sheet along the placed sketch's curves, projected along the normal of the
     * sketch's plane either way, keeping the side joined to the face nearest `keep`. Returns the
     * one sheet kept, the piece containing that face: this one, revised.
     */
    trim(part: Part, sketch: Sketch, keep: Float64Array): Sheet[];
    /**
     * Its vertices, each once.
     */
    vertices(part: Part): VertexList;
}

/**
 * Closed regions in a plane, bounded by curves.
 */
export class Sketch {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * Moved so that its bounds are placed against the plane's origin as asked, along x and y.
     */
    aligned(x?: Align | null, y?: Align | null): Sketch;
    area(): number;
    /**
     * The box round the curves in the plane's coordinates: its lowest and highest corners.
     */
    bounds(): Float64Array;
    static circle(radius: number): Sketch;
    curves(): SketchCurveList;
    cut(other: Sketch): Sketch;
    cut_all(others: SketchList): Sketch;
    /**
     * The regions carried `distance` along the plane's normal.
     */
    extrude(distance: number): Part;
    extrude_along(direction: Float64Array, distance: number): Part;
    /**
     * The regions carried `distance` each way along the plane's normal.
     */
    extrude_both_ways(distance: number): Part;
    /**
     * The sides of `extrude` without its caps, as sheets: one for each loop of each region,
     * gathered into one part, not fused.
     */
    extrude_open(distance: number): Part;
    /**
     * Extruded with its sides turned in by `angle` degrees about the sketch's plane, out where
     * negative; holes widen where the outside narrows.
     */
    extrude_tapered(distance: number, angle: number): Part;
    /**
     * As `extrude_tapered`, with each corner the sides move apart at filled by a cone about the
     * sketch's normal with its apex at the corner, so each section is the sketch grown or shrunk
     * with round corners.
     */
    extrude_tapered_rounded(distance: number, angle: number): Part;
    /**
     * A sheet for each region: the face of the plane it bounds, with its holes. The sheets are
     * gathered into one part, not fused.
     */
    face(): Part;
    /**
     * Each corner of its loops, where the curves either side meet at an angle, rounded by an arc
     * of `radius` touching both.
     */
    fillet_corners(radius: number): Sketch;
    /**
     * The regions the curves bound.
     */
    static from_curves(curves: SketchCurveList): Sketch;
    fuse(other: Sketch): Sketch;
    fuse_all(others: SketchList): Sketch;
    intersect(other: Sketch): Sketch;
    moved(location: Location): Sketch;
    /**
     * Grown by `distance`, with arcs at its corners, or shrunk where `distance` is negative.
     */
    offset(distance: number): Sketch;
    /**
     * Grown by `distance`, or shrunk where it is negative, with the corners it moves away from
     * filled by `corners`: `Corners.Extend` runs a line on along each moved side to where the two
     * meet.
     */
    offset_with(distance: number, corners: Corners): Sketch;
    /**
     * The band `width` wide along its outlines and holes, on the side asked for, its edge moved
     * as `offset_with` moves it. Where the sketch shrunk by `width` leaves nothing, the band
     * inside is the whole sketch.
     */
    outline(width: number, side: OutlineSide, corners: Corners): Sketch;
    /**
     * A copy at each location, in the plane's coordinates, fused.
     */
    placed_at(locations: LocationList): Sketch;
    /**
     * The same regions, on another plane.
     */
    placed_on(plane: Plane): Sketch;
    plane(): Plane;
    static polygon(corners: Float64Array): Sketch;
    /**
     * A rectangle centred on the origin.
     */
    static rectangle(width: number, height: number): Sketch;
    /**
     * The polygon of `sides` sides with its corners `radius` from the origin.
     */
    static regular_polygon(radius: number, sides: number): Sketch;
    /**
     * The regions turned about the axis by `angle` degrees.
     */
    revolve(axis: Axis, angle?: number | null): Part;
    /**
     * The regions turned by `angle` degrees about an axis anywhere, as drawn on the XY plane
     * with x out from the axis towards `start` and y along the axis.
     */
    revolve_about(axis: Axis, start: Float64Array, angle?: number | null): Part;
    /**
     * The faces of `revolve` other than the regions at the start and end of the turn, as sheets
     * gathered into one part. All the way round, a region's sheets are closed.
     */
    revolve_open(axis: Axis, angle?: number | null): Part;
    /**
     * Turned about the plane's origin by `angle` degrees.
     */
    rotated(angle: number): Sketch;
    static rounded_rectangle(width: number, height: number, radius: number): Sketch;
    /**
     * A slot whose end centres are `centre_distance` apart.
     */
    static slot(centre_distance: number, width: number): Sketch;
    /**
     * A slot `length` long overall.
     */
    static slot_overall(length: number, width: number): Sketch;
    /**
     * The part on one side of the line through `through` along `direction`: its left for
     * `Keep.Above`, its right for `Keep.Below`.
     */
    split(through: Float64Array, direction: Float64Array, keep: Keep): Sketch;
    /**
     * The regions carried along the path, by a Frenet frame where `frenet`, and otherwise by one
     * that turns as little as it can.
     */
    sweep(path: Path, frenet?: boolean | null): Part;
    /**
     * The faces of `sweep` other than its caps at the path's start and end, as sheets gathered
     * into one part. Along a closed path a region's sheets are closed.
     */
    sweep_open(path: Path, frenet?: boolean | null): Part;
    /**
     * The regions carried along the path without turning: each point of the sketch follows the
     * path moved to start there. The path must keep rising along the sketch's normal, or keep
     * falling; a helix is not supported.
     */
    sweep_translated(path: Path): Part;
    /**
     * The faces of `sweep_translated` other than the sketch at the path's start and end, as
     * sheets gathered into one part.
     */
    sweep_translated_open(path: Path): Part;
    translated(x: number, y: number): Sketch;
    static trapezoid(width: number, height: number, left_angle: number, right_angle: number): Sketch;
}

/**
 * A line, arc, circle or spline in a sketch's plane.
 */
export class SketchCurve {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The arc about `centre` from `start`, turning anticlockwise by `angle` degrees, clockwise
     * where negative.
     */
    static arc(centre: Float64Array, start: Float64Array, angle: number): SketchCurve;
    /**
     * The arc from `a` through `b` to `c`.
     */
    static arc_through(a: Float64Array, b: Float64Array, c: Float64Array): SketchCurve;
    static circle(centre: Float64Array, radius: number): SketchCurve;
    static line(start: Float64Array, end: Float64Array): SketchCurve;
    /**
     * The spline through the points in order, leaving the first and reaching the last along the
     * two tangents where given.
     */
    static spline(points: Float64Array, tangents?: Float64Array | null): SketchCurve;
}

/**
 * r" A list of the class, filled by `push`, which leaves each value usable.
 */
export class SketchCurveList {
    free(): void;
    [Symbol.dispose](): void;
    get(index: number): SketchCurve | undefined;
    constructor();
    /**
     * r" Adds a copy of `item`, which stays usable.
     */
    push(item: SketchCurve): void;
    to_array(): SketchCurve[];
    readonly length: number;
}

/**
 * r" A list of the class, filled by `push`, which leaves each value usable.
 */
export class SketchList {
    free(): void;
    [Symbol.dispose](): void;
    get(index: number): Sketch | undefined;
    constructor();
    /**
     * r" Adds a copy of `item`, which stays usable.
     */
    push(item: Sketch): void;
    to_array(): Sketch[];
    readonly length: number;
}

/**
 * What a selection is sorted or grouped by.
 */
export class SortBy {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * How far each one's centre is along the axis.
     */
    static axis(axis: Axis): SortBy;
    static readonly AREA: SortBy;
    /**
     * How far each one's centre is from the origin.
     */
    static readonly DISTANCE: SortBy;
    static readonly LENGTH: SortBy;
    /**
     * Shapes with no radius are left out.
     */
    static readonly RADIUS: SortBy;
}

/**
 * How a spline's parameters are spaced where its points are given without them.
 */
export enum Spacing {
    Uniform = 0,
    ChordLength = 1,
    Centripetal = 2,
}

/**
 * The parts of a STEP file, each placed where its instance is, and what reading it found.
 * Parasolid imports also return this result.
 */
export class StepImport {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    edges_lowered(): number;
    faces_skipped(): number;
    /**
     * An independent fork of the part at this position.
     */
    fork_part(index: number): Part;
    /**
     * Each direct part in order. Each call gives new parts that can be edited independently.
     */
    fork_parts(): Part[];
    /**
     * The named product tree, containing the same placed parts as `parts`.
     */
    group(): Group;
    /**
     * Whether the CAD conversion and STEP reader kept the source geometry.
     */
    is_complete(): boolean;
    largest_face_gap(): number;
    largest_gap(): number;
    largest_recognised(): number;
    largest_stated_tolerance(): number;
    num_edges(): number;
    num_faces(): number;
    num_parts(): number;
    recognised(): number;
    slivers_collapsed(): number;
    slivers_kept(): number;
    surfaces_recognised(): number;
    tolerances_capped(): number;
    tolerances_raised(): number;
    tolerances_raised_to_faces(): number;
    /**
     * STEP warnings name their instance.
     * If Parasolid conversion is incomplete, warnings give counts by reason.
     */
    warnings(): string[];
    widest_sliver(): number;
}

export enum SurfaceKind {
    Plane = 0,
    Cylinder = 1,
    Cone = 2,
    Sphere = 3,
    Torus = 4,
    Revolution = 5,
    Extrusion = 6,
    Loft = 7,
    Sweep = 8,
    Offset = 9,
    Nurbs = 10,
    Mesh = 11,
}

/**
 * Two faces separated by a thin region of material.
 */
export class ThinWall {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    belongs_to(part: Part): boolean;
    faces(): FaceList;
    nearest_points(): Float64Array;
    thickness(): number;
}

/**
 * r" A list of the class, filled by `push`, which leaves each value usable.
 */
export class ThinWallList {
    free(): void;
    [Symbol.dispose](): void;
    get(index: number): ThinWall | undefined;
    constructor();
    /**
     * r" Adds a copy of `item`, which stays usable.
     */
    push(item: ThinWall): void;
    to_array(): ThinWall[];
    readonly length: number;
}

/**
 * A modelled thread, not a cosmetic thread designation.
 */
export class Thread {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    axis(): Axis;
    faces(): string[];
    flanks(): string[];
    major_diameter(): number;
    major_faces(): string[];
    minor_diameter(): number;
    minor_faces(): string[];
}

/**
 * How far apart, in millimetres, an operation may take two points to be one. A method that takes
 * a tolerance also takes a number of millimetres, which must be finite and above zero.
 */
export class Tolerance {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * `tolerance` millimetres, finite and above zero.
     */
    static given(tolerance: number): Tolerance;
    /**
     * golf chooses: its base tolerance, or the rounding of the model's size where that is larger.
     */
    static readonly DEFAULT: Tolerance;
}

/**
 * The parts of a transfer file, each placed where its instance is.
 */
export class TransferImport {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    display(): string | undefined;
    /**
     * The entity id in part `part` of each of `file_ids`.
     */
    entity_ids(part: number): string[];
    /**
     * The ids the file names in part `part`, such as `Face(3v1)`, in the order of `entity_ids`.
     */
    file_ids(part: number): string[];
    /**
     * An independent fork of the part at this position.
     */
    fork_part(index: number): Part;
    /**
     * Each direct part in order. Each call gives new parts that can be edited independently.
     */
    fork_parts(): Part[];
    num_parts(): number;
    warnings(): string[];
}

/**
 * A vertex of a part. Two vertices are equal when they are the same entity of the same part.
 */
export class Vertex {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    edges(part: Part): EdgeList;
    /**
     * r" Whether the two are the same, however they were found.
     */
    equals(other: Vertex): boolean;
    id(): string;
    point(part: Part): Float64Array;
    toString(): string;
}

/**
 * r" A selection of vertices, with selectors that each give a new selection.
 */
export class VertexList {
    free(): void;
    [Symbol.dispose](): void;
    /**
     * These shapes that are not among those of `other`, in order.
     */
    difference(other: VertexList): VertexList;
    /**
     * r" Whether the two are the same, however they were found.
     */
    equals(other: VertexList): boolean;
    /**
     * The shapes the filter matches, in order. In Python the filter may be a function
     * given each shape, which matches where it returns a true value.
     */
    filter_by(part: Part, filter: Filter): VertexList;
    /**
     * The shapes placed from `min` to `max` along the axis, both included, sorted along it.
     */
    filter_by_position(part: Part, axis: Axis, min: number, max: number): VertexList;
    /**
     * The shapes the filter does not match, in order. In Python the filter may be a
     * function given each shape, which matches where it returns a true value.
     */
    filter_out(part: Part, filter: Filter): VertexList;
    get(index: number): Vertex | undefined;
    /**
     * Groups at the same place along the axis, in order along it.
     */
    group_along(part: Part, axis: Axis): VertexList[];
    /**
     * Groups of equal measure, in order.
     */
    group_by(part: Part, by: SortBy): VertexList[];
    /**
     * The ones furthest along the axis.
     */
    highest(part: Part, axis: Axis): VertexList;
    ids(): string[];
    /**
     * The ones least far along the axis.
     */
    lowest(part: Part, axis: Axis): VertexList;
    constructor();
    /**
     * r" Adds a copy of `item`, which stays usable.
     */
    push(item: Vertex): void;
    reversed(): VertexList;
    /**
     * Sorted by how far each one's centre is along the axis.
     */
    sort_along(part: Part, axis: Axis): VertexList;
    sort_by(part: Part, by: SortBy): VertexList;
    to_array(): Vertex[];
    /**
     * These shapes, then those of `other` that are not among them, in order.
     */
    union(other: VertexList): VertexList;
    readonly length: number;
}

/**
 * A wireframe of a part: one wire of edges, or one lone point. Two wireframes are equal when they
 * are the same entity of the same part.
 */
export class Wireframe {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * The box round its edges, or its point.
     */
    bounding_box(part: Part): BoundingBox;
    colour(part: Part): Float64Array | undefined;
    /**
     * Its edges, each once.
     */
    edges(part: Part): EdgeList;
    /**
     * r" Whether the two are the same, however they were found.
     */
    equals(other: Wireframe): boolean;
    id(): string;
    /**
     * Moves this wireframe in its part and returns its revised handle.
     */
    move_by(part: Part, location: Location): Wireframe;
    /**
     * Where it is placed in its part.
     */
    placement(part: Part): Location;
    /**
     * Its vertices, each once.
     */
    vertices(part: Part): VertexList;
}

declare function __wbg_reset_state(): void;

/**
 * A transfer file's bytes of a whole model with a change file applied.
 */
export function apply_transfer_change(model: Uint8Array, change: Uint8Array): Uint8Array;

/**
 * Where `b` differs from `a`, as `a.diff(b)` gives it.
 */
export function diff(a: Part, b: Part, chord?: number | null, angle?: number | null, method?: string | null): Diff;

/**
 * The group as one STEP file's bytes: each group an assembly of its members.
 */
export function export_group(group: Group): Uint8Array;

/**
 * The parts as one STEP file's bytes.
 */
export function export_step(parts: PartList): Uint8Array;

/**
 * The group as a transfer file's bytes, with each face's mesh and each edge's line within `chord`
 * and `angle` degrees.
 */
export function export_transfer(group: Group, chord?: number | null, angle?: number | null, preserve_ids?: boolean | null): Uint8Array;

/**
 * The parts of a STEP file's bytes, each placed where its instance is.
 *
 * `max_length` is the largest length, radius or coordinate read, in millimetres: 10 km where it
 * is not given. `search_limit` is the most parts of a surface one search for a nearest point
 * examines when edges are measured against their faces: 100,000 where it is not given. Geometry
 * past either limit is left out with a warning, so that a file with absurd sizes reads in seconds.
 */
export function import_step(data: Uint8Array, max_length?: number | null, search_limit?: number | null): StepImport;

/**
 * A part of mesh faces from an STL file's bytes: triangles that meet at edges turning by less
 * than `angle` degrees are one face.
 */
export function import_stl(data: Uint8Array, angle?: number | null): Part;

/**
 * The parts of a transfer file's bytes, each placed where its instance is.
 */
export function import_transfer(data: Uint8Array): TransferImport;

/**
 * The parts as one STEP file's text, each at its own place, named by its name or else `part<i>`.
 */
export function step_text(parts: PartList): string;

/**
 * The delta between ordered part versions, or from a Boolean's exact left operand to its result.
 */
export function transfer_change(before: Part, after: Part, chord?: number | null, angle?: number | null): Uint8Array;

/**
 * The parts of the curves at least `distance` from every curve of the chains: each curve is cut
 * where it crosses itself or another and where it passes that distance from a chain, and the
 * parts nearer a chain are left out. The curves are in the chains' plane's coordinates.
 */
export function trim_offsets(curves: SketchCurveList, chains: ChainList, distance: number): SketchCurveList;

export type InitInput = RequestInfo | URL | Response | BufferSource | WebAssembly.Module;

export interface InitOutput {
    readonly memory: WebAssembly.Memory;
    readonly __wbg_axis_free: (a: number, b: number) => void;
    readonly __wbg_body_free: (a: number, b: number) => void;
    readonly __wbg_boundingbox_free: (a: number, b: number) => void;
    readonly __wbg_chain_free: (a: number, b: number) => void;
    readonly __wbg_chainlist_free: (a: number, b: number) => void;
    readonly __wbg_chainoffset_free: (a: number, b: number) => void;
    readonly __wbg_clash_free: (a: number, b: number) => void;
    readonly __wbg_curvemoments_free: (a: number, b: number) => void;
    readonly __wbg_diff_free: (a: number, b: number) => void;
    readonly __wbg_diffregion_free: (a: number, b: number) => void;
    readonly __wbg_difftotals_free: (a: number, b: number) => void;
    readonly __wbg_distance_free: (a: number, b: number) => void;
    readonly __wbg_edge_free: (a: number, b: number) => void;
    readonly __wbg_edgelist_free: (a: number, b: number) => void;
    readonly __wbg_endcondition_free: (a: number, b: number) => void;
    readonly __wbg_face_free: (a: number, b: number) => void;
    readonly __wbg_facelist_free: (a: number, b: number) => void;
    readonly __wbg_facematch_free: (a: number, b: number) => void;
    readonly __wbg_featurediagnostic_free: (a: number, b: number) => void;
    readonly __wbg_featurefaces_free: (a: number, b: number) => void;
    readonly __wbg_features_free: (a: number, b: number) => void;
    readonly __wbg_filter_free: (a: number, b: number) => void;
    readonly __wbg_group_free: (a: number, b: number) => void;
    readonly __wbg_hole_free: (a: number, b: number) => void;
    readonly __wbg_holelist_free: (a: number, b: number) => void;
    readonly __wbg_holestep_free: (a: number, b: number) => void;
    readonly __wbg_imprinted_free: (a: number, b: number) => void;
    readonly __wbg_inspection_free: (a: number, b: number) => void;
    readonly __wbg_inspectiondiagnostic_free: (a: number, b: number) => void;
    readonly __wbg_inspectionitem_free: (a: number, b: number) => void;
    readonly __wbg_inspectionmeasurement_free: (a: number, b: number) => void;
    readonly __wbg_inspectionpair_free: (a: number, b: number) => void;
    readonly __wbg_inspectionreport_free: (a: number, b: number) => void;
    readonly __wbg_inspectionwitness_free: (a: number, b: number) => void;
    readonly __wbg_issue_free: (a: number, b: number) => void;
    readonly __wbg_location_free: (a: number, b: number) => void;
    readonly __wbg_locationlist_free: (a: number, b: number) => void;
    readonly __wbg_mark_free: (a: number, b: number) => void;
    readonly __wbg_mesh_free: (a: number, b: number) => void;
    readonly __wbg_meshissue_free: (a: number, b: number) => void;
    readonly __wbg_output_free: (a: number, b: number) => void;
    readonly __wbg_part_free: (a: number, b: number) => void;
    readonly __wbg_partlist_free: (a: number, b: number) => void;
    readonly __wbg_path_free: (a: number, b: number) => void;
    readonly __wbg_pathlist_free: (a: number, b: number) => void;
    readonly __wbg_pathloop_free: (a: number, b: number) => void;
    readonly __wbg_pathlooplist_free: (a: number, b: number) => void;
    readonly __wbg_pathsplinebuilder_free: (a: number, b: number) => void;
    readonly __wbg_piece_free: (a: number, b: number) => void;
    readonly __wbg_pieces_free: (a: number, b: number) => void;
    readonly __wbg_plane_free: (a: number, b: number) => void;
    readonly __wbg_pocket_free: (a: number, b: number) => void;
    readonly __wbg_record_free: (a: number, b: number) => void;
    readonly __wbg_recordsource_free: (a: number, b: number) => void;
    readonly __wbg_regionface_free: (a: number, b: number) => void;
    readonly __wbg_reply_free: (a: number, b: number) => void;
    readonly __wbg_run_free: (a: number, b: number) => void;
    readonly __wbg_session_free: (a: number, b: number) => void;
    readonly __wbg_sharedfaces_free: (a: number, b: number) => void;
    readonly __wbg_sharpcorner_free: (a: number, b: number) => void;
    readonly __wbg_sheet_free: (a: number, b: number) => void;
    readonly __wbg_sketch_free: (a: number, b: number) => void;
    readonly __wbg_sketchcurve_free: (a: number, b: number) => void;
    readonly __wbg_sketchcurvelist_free: (a: number, b: number) => void;
    readonly __wbg_sketchlist_free: (a: number, b: number) => void;
    readonly __wbg_sortby_free: (a: number, b: number) => void;
    readonly __wbg_stepimport_free: (a: number, b: number) => void;
    readonly __wbg_thinwall_free: (a: number, b: number) => void;
    readonly __wbg_thinwalllist_free: (a: number, b: number) => void;
    readonly __wbg_thread_free: (a: number, b: number) => void;
    readonly __wbg_tolerance_free: (a: number, b: number) => void;
    readonly __wbg_transferimport_free: (a: number, b: number) => void;
    readonly __wbg_vertex_free: (a: number, b: number) => void;
    readonly __wbg_vertexlist_free: (a: number, b: number) => void;
    readonly __wbg_wireframe_free: (a: number, b: number) => void;
    readonly apply_transfer_change: (a: number, b: number, c: number, d: number) => [number, number, number, number];
    readonly axis___constant_X: () => number;
    readonly axis___constant_Y: () => number;
    readonly axis___constant_Z: () => number;
    readonly axis_angle_to: (a: number, b: number) => number;
    readonly axis_closest_point: (a: number, b: number, c: number) => [number, number, number, number];
    readonly axis_direction: (a: number) => [number, number];
    readonly axis_moved: (a: number, b: number) => number;
    readonly axis_new: (a: number, b: number, c: number, d: number) => [number, number, number];
    readonly axis_origin: (a: number) => [number, number];
    readonly axis_position_of: (a: number, b: number, c: number) => [number, number, number];
    readonly body_colour: (a: number, b: number) => [number, number, number, number];
    readonly body_equals: (a: number, b: number) => number;
    readonly body_id: (a: number) => [number, number];
    readonly body_into_sheet: (a: number, b: number) => [number, number, number, number];
    readonly body_move_by: (a: number, b: number, c: number) => [number, number, number];
    readonly boundingbox_centre: (a: number) => [number, number];
    readonly boundingbox_max: (a: number) => [number, number];
    readonly boundingbox_min: (a: number) => [number, number];
    readonly boundingbox_size: (a: number) => [number, number];
    readonly chain_curves: (a: number) => [number, number, number];
    readonly chain_extrude_open: (a: number, b: number) => [number, number, number];
    readonly chain_from_curves: (a: number) => [number, number, number];
    readonly chain_moved: (a: number, b: number) => [number, number, number];
    readonly chain_offset: (a: number, b: number, c: number) => [number, number, number];
    readonly chain_offset_both: (a: number, b: number, c: number) => [number, number, number];
    readonly chain_placed_on: (a: number, b: number) => [number, number, number];
    readonly chain_plane: (a: number) => number;
    readonly chain_polyline: (a: number, b: number) => [number, number, number];
    readonly chain_revolve_open: (a: number, b: number, c: number, d: number) => [number, number, number];
    readonly chain_rotated: (a: number, b: number) => [number, number, number];
    readonly chain_sweep_open: (a: number, b: number, c: number) => [number, number, number];
    readonly chain_sweep_translated_open: (a: number, b: number) => [number, number, number];
    readonly chain_translated: (a: number, b: number, c: number) => [number, number, number];
    readonly chainlist_get: (a: number, b: number) => number;
    readonly chainlist_length: (a: number) => number;
    readonly chainlist_new: () => number;
    readonly chainlist_push: (a: number, b: number) => void;
    readonly chainlist_to_array: (a: number) => [number, number];
    readonly chainoffset_chains: (a: number) => number;
    readonly chainoffset_loops: (a: number) => number;
    readonly clash_fallback: (a: number) => [number, number];
    readonly clash_method: (a: number) => [number, number];
    readonly clash_regions: (a: number) => [number, number];
    readonly clash_uncertainty: (a: number) => number;
    readonly clash_volume: (a: number) => number;
    readonly curvemoments_converged: (a: number) => number;
    readonly curvemoments_first: (a: number) => [number, number];
    readonly curvemoments_length: (a: number) => number;
    readonly curvemoments_products: (a: number) => [number, number];
    readonly curvemoments_squares: (a: number) => [number, number];
    readonly diff: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number) => [number, number, number];
    readonly diff_added: (a: number) => [number, number];
    readonly diff_chord: (a: number) => number;
    readonly diff_common: (a: number) => [number, number];
    readonly diff_deviation: (a: number) => [number, number];
    readonly diff_face_matching_fallback: (a: number) => [number, number];
    readonly diff_fallback: (a: number) => [number, number];
    readonly diff_ignored: (a: number) => number;
    readonly diff_is_same: (a: number) => number;
    readonly diff_method: (a: number) => [number, number];
    readonly diff_removed: (a: number) => [number, number];
    readonly diff_summary: (a: number) => [number, number];
    readonly diff_totals: (a: number) => number;
    readonly diffregion_bounding_box: (a: number) => number;
    readonly diffregion_centre: (a: number) => [number, number];
    readonly diffregion_depth: (a: number) => [number, number];
    readonly diffregion_part: (a: number) => [number, number, number];
    readonly diffregion_points: (a: number) => [number, number];
    readonly diffregion_sources: (a: number) => [number, number, number, number];
    readonly diffregion_summary: (a: number) => [number, number];
    readonly diffregion_triangles: (a: number) => [number, number];
    readonly diffregion_volume: (a: number) => number;
    readonly difftotals_added: (a: number) => number;
    readonly difftotals_common: (a: number) => number;
    readonly difftotals_net: (a: number) => number;
    readonly difftotals_removed: (a: number) => number;
    readonly distance_distance: (a: number) => number;
    readonly distance_faces: (a: number) => [number, number];
    readonly distance_points: (a: number) => [number, number];
    readonly edge_axis: (a: number, b: number) => [number, number, number];
    readonly edge_centre: (a: number, b: number) => [number, number, number, number];
    readonly edge_ends: (a: number, b: number) => [number, number, number, number];
    readonly edge_equals: (a: number, b: number) => number;
    readonly edge_faces: (a: number, b: number) => [number, number, number];
    readonly edge_id: (a: number) => [number, number];
    readonly edge_is_boundary: (a: number, b: number) => [number, number, number];
    readonly edge_is_coaxial: (a: number, b: number, c: number, d: any) => [number, number, number];
    readonly edge_is_free: (a: number, b: number) => [number, number, number];
    readonly edge_kind: (a: number, b: number) => [number, number, number];
    readonly edge_length: (a: number, b: number) => [number, number, number];
    readonly edge_moments: (a: number, b: number) => [number, number, number];
    readonly edge_point_at: (a: number, b: number, c: number) => [number, number, number, number];
    readonly edge_radius: (a: number, b: number) => [number, number, number, number];
    readonly edge_tangent_at: (a: number, b: number, c: number) => [number, number, number, number];
    readonly edge_toString: (a: number) => [number, number];
    readonly edge_vertices: (a: number, b: number) => [number, number, number];
    readonly edgelist_difference: (a: number, b: number) => number;
    readonly edgelist_equals: (a: number, b: number) => number;
    readonly edgelist_filter_by: (a: number, b: number, c: number) => [number, number, number];
    readonly edgelist_filter_by_position: (a: number, b: number, c: number, d: number, e: number) => [number, number, number];
    readonly edgelist_filter_out: (a: number, b: number, c: number) => [number, number, number];
    readonly edgelist_get: (a: number, b: number) => number;
    readonly edgelist_group_along: (a: number, b: number, c: number) => [number, number, number, number];
    readonly edgelist_group_by: (a: number, b: number, c: number) => [number, number, number, number];
    readonly edgelist_highest: (a: number, b: number, c: number) => [number, number, number];
    readonly edgelist_ids: (a: number) => [number, number];
    readonly edgelist_length: (a: number) => number;
    readonly edgelist_lowest: (a: number, b: number, c: number) => [number, number, number];
    readonly edgelist_new: () => number;
    readonly edgelist_of_kind: (a: number, b: number, c: number) => [number, number, number];
    readonly edgelist_parallel_to: (a: number, b: number, c: number) => [number, number, number];
    readonly edgelist_parallel_to_plane: (a: number, b: number, c: number) => [number, number, number];
    readonly edgelist_push: (a: number, b: number) => void;
    readonly edgelist_reversed: (a: number) => number;
    readonly edgelist_sort_along: (a: number, b: number, c: number) => [number, number, number];
    readonly edgelist_sort_by: (a: number, b: number, c: number) => [number, number, number];
    readonly edgelist_to_array: (a: number) => [number, number];
    readonly edgelist_union: (a: number, b: number) => number;
    readonly endcondition___constant_ESTIMATED: () => number;
    readonly endcondition___constant_FREE: () => number;
    readonly endcondition_derivative: (a: number, b: number) => [number, number, number];
    readonly export_group: (a: number) => [number, number, number, number];
    readonly export_step: (a: number) => [number, number, number, number];
    readonly export_transfer: (a: number, b: number, c: number, d: number, e: number, f: number) => [number, number, number, number];
    readonly face_angular_range: (a: number, b: number) => [number, number, number, number];
    readonly face_area: (a: number, b: number) => [number, number, number];
    readonly face_axis: (a: number, b: number) => [number, number, number];
    readonly face_bounding_box: (a: number, b: number) => [number, number, number];
    readonly face_centre: (a: number, b: number) => [number, number, number, number];
    readonly face_closest_point: (a: number, b: number, c: number, d: number) => [number, number, number, number];
    readonly face_colour: (a: number, b: number) => [number, number, number, number];
    readonly face_curvature: (a: number, b: number) => [number, number, number];
    readonly face_distance_to: (a: number, b: number, c: number, d: any) => [number, number, number];
    readonly face_edges: (a: number, b: number) => [number, number, number];
    readonly face_equals: (a: number, b: number) => number;
    readonly face_extent_along: (a: number, b: number, c: number) => [number, number, number, number];
    readonly face_id: (a: number) => [number, number];
    readonly face_is_coaxial: (a: number, b: number, c: number, d: any) => [number, number, number];
    readonly face_kind: (a: number, b: number) => [number, number, number];
    readonly face_marks: (a: number, b: number) => [number, number, number, number];
    readonly face_normal: (a: number, b: number) => [number, number, number, number];
    readonly face_normal_at: (a: number, b: number, c: number, d: number) => [number, number, number, number];
    readonly face_plane: (a: number, b: number) => [number, number, number];
    readonly face_radius: (a: number, b: number) => [number, number, number, number];
    readonly face_toString: (a: number) => [number, number];
    readonly face_vertices: (a: number, b: number) => [number, number, number];
    readonly facelist_difference: (a: number, b: number) => number;
    readonly facelist_equals: (a: number, b: number) => number;
    readonly facelist_filter_by: (a: number, b: number, c: number) => [number, number, number];
    readonly facelist_filter_by_position: (a: number, b: number, c: number, d: number, e: number) => [number, number, number];
    readonly facelist_filter_out: (a: number, b: number, c: number) => [number, number, number];
    readonly facelist_get: (a: number, b: number) => number;
    readonly facelist_group_along: (a: number, b: number, c: number) => [number, number, number, number];
    readonly facelist_group_by: (a: number, b: number, c: number) => [number, number, number, number];
    readonly facelist_highest: (a: number, b: number, c: number) => [number, number, number];
    readonly facelist_ids: (a: number) => [number, number];
    readonly facelist_length: (a: number) => number;
    readonly facelist_lowest: (a: number, b: number, c: number) => [number, number, number];
    readonly facelist_new: () => number;
    readonly facelist_of_kind: (a: number, b: number, c: number) => [number, number, number];
    readonly facelist_parallel_to: (a: number, b: number, c: number) => [number, number, number];
    readonly facelist_parallel_to_plane: (a: number, b: number, c: number) => [number, number, number];
    readonly facelist_push: (a: number, b: number) => void;
    readonly facelist_reversed: (a: number) => number;
    readonly facelist_sort_along: (a: number, b: number, c: number) => [number, number, number];
    readonly facelist_sort_by: (a: number, b: number, c: number) => [number, number, number];
    readonly facelist_to_array: (a: number) => [number, number];
    readonly facelist_union: (a: number, b: number) => number;
    readonly facematch_change: (a: number) => number;
    readonly facematch_faces: (a: number, b: number) => [number, number, number, number];
    readonly featurediagnostic_entity: (a: number) => [number, number];
    readonly featurediagnostic_message: (a: number) => [number, number];
    readonly featurediagnostic_stage: (a: number) => number;
    readonly featurefaces_faces: (a: number) => [number, number];
    readonly features_belongs_to: (a: number, b: number) => number;
    readonly features_holes: (a: number) => number;
    readonly features_occluded: (a: number) => [number, number];
    readonly features_pockets: (a: number) => [number, number];
    readonly features_preparation_skipped: (a: number) => [number, number];
    readonly features_sharp_corners: (a: number) => [number, number];
    readonly features_skipped: (a: number) => [number, number];
    readonly features_thin_walls: (a: number) => number;
    readonly features_threads: (a: number) => [number, number];
    readonly filter_curve: (a: number) => number;
    readonly filter_parallel: (a: number) => number;
    readonly filter_parallel_to_plane: (a: number) => number;
    readonly filter_surface: (a: number) => number;
    readonly group_fork_part: (a: number, b: number) => [number, number, number];
    readonly group_fork_parts: (a: number) => [number, number, number, number];
    readonly group_groups: (a: number) => [number, number];
    readonly group_name: (a: number) => [number, number];
    readonly group_new: (a: number, b: number) => number;
    readonly group_num_parts: (a: number) => number;
    readonly group_with_group: (a: number, b: number) => number;
    readonly group_with_part: (a: number, b: number, c: number, d: number) => number;
    readonly hole_axis: (a: number) => [number, number, number];
    readonly hole_belongs_to: (a: number, b: number) => number;
    readonly hole_depth: (a: number) => number;
    readonly hole_diameter: (a: number) => number;
    readonly hole_entry: (a: number) => [number, number];
    readonly hole_entry_occluded: (a: number) => number;
    readonly hole_exit_occluded: (a: number) => number;
    readonly hole_faces: (a: number) => number;
    readonly hole_kind: (a: number) => [number, number];
    readonly hole_steps: (a: number) => [number, number];
    readonly holelist_get: (a: number, b: number) => number;
    readonly holelist_length: (a: number) => number;
    readonly holelist_new: () => number;
    readonly holelist_push: (a: number, b: number) => void;
    readonly holelist_to_array: (a: number) => [number, number];
    readonly holestep_belongs_to: (a: number, b: number) => number;
    readonly holestep_depth: (a: number) => [number, number];
    readonly holestep_faces: (a: number) => number;
    readonly holestep_half_angle: (a: number) => [number, number];
    readonly holestep_kind: (a: number) => [number, number];
    readonly holestep_length: (a: number) => number;
    readonly holestep_max_radius: (a: number) => [number, number];
    readonly holestep_min_radius: (a: number) => [number, number];
    readonly holestep_start: (a: number) => number;
    readonly holestep_tip_angle: (a: number) => [number, number];
    readonly import_step: (a: number, b: number, c: number, d: number, e: number, f: number) => [number, number, number];
    readonly import_stl: (a: number, b: number, c: number, d: number) => [number, number, number];
    readonly import_transfer: (a: number, b: number) => [number, number, number];
    readonly imprinted_edges: (a: number) => number;
    readonly imprinted_faces: (a: number) => number;
    readonly imprinted_marks: (a: number) => [number, number];
    readonly inspection_add_part: (a: number, b: number, c: number) => number;
    readonly inspection_axis: (a: number, b: number, c: number, d: number) => [number, number, number];
    readonly inspection_clear_pairs: (a: number) => void;
    readonly inspection_edge_point: (a: number, b: number, c: number, d: number, e: number) => [number, number, number];
    readonly inspection_entity: (a: number, b: number, c: number, d: number) => [number, number, number];
    readonly inspection_face_point: (a: number, b: number, c: number, d: number, e: number, f: number) => [number, number, number];
    readonly inspection_limits: (a: number, b: number, c: number) => [number, number];
    readonly inspection_maximum: (a: number, b: number) => void;
    readonly inspection_new: () => number;
    readonly inspection_pair: (a: number, b: number, c: number) => [number, number];
    readonly inspection_part: (a: number, b: number) => [number, number, number];
    readonly inspection_path: (a: number, b: number, c: number, d: number) => [number, number, number];
    readonly inspection_plane: (a: number, b: number, c: number, d: number) => [number, number, number];
    readonly inspection_point: (a: number, b: number, c: number, d: number, e: number) => [number, number, number];
    readonly inspection_precision: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number) => void;
    readonly inspection_properties: (a: number, b: number, c: number) => void;
    readonly inspection_relations: (a: number, b: number, c: number) => void;
    readonly inspection_run: (a: number) => [number, number, number];
    readonly inspection_trust_solid: (a: number, b: number) => [number, number];
    readonly inspectiondiagnostic_kind: (a: number) => number;
    readonly inspectiondiagnostic_message: (a: number) => [number, number];
    readonly inspectiondiagnostic_selection: (a: number) => number;
    readonly inspectionitem_curvature: (a: number) => number;
    readonly inspectionitem_direction: (a: number) => [number, number];
    readonly inspectionitem_endpoints: (a: number) => [number, number];
    readonly inspectionitem_kind: (a: number) => number;
    readonly inspectionitem_measurements: (a: number) => [number, number];
    readonly inspectionitem_position: (a: number) => [number, number];
    readonly inspectionitem_selection: (a: number) => number;
    readonly inspectionitem_tolerance: (a: number) => [number, number];
    readonly inspectionmeasurement_estimated_error: (a: number) => [number, number];
    readonly inspectionmeasurement_field: (a: number) => number;
    readonly inspectionmeasurement_sources: (a: number) => [number, number];
    readonly inspectionmeasurement_status: (a: number) => number;
    readonly inspectionmeasurement_unit: (a: number) => [number, number];
    readonly inspectionmeasurement_value: (a: number) => [number, number];
    readonly inspectionmeasurement_witnesses: (a: number) => [number, number];
    readonly inspectionpair_measurements: (a: number) => [number, number];
    readonly inspectionpair_selections: (a: number) => [number, number];
    readonly inspectionreport_diagnostics: (a: number) => [number, number];
    readonly inspectionreport_integrations: (a: number) => number;
    readonly inspectionreport_items: (a: number) => [number, number];
    readonly inspectionreport_pairs: (a: number) => [number, number];
    readonly inspectionreport_search_used: (a: number) => number;
    readonly inspectionreport_totals: (a: number) => [number, number];
    readonly inspectionwitness_boundary_by_construction: (a: number) => number;
    readonly inspectionwitness_coedge: (a: number) => number;
    readonly inspectionwitness_derived: (a: number) => number;
    readonly inspectionwitness_entity: (a: number) => [number, number];
    readonly inspectionwitness_local: (a: number) => [number, number];
    readonly inspectionwitness_loop_index: (a: number) => number;
    readonly inspectionwitness_occurrence: (a: number) => number;
    readonly inspectionwitness_point: (a: number) => [number, number];
    readonly inspectionwitness_selection: (a: number) => number;
    readonly inspectionwitness_tolerance: (a: number) => [number, number];
    readonly inspectionwitness_triangle: (a: number) => number;
    readonly inspectionwitness_u: (a: number) => [number, number];
    readonly inspectionwitness_uv: (a: number) => [number, number];
    readonly issue_entities: (a: number) => [number, number];
    readonly issue_kind: (a: number) => number;
    readonly issue_message: (a: number) => [number, number];
    readonly location___constant_IDENTITY: () => number;
    readonly location_about: (a: number, b: number) => [number, number, number];
    readonly location_grid: (a: number, b: number, c: number, d: number) => [number, number, number];
    readonly location_inverse: (a: number) => [number, number, number];
    readonly location_matrix: (a: number) => [number, number];
    readonly location_mul: (a: number, b: number) => [number, number, number];
    readonly location_point: (a: number, b: number, c: number) => [number, number, number, number];
    readonly location_polar: (a: number, b: number, c: number, d: number, e: number, f: number, g: number) => [number, number, number];
    readonly location_position: (a: number) => [number, number];
    readonly location_rotation: (a: number, b: number, c: number) => [number, number, number];
    readonly location_translation: (a: number, b: number, c: number) => [number, number, number];
    readonly location_vector: (a: number, b: number, c: number) => [number, number, number, number];
    readonly locationlist_get: (a: number, b: number) => number;
    readonly locationlist_length: (a: number) => number;
    readonly locationlist_new: () => number;
    readonly locationlist_push: (a: number, b: number) => void;
    readonly locationlist_to_array: (a: number) => [number, number];
    readonly mark_ends: (a: number, b: number) => [number, number, number, number];
    readonly mark_equals: (a: number, b: number) => number;
    readonly mark_face: (a: number) => number;
    readonly mark_id: (a: number) => [number, number];
    readonly mark_index: (a: number) => number;
    readonly mark_is_closed: (a: number, b: number) => [number, number, number];
    readonly mark_point_at: (a: number, b: number, c: number) => [number, number, number, number];
    readonly mesh_deviation: (a: number) => [number, number];
    readonly mesh_faces: (a: number) => [number, number];
    readonly mesh_issues: (a: number) => [number, number];
    readonly mesh_open_edges: (a: number) => [number, number];
    readonly mesh_points: (a: number) => [number, number];
    readonly mesh_triangles: (a: number) => [number, number];
    readonly meshissue_edges: (a: number) => [number, number];
    readonly meshissue_faces: (a: number) => [number, number];
    readonly meshissue_kind: (a: number) => number;
    readonly meshissue_message: (a: number) => [number, number];
    readonly meshissue_position: (a: number) => [number, number];
    readonly output_bytes: (a: number) => [number, number];
    readonly output_kind: (a: number) => [number, number];
    readonly output_name: (a: number) => [number, number];
    readonly part___hostBodies: (a: number, b: any) => [number, number, number];
    readonly part___hostBodyMesh: (a: number, b: number, c: number, d: number, e: number, f: number, g: number) => [number, number, number];
    readonly part___hostIsolate: (a: number, b: number, c: number, d: number, e: number) => [number, number, number];
    readonly part___hostSnapshot: (a: number) => number;
    readonly part_add_mark: (a: number, b: number, c: number) => [number, number, number, number];
    readonly part_add_mark_sketch: (a: number, b: number, c: number) => [number, number, number, number];
    readonly part_align: (a: number, b: number, c: number, d: number) => [number, number];
    readonly part_area: (a: number) => [number, number, number];
    readonly part_bodies: (a: number) => [number, number];
    readonly part_body: (a: number, b: number, c: number) => [number, number, number];
    readonly part_bounding_box: (a: number) => [number, number, number];
    readonly part_centre: (a: number) => [number, number, number, number];
    readonly part_chamfer: (a: number, b: number, c: number) => [number, number];
    readonly part_chamfer_law: (a: number, b: number, c: number, d: number, e: number, f: number) => [number, number];
    readonly part_chamfer_offsets: (a: number, b: number, c: number, d: number, e: any) => [number, number];
    readonly part_chamfer_two_distances: (a: number, b: number, c: number, d: number, e: number) => [number, number];
    readonly part_closed_mesh: (a: number, b: number, c: number) => [number, number, number];
    readonly part_colour: (a: number) => [number, number];
    readonly part_cone: (a: number, b: number, c: number, d: any) => [number, number, number];
    readonly part_converged: (a: number) => [number, number, number];
    readonly part_cookie_cut: (a: number, b: number, c: number) => [number, number, number, number];
    readonly part_counter_bore_hole: (a: number, b: number, c: number, d: number, e: number, f: number, g: number) => [number, number];
    readonly part_counter_sink_hole: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number) => [number, number];
    readonly part_cuboid: (a: number, b: number, c: number, d: any) => [number, number, number];
    readonly part_cut: (a: number, b: number) => [number, number];
    readonly part_cut_all: (a: number, b: number) => [number, number];
    readonly part_cut_sheets: (a: number, b: number) => [number, number];
    readonly part_cylinder: (a: number, b: number, c: any) => [number, number, number];
    readonly part_diff: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number) => [number, number, number];
    readonly part_difference: (a: number, b: number) => [number, number, number];
    readonly part_difference_at: (a: number, b: number, c: number, d: number) => [number, number, number];
    readonly part_distance_to: (a: number, b: number) => [number, number, number];
    readonly part_draft: (a: number, b: number, c: number, d: number) => [number, number];
    readonly part_edge: (a: number, b: number, c: number) => [number, number, number];
    readonly part_edges: (a: number) => number;
    readonly part_exclusive_or: (a: number, b: number) => [number, number];
    readonly part_extrude_entities: (a: number, b: number, c: number, d: number, e: number, f: number, g: number) => [number, number, number];
    readonly part_face: (a: number, b: number, c: number) => [number, number, number];
    readonly part_faces: (a: number) => number;
    readonly part_features: (a: number, b: number, c: number, d: number, e: number) => [number, number, number];
    readonly part_fillet: (a: number, b: number, c: number) => [number, number];
    readonly part_fillet_between: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number) => [number, number, number];
    readonly part_fillet_cut: (a: number, b: number, c: number) => [number, number];
    readonly part_fillet_law: (a: number, b: number, c: number, d: number, e: number, f: number) => [number, number];
    readonly part_fillet_varying: (a: number, b: number, c: number, d: number) => [number, number];
    readonly part_fork: (a: number) => [number, number, number];
    readonly part_fuse: (a: number, b: number) => [number, number];
    readonly part_fuse_all: (a: number, b: number) => [number, number];
    readonly part_fuse_sheets: (a: number, b: number) => [number, number];
    readonly part_heal: (a: number) => [number, number];
    readonly part_hole: (a: number, b: number, c: number, d: number, e: number) => [number, number];
    readonly part_imprint: (a: number, b: number) => [number, number, number];
    readonly part_intersect: (a: number, b: number) => [number, number];
    readonly part_intersect_sheets: (a: number, b: number) => [number, number];
    readonly part_intersection: (a: number, b: number) => [number, number, number];
    readonly part_intersection_at: (a: number, b: number, c: number, d: number) => [number, number, number];
    readonly part_is_valid: (a: number) => number;
    readonly part_loft: (a: number, b: number, c: number) => [number, number, number];
    readonly part_loft_open: (a: number, b: number) => [number, number, number];
    readonly part_loft_open_chains: (a: number, b: number) => [number, number, number];
    readonly part_marks: (a: number) => [number, number];
    readonly part_match_faces: (a: number, b: number, c: number) => [number, number, number, number];
    readonly part_mesh: (a: number, b: number, c: number) => [number, number, number];
    readonly part_mirror_by: (a: number, b: number) => [number, number];
    readonly part_move_by: (a: number, b: number) => [number, number];
    readonly part_name: (a: number) => [number, number];
    readonly part_num_edges: (a: number) => number;
    readonly part_num_faces: (a: number) => number;
    readonly part_num_sheets: (a: number) => number;
    readonly part_num_solids: (a: number) => number;
    readonly part_num_vertices: (a: number) => number;
    readonly part_num_wireframes: (a: number) => number;
    readonly part_offset: (a: number, b: number) => [number, number];
    readonly part_offset_sharp: (a: number, b: number) => [number, number];
    readonly part_overlap: (a: number, b: number, c: number, d: number) => [number, number, number];
    readonly part_part_key: (a: number) => [number, number];
    readonly part_pieces: (a: number, b: number) => [number, number, number];
    readonly part_placed_at: (a: number, b: number) => [number, number, number, number];
    readonly part_project: (a: number, b: number) => [number, number];
    readonly part_record: (a: number) => number;
    readonly part_remove_faces: (a: number, b: number) => [number, number];
    readonly part_revolve_entities: (a: number, b: number, c: number, d: number, e: number, f: number) => [number, number, number];
    readonly part_scaled: (a: number, b: number) => [number, number, number];
    readonly part_set_colour: (a: number, b: number, c: number) => [number, number];
    readonly part_set_face_colour: (a: number, b: number, c: number, d: number) => [number, number];
    readonly part_set_name: (a: number, b: number, c: number) => [number, number];
    readonly part_sew: (a: number, b: number) => [number, number, number];
    readonly part_sew_limited: (a: number, b: any, c: number, d: number) => [number, number, number];
    readonly part_sew_solid: (a: number, b: number) => [number, number, number];
    readonly part_sheet: (a: number, b: number, c: number) => [number, number, number];
    readonly part_sheets: (a: number) => [number, number];
    readonly part_shell: (a: number, b: number, c: number) => [number, number];
    readonly part_shell_outward: (a: number, b: number, c: number) => [number, number];
    readonly part_shell_outward_sharp: (a: number, b: number, c: number) => [number, number];
    readonly part_skin: (a: number, b: number, c: number, d: number) => [number, number, number];
    readonly part_solids: (a: number) => [number, number, number, number];
    readonly part_sphere: (a: number, b: any) => [number, number, number];
    readonly part_split: (a: number, b: number, c: number) => [number, number];
    readonly part_split_by: (a: number, b: number, c: number) => [number, number];
    readonly part_split_face: (a: number, b: number, c: number) => [number, number, number, number];
    readonly part_thicken: (a: number, b: number) => [number, number];
    readonly part_torus: (a: number, b: number, c: any) => [number, number, number];
    readonly part_union: (a: number) => [number, number, number];
    readonly part_validate: (a: number) => [number, number];
    readonly part_vertex: (a: number, b: number, c: number) => [number, number, number];
    readonly part_vertices: (a: number) => number;
    readonly part_volume: (a: number) => [number, number, number];
    readonly part_wireframe: (a: number, b: number, c: number) => [number, number, number];
    readonly part_wireframes: (a: number) => [number, number];
    readonly partlist_get: (a: number, b: number) => [number, number, number];
    readonly partlist_length: (a: number) => number;
    readonly partlist_new: () => number;
    readonly partlist_push: (a: number, b: number) => void;
    readonly partlist_to_array: (a: number) => [number, number, number, number];
    readonly path_arc: (a: number, b: number, c: number, d: number, e: number, f: number, g: number) => [number, number, number];
    readonly path_arc_through: (a: number, b: number, c: number, d: number, e: number, f: number) => [number, number, number];
    readonly path_end: (a: number) => [number, number];
    readonly path_helix: (a: number, b: number, c: number, d: number, e: number, f: number, g: number) => [number, number, number];
    readonly path_helix_about: (a: number, b: number, c: number, d: number, e: number, f: number) => [number, number, number];
    readonly path_helix_placed: (a: number, b: number, c: number, d: number) => [number, number, number];
    readonly path_helix_tapered: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number) => [number, number, number];
    readonly path_helix_tapered_about: (a: number, b: number, c: number, d: number, e: number, f: number, g: number) => [number, number, number];
    readonly path_helix_tapered_placed: (a: number, b: number, c: number, d: number, e: number) => [number, number, number];
    readonly path_line: (a: number, b: number, c: number, d: number) => [number, number, number];
    readonly path_nurbs: (a: number, b: number, c: number, d: number, e: number, f: number, g: number) => [number, number, number];
    readonly path_polyline: (a: number, b: number) => [number, number, number];
    readonly path_spline: (a: number, b: number, c: number, d: number) => [number, number, number];
    readonly path_spline_from: (a: number) => [number, number, number];
    readonly path_start: (a: number) => [number, number];
    readonly path_start_direction: (a: number) => [number, number];
    readonly path_then: (a: number, b: number) => [number, number, number];
    readonly pathlist_get: (a: number, b: number) => number;
    readonly pathlist_length: (a: number) => number;
    readonly pathlist_new: () => number;
    readonly pathlist_push: (a: number, b: number) => void;
    readonly pathlist_to_array: (a: number) => [number, number];
    readonly pathloop_new: (a: number) => [number, number, number];
    readonly pathlooplist_get: (a: number, b: number) => number;
    readonly pathlooplist_length: (a: number) => number;
    readonly pathlooplist_new: () => number;
    readonly pathlooplist_push: (a: number, b: number) => void;
    readonly pathlooplist_to_array: (a: number) => [number, number];
    readonly pathsplinebuilder_degree: (a: number, b: number) => [number, number, number];
    readonly pathsplinebuilder_end: (a: number, b: number) => number;
    readonly pathsplinebuilder_knots: (a: number, b: number) => number;
    readonly pathsplinebuilder_new: () => number;
    readonly pathsplinebuilder_parameters: (a: number) => [number, number, number, number];
    readonly pathsplinebuilder_point: (a: number, b: number, c: number) => [number, number, number];
    readonly pathsplinebuilder_point_at: (a: number, b: number, c: number, d: number) => [number, number, number];
    readonly pathsplinebuilder_points: (a: number, b: number, c: number) => [number, number, number];
    readonly pathsplinebuilder_spacing: (a: number, b: number) => number;
    readonly pathsplinebuilder_start: (a: number, b: number) => number;
    readonly piece_body: (a: number) => number;
    readonly piece_in_target: (a: number) => number;
    readonly piece_in_tool: (a: number) => number;
    readonly pieces_part: (a: number) => [number, number, number];
    readonly pieces_pieces: (a: number) => [number, number];
    readonly pieces_shared: (a: number) => [number, number];
    readonly pieces_sheets: (a: number) => [number, number];
    readonly plane___constant_BACK: () => number;
    readonly plane___constant_BOTTOM: () => number;
    readonly plane___constant_FRONT: () => number;
    readonly plane___constant_LEFT: () => number;
    readonly plane___constant_RIGHT: () => number;
    readonly plane___constant_TOP: () => number;
    readonly plane___constant_XY: () => number;
    readonly plane___constant_XZ: () => number;
    readonly plane___constant_YX: () => number;
    readonly plane___constant_YZ: () => number;
    readonly plane___constant_ZX: () => number;
    readonly plane___constant_ZY: () => number;
    readonly plane_from_location: (a: number) => number;
    readonly plane_location: (a: number) => [number, number, number];
    readonly plane_moved: (a: number, b: number) => [number, number, number];
    readonly plane_moved_local: (a: number, b: number) => [number, number, number];
    readonly plane_new: (a: number, b: number, c: number, d: number, e: number, f: number) => [number, number, number];
    readonly plane_offset: (a: number, b: number) => [number, number, number];
    readonly plane_origin: (a: number) => [number, number];
    readonly plane_to_local: (a: number, b: number, c: number) => [number, number, number, number];
    readonly plane_to_world: (a: number, b: number, c: number) => [number, number, number, number];
    readonly plane_x_dir: (a: number) => [number, number];
    readonly plane_y_dir: (a: number) => [number, number];
    readonly plane_z_dir: (a: number) => [number, number];
    readonly pocket_faces: (a: number) => [number, number];
    readonly pocket_floors: (a: number) => [number, number];
    readonly pocket_region: (a: number) => number;
    readonly pocket_up: (a: number) => [number, number];
    readonly record_changed: (a: number) => [number, number];
    readonly record_dropped_mark_counts: (a: number) => [number, number];
    readonly record_dropped_marks: (a: number) => [number, number];
    readonly record_made: (a: number) => [number, number];
    readonly record_removed: (a: number) => [number, number];
    readonly record_sources: (a: number) => [number, number];
    readonly record_target_bodies: (a: number) => [number, number];
    readonly record_tool_bodies: (a: number) => [number, number];
    readonly recordsource_entity: (a: number) => [number, number];
    readonly recordsource_from_entity: (a: number) => [number, number];
    readonly recordsource_part: (a: number) => [number, number];
    readonly regionface_face: (a: number) => [number, number];
    readonly regionface_sources: (a: number, b: number) => [number, number, number, number];
    readonly reply_is_ok: (a: number) => number;
    readonly reply_json: (a: number) => [number, number];
    readonly reply_outputs: (a: number) => [number, number];
    readonly run_names: (a: number) => [number, number];
    readonly run_new: () => number;
    readonly run_set_display: (a: number, b: number, c: number) => [number, number];
    readonly run_show: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number, k: number, l: number, m: number, n: number, o: number, p: number, q: number) => [number, number];
    readonly run_show_clash: (a: number, b: number, c: number, d: number, e: number, f: number) => [number, number];
    readonly run_show_diff: (a: number, b: number, c: number, d: number) => [number, number];
    readonly run_show_group: (a: number, b: number, c: number, d: number, e: number, f: number) => [number, number];
    readonly session_check_run: (a: number, b: number, c: number) => number;
    readonly session_commit: (a: number, b: number) => [number, number];
    readonly session_extras: (a: number, b: number) => number;
    readonly session_fork_part: (a: number, b: number, c: number) => [number, number, number];
    readonly session_handle: (a: number, b: number, c: number, d: number) => number;
    readonly session_names: (a: number) => [number, number];
    readonly session_new: () => number;
    readonly session_restore: (a: number, b: number, c: number) => number;
    readonly session_start_run: (a: number) => number;
    readonly sharedfaces_a: (a: number) => number;
    readonly sharedfaces_b: (a: number) => number;
    readonly sharpcorner_edges: (a: number) => [number, number];
    readonly sharpcorner_faces: (a: number) => [number, number];
    readonly sharpcorner_vertices: (a: number) => [number, number];
    readonly sheet_area: (a: number, b: number) => [number, number, number];
    readonly sheet_bounding_box: (a: number, b: number) => [number, number, number];
    readonly sheet_colour: (a: number, b: number) => [number, number, number, number];
    readonly sheet_edges: (a: number, b: number) => [number, number, number];
    readonly sheet_equals: (a: number, b: number) => number;
    readonly sheet_faces: (a: number, b: number) => [number, number, number];
    readonly sheet_from_faces: (a: number, b: number) => [number, number, number];
    readonly sheet_id: (a: number) => [number, number];
    readonly sheet_into_solid: (a: number, b: number, c: number) => [number, number, number];
    readonly sheet_is_closed: (a: number, b: number) => [number, number, number];
    readonly sheet_move_by: (a: number, b: number, c: number) => [number, number, number];
    readonly sheet_placement: (a: number, b: number) => [number, number, number];
    readonly sheet_trim: (a: number, b: number, c: number, d: number, e: number) => [number, number, number, number];
    readonly sheet_vertices: (a: number, b: number) => [number, number, number];
    readonly sketch_aligned: (a: number, b: number, c: number) => [number, number, number];
    readonly sketch_area: (a: number) => number;
    readonly sketch_bounds: (a: number) => [number, number, number, number];
    readonly sketch_circle: (a: number) => [number, number, number];
    readonly sketch_curves: (a: number) => [number, number, number];
    readonly sketch_cut: (a: number, b: number) => [number, number, number];
    readonly sketch_cut_all: (a: number, b: number) => [number, number, number];
    readonly sketch_extrude: (a: number, b: number) => [number, number, number];
    readonly sketch_extrude_along: (a: number, b: number, c: number, d: number) => [number, number, number];
    readonly sketch_extrude_both_ways: (a: number, b: number) => [number, number, number];
    readonly sketch_extrude_open: (a: number, b: number) => [number, number, number];
    readonly sketch_extrude_tapered: (a: number, b: number, c: number) => [number, number, number];
    readonly sketch_extrude_tapered_rounded: (a: number, b: number, c: number) => [number, number, number];
    readonly sketch_face: (a: number) => [number, number, number];
    readonly sketch_fillet_corners: (a: number, b: number) => [number, number, number];
    readonly sketch_from_curves: (a: number) => [number, number, number];
    readonly sketch_fuse: (a: number, b: number) => [number, number, number];
    readonly sketch_fuse_all: (a: number, b: number) => [number, number, number];
    readonly sketch_intersect: (a: number, b: number) => [number, number, number];
    readonly sketch_moved: (a: number, b: number) => [number, number, number];
    readonly sketch_offset: (a: number, b: number) => [number, number, number];
    readonly sketch_offset_with: (a: number, b: number, c: number) => [number, number, number];
    readonly sketch_outline: (a: number, b: number, c: number, d: number) => [number, number, number];
    readonly sketch_placed_at: (a: number, b: number) => [number, number, number];
    readonly sketch_placed_on: (a: number, b: number) => [number, number, number];
    readonly sketch_plane: (a: number) => number;
    readonly sketch_polygon: (a: number, b: number) => [number, number, number];
    readonly sketch_rectangle: (a: number, b: number) => [number, number, number];
    readonly sketch_regular_polygon: (a: number, b: number) => [number, number, number];
    readonly sketch_revolve: (a: number, b: number, c: number, d: number) => [number, number, number];
    readonly sketch_revolve_about: (a: number, b: number, c: number, d: number, e: number, f: number) => [number, number, number];
    readonly sketch_revolve_open: (a: number, b: number, c: number, d: number) => [number, number, number];
    readonly sketch_rotated: (a: number, b: number) => [number, number, number];
    readonly sketch_rounded_rectangle: (a: number, b: number, c: number) => [number, number, number];
    readonly sketch_slot: (a: number, b: number) => [number, number, number];
    readonly sketch_slot_overall: (a: number, b: number) => [number, number, number];
    readonly sketch_split: (a: number, b: number, c: number, d: number, e: number, f: number) => [number, number, number];
    readonly sketch_sweep: (a: number, b: number, c: number) => [number, number, number];
    readonly sketch_sweep_open: (a: number, b: number, c: number) => [number, number, number];
    readonly sketch_sweep_translated: (a: number, b: number) => [number, number, number];
    readonly sketch_sweep_translated_open: (a: number, b: number) => [number, number, number];
    readonly sketch_translated: (a: number, b: number, c: number) => [number, number, number];
    readonly sketch_trapezoid: (a: number, b: number, c: number, d: number) => [number, number, number];
    readonly sketchcurve_arc: (a: number, b: number, c: number, d: number, e: number) => [number, number, number];
    readonly sketchcurve_arc_through: (a: number, b: number, c: number, d: number, e: number, f: number) => [number, number, number];
    readonly sketchcurve_circle: (a: number, b: number, c: number) => [number, number, number];
    readonly sketchcurve_line: (a: number, b: number, c: number, d: number) => [number, number, number];
    readonly sketchcurve_spline: (a: number, b: number, c: number, d: number) => [number, number, number];
    readonly sketchcurvelist_get: (a: number, b: number) => number;
    readonly sketchcurvelist_length: (a: number) => number;
    readonly sketchcurvelist_new: () => number;
    readonly sketchcurvelist_push: (a: number, b: number) => void;
    readonly sketchcurvelist_to_array: (a: number) => [number, number];
    readonly sketchlist_get: (a: number, b: number) => number;
    readonly sketchlist_length: (a: number) => number;
    readonly sketchlist_new: () => number;
    readonly sketchlist_push: (a: number, b: number) => void;
    readonly sketchlist_to_array: (a: number) => [number, number];
    readonly sortby___constant_AREA: () => number;
    readonly sortby___constant_DISTANCE: () => number;
    readonly sortby___constant_LENGTH: () => number;
    readonly sortby___constant_RADIUS: () => number;
    readonly sortby_axis: (a: number) => number;
    readonly start: () => void;
    readonly step_text: (a: number) => [number, number, number, number];
    readonly stepimport_edges_lowered: (a: number) => number;
    readonly stepimport_faces_skipped: (a: number) => number;
    readonly stepimport_fork_part: (a: number, b: number) => [number, number, number];
    readonly stepimport_fork_parts: (a: number) => [number, number, number, number];
    readonly stepimport_group: (a: number) => number;
    readonly stepimport_is_complete: (a: number) => number;
    readonly stepimport_largest_face_gap: (a: number) => number;
    readonly stepimport_largest_gap: (a: number) => number;
    readonly stepimport_largest_recognised: (a: number) => number;
    readonly stepimport_largest_stated_tolerance: (a: number) => number;
    readonly stepimport_num_edges: (a: number) => number;
    readonly stepimport_num_faces: (a: number) => number;
    readonly stepimport_num_parts: (a: number) => number;
    readonly stepimport_recognised: (a: number) => number;
    readonly stepimport_slivers_collapsed: (a: number) => number;
    readonly stepimport_slivers_kept: (a: number) => number;
    readonly stepimport_surfaces_recognised: (a: number) => number;
    readonly stepimport_tolerances_capped: (a: number) => number;
    readonly stepimport_tolerances_raised: (a: number) => number;
    readonly stepimport_tolerances_raised_to_faces: (a: number) => number;
    readonly stepimport_warnings: (a: number) => [number, number];
    readonly stepimport_widest_sliver: (a: number) => number;
    readonly thinwall_belongs_to: (a: number, b: number) => number;
    readonly thinwall_faces: (a: number) => number;
    readonly thinwall_nearest_points: (a: number) => [number, number];
    readonly thinwall_thickness: (a: number) => number;
    readonly thinwalllist_get: (a: number, b: number) => number;
    readonly thinwalllist_length: (a: number) => number;
    readonly thinwalllist_new: () => number;
    readonly thinwalllist_push: (a: number, b: number) => void;
    readonly thinwalllist_to_array: (a: number) => [number, number];
    readonly thread_axis: (a: number) => number;
    readonly thread_faces: (a: number) => [number, number];
    readonly thread_flanks: (a: number) => [number, number];
    readonly thread_major_diameter: (a: number) => number;
    readonly thread_major_faces: (a: number) => [number, number];
    readonly thread_minor_diameter: (a: number) => number;
    readonly thread_minor_faces: (a: number) => [number, number];
    readonly tolerance___constant_DEFAULT: () => number;
    readonly tolerance_given: (a: number) => [number, number, number];
    readonly transfer_change: (a: number, b: number, c: number, d: number, e: number, f: number) => [number, number, number, number];
    readonly transferimport_display: (a: number) => [number, number, number, number];
    readonly transferimport_entity_ids: (a: number, b: number) => [number, number, number, number];
    readonly transferimport_file_ids: (a: number, b: number) => [number, number, number, number];
    readonly transferimport_fork_part: (a: number, b: number) => [number, number, number];
    readonly transferimport_fork_parts: (a: number) => [number, number, number, number];
    readonly transferimport_num_parts: (a: number) => number;
    readonly transferimport_warnings: (a: number) => [number, number];
    readonly trim_offsets: (a: number, b: number, c: number) => [number, number, number];
    readonly vertex_edges: (a: number, b: number) => [number, number, number];
    readonly vertex_equals: (a: number, b: number) => number;
    readonly vertex_id: (a: number) => [number, number];
    readonly vertex_point: (a: number, b: number) => [number, number, number, number];
    readonly vertex_toString: (a: number) => [number, number];
    readonly vertexlist_difference: (a: number, b: number) => number;
    readonly vertexlist_equals: (a: number, b: number) => number;
    readonly vertexlist_filter_by: (a: number, b: number, c: number) => [number, number, number];
    readonly vertexlist_filter_by_position: (a: number, b: number, c: number, d: number, e: number) => [number, number, number];
    readonly vertexlist_filter_out: (a: number, b: number, c: number) => [number, number, number];
    readonly vertexlist_get: (a: number, b: number) => number;
    readonly vertexlist_group_along: (a: number, b: number, c: number) => [number, number, number, number];
    readonly vertexlist_group_by: (a: number, b: number, c: number) => [number, number, number, number];
    readonly vertexlist_highest: (a: number, b: number, c: number) => [number, number, number];
    readonly vertexlist_ids: (a: number) => [number, number];
    readonly vertexlist_length: (a: number) => number;
    readonly vertexlist_lowest: (a: number, b: number, c: number) => [number, number, number];
    readonly vertexlist_new: () => number;
    readonly vertexlist_push: (a: number, b: number) => void;
    readonly vertexlist_reversed: (a: number) => number;
    readonly vertexlist_sort_along: (a: number, b: number, c: number) => [number, number, number];
    readonly vertexlist_sort_by: (a: number, b: number, c: number) => [number, number, number];
    readonly vertexlist_to_array: (a: number) => [number, number];
    readonly vertexlist_union: (a: number, b: number) => number;
    readonly wireframe_bounding_box: (a: number, b: number) => [number, number, number];
    readonly wireframe_colour: (a: number, b: number) => [number, number, number, number];
    readonly wireframe_edges: (a: number, b: number) => [number, number, number];
    readonly wireframe_equals: (a: number, b: number) => number;
    readonly wireframe_id: (a: number) => [number, number];
    readonly wireframe_move_by: (a: number, b: number, c: number) => [number, number, number];
    readonly wireframe_placement: (a: number, b: number) => [number, number, number];
    readonly wireframe_vertices: (a: number, b: number) => [number, number, number];
    readonly wasm_bindgen_49383095905b89e1___convert__closures________invoke___golf_bind_afb930e3478b6ede___part__JsPart______false_: (a: number, b: number, c: number) => void;
    readonly wasm_bindgen_49383095905b89e1___convert__closures________invoke___golf_bind_afb930e3478b6ede___part__JsTolerance______false_: (a: number, b: number, c: number) => void;
    readonly wasm_bindgen_49383095905b89e1___convert__closures________invoke___golf_bind_afb930e3478b6ede___placement__JsLocation______false_: (a: number, b: number, c: number) => void;
    readonly wasm_bindgen_49383095905b89e1___convert__closures________invoke___golf_bind_afb930e3478b6ede___topology__JsFace______false_: (a: number, b: number, c: number) => void;
    readonly __wbindgen_malloc: (a: number, b: number) => number;
    readonly __wbindgen_realloc: (a: number, b: number, c: number, d: number) => number;
    readonly __wbindgen_exn_store: (a: number) => void;
    readonly __externref_table_alloc: () => number;
    readonly __wbindgen_externrefs: WebAssembly.Table;
    readonly __externref_table_dealloc: (a: number) => void;
    readonly __wbindgen_free: (a: number, b: number, c: number) => void;
    readonly __externref_drop_slice: (a: number, b: number) => void;
    readonly __wbindgen_start: () => void;
}

export type SyncInitInput = BufferSource | WebAssembly.Module;

/**
 * Instantiates the given `module`, which can either be bytes or
 * a precompiled `WebAssembly.Module`.
 *
 * @param {{ module: SyncInitInput }} module - Passing `SyncInitInput` directly is deprecated.
 *
 * @returns {InitOutput}
 */
export function initSync(module: { module: SyncInitInput } | SyncInitInput): InitOutput;

/**
 * If `module_or_path` is {RequestInfo} or {URL}, makes a request and
 * for everything else, calls `WebAssembly.instantiate` directly.
 *
 * @param {{ module_or_path: InitInput | Promise<InitInput> }} module_or_path - Passing `InitInput` directly is deprecated.
 *
 * @returns {Promise<InitOutput>}
 */
export default function __wbg_init (module_or_path?: { module_or_path: InitInput | Promise<InitInput> } | InitInput | Promise<InitInput>): Promise<InitOutput>;
