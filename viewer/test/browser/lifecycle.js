import { Robots } from '../../robots.js';
import { cinema, THREE } from '../../runtime.js';
import { Robot } from '../../vendor/golf-js/golf_js.js';

export async function lifecycle() {
  let assertions = 0;
  const equal = (actual, expected) => {
    assertions++;
    if (JSON.stringify(actual) !== JSON.stringify(expected)) {
      throw Error(`Lifecycle: expected ${JSON.stringify(expected)}, got ${JSON.stringify(actual)}`);
    }
  };
  const model = Robot.from_urdf(`<robot name="lifecycle">
    <link name="base"><visual><geometry><box size="0.1 0.1 0.1"/></geometry></visual>
      <collision><geometry><box size="0.1 0.1 0.1"/></geometry></collision></link>
    <link name="tip"><visual><geometry><box size="0.1 0.1 0.1"/></geometry></visual>
      <collision><geometry><box size="0.1 0.1 0.1"/></geometry></collision></link>
    <joint name="slide" type="prismatic"><parent link="base"/><child link="tip"/>
      <axis xyz="1 0 0"/><limit lower="0" upper="1" effort="1" velocity="1"/></joint>
    </robot>`, [], []);
  const handles = model.links();
  const links = handles.map(link => ({ name: link.name() }));
  handles.forEach(link => link.free());
  let poses = 0, frees = 0, loads = 0, gate;
  const template = { links, joints: [{ name: 'slide', kind: 'prismatic' }],
    visual: model.visual_assembly(0.5, 15), collision: model.collision_assembly(0.5, 15),
    robot: { pose() {
      poses++;
      const pose = model.pose(), free = pose.free.bind(pose);
      pose.free = () => { frees++; free(); };
      return pose;
    } },
  };
  const originalLoad = cinema.load;
  cinema.load = async function (...args) {
    loads++;
    const result = await originalLoad.apply(this, args);
    if (gate) {
      const waiting = gate; gate = null;
      waiting.enter(); await waiting.promise;
    }
    return result;
  };
  const baseline = cinema.models.length, failures = [];
  const robots = new Robots(new THREE.Group(), (robot, reason) => failures.push([robot.id, reason]));
  const infos = [101, 102].map(id => ({ id, name: `lifecycle-${id}`, model: 'rebot_arm' }));
  const frame = (x, missing = false) => ({
    truthById: new Map(infos.map(({ id }) => [id, {
      joints: missing && id === 101 ? {} : { slide: x },
      pose: { x: 0, y: 0, z: 0, yaw: 0 }, cell: 0,
    }])),
    twinsById: new Map(infos.map(({ id }) => [id, {
      capsules: [{ a: [0, 0, 0], b: [0, 0, 1], radius: 0.1 }],
    }])),
  });
  try {
    robots.reset(infos);
    let release, enter;
    const entered = new Promise(resolve => { enter = resolve; });
    gate = { enter, promise: new Promise(resolve => { release = resolve; }) };
    const installing = robots.install('rebot_arm', template);
    await entered;
    robots.reset(infos);
    release();
    await installing;
    equal(cinema.models.length, baseline);
    equal([loads, poses, frees], [1, 0, 0]);
    await robots.install('rebot_arm', template);
    equal(cinema.models.length, baseline + 4);
    equal([loads, poses, frees], [5, 2, 0]);
    robots.pose(frame(0), frame(0), 1);
    robots.reset(infos);
    equal(cinema.models.length, baseline);
    equal(frees, 2);
    await robots.install('rebot_arm', template);
    equal(cinema.models.length, baseline + 4);
    equal([loads, poses, frees], [9, 4, 2]);
    robots.pose(frame(0), frame(0.1, true), 1);
    equal(robots.list.map(robot => robot.capsuleOnly), [true, false]);
    equal(robots.list.map(robot => robot.published.visible), [true, false]);
    equal(robots.list[0].published.children.length, 3);
    equal(failures, [[101, 'Missing or invalid joint: slide']]);
    equal(robots.list[0].failure, failures[0][1]);
    const before = Array.from(robots.list[1].placements);
    robots.pose(frame(0.1, true), frame(0.2, true), 1);
    equal(JSON.stringify(Array.from(robots.list[1].placements)) === JSON.stringify(before), false);
    equal(robots.list[1].visual.hidden, false);
    equal(robots.list[0].visual.hidden, true);
    equal(robots.list[0].collision.hidden, true);
    robots.reset([]);
    equal(cinema.models.length, baseline);
    equal([poses, frees], [4, 4]);
    return assertions;
  } finally {
    cinema.load = originalLoad;
    robots.reset([]);
    model.free();
  }
}
