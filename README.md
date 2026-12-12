# Fore! /fɔː/

> _a warning shout used by players to alert others who may be in the path of an errant golf ball_
>
> > Or in this case, a system allowing robots to use a
> > [`golf`](https://github.com/designonce/DesignOnce) digital twin that other robots can be alerted
> > to (get it?).

`fore` is a distributed digital twin for networked robots, with no central coordinator. Every robot
owns its own twin and shares it with whoever is nearby.

It makes one promise: **a robot is always inside the space its neighbors think it could be in.**

<!-- TODO: demo clip and video link -->

## The problem

Robots sharing a space usually rely on one central system that knows where everything is. That
system is a bottleneck and a single point of failure, and it gets harder to keep up with every robot
you add.

`fore` gets rid of it. Robots tell each other directly, and only the robots that need to know.

## How it works

Each robot knows three things about itself:

- where it is, as well as its sensors allow,
- where it _plans to be_ a moment from now,
- where it _could be_ a moment from now: everywhere it can physically reach in that time.

Robots query the network for a region of physical space, typically the space right around
themselves. From each robot's perspective this looks like a "fog of war" view of the whole network:
other robots appear from the fog whenever they are, or could be, inside that region.

How sharp is that view?

- A robot's twin of itself is as accurate as its sensors.
- Its twin of a neighbor is only as fresh as the last update it received. Call that age `dt`.
- So a neighbor is never a single pose. It is a cone of everywhere that neighbor could have reached
  in `dt`.

Wired robots in a manufacturing cell have a tiny `dt` and a tight cone. A humanoid walking through
on wireless has a bigger `dt` and a bigger cone. The view gets less precise, but it is never wrong.

This is also why it scales: a robot only talks to robots whose cones could reach the space it cares
about. The cost depends on how crowded its neighborhood is, not on the size of the fleet.

## Why QNX

The promise is only as good as its timing.

- QNX bounds the robot's side: when it samples, plans and publishes.
- The network bounds the link.
- `fore` turns those two bounds into the size of the cone.

Without a real-time OS, a publish that runs late means a cone that is quietly too small, and a robot
standing outside the space its neighbors think it could be in.

<!-- TODO: the QNX mechanisms used, with pointers to the files -->

## Adopting it

A robot vendor does not have to port their control stack to QNX. There are three ways in:

- **Companion computer.** A small QNX box in the cabinet, listening to the joint states the main
  controller already produces. Where the robot is, plus its speed limits, is enough to work out
  where it could be, so this works with an unmodified robot.
- **Spare cores.** If the robot already runs QNX, `fore` runs on a few cores set aside for it.
- **Same chip.** The QNX Hypervisor keeps the existing Linux stack as a guest, with `fore` running
  natively beside it.

Adoption can also be staged: observe only, then wire in a slow-down or stop signal, then share plans
for tighter cones.

<!-- TODO: sizing table, cores needed against robot complexity -->

## Try it

`fore` targets QNX OS 8.0 on x86_64, running in QEMU. See [SETUP.md](SETUP.md) for build and run
instructions.

<!-- TODO: zero-setup replay of a recorded run -->

## What's real and what isn't

- The robots are simulated, and the QNX nodes are QEMU VMs, not hardware.
- Timing measured inside a VM shows the mechanism working. Hard numbers need real hardware.
- The humanoid's walking is kinematic playback, not a balance controller.

**Status: work in progress.** Today the repo builds Rust for QNX 8.0, runs `golf` and
`golf_simulation` on a QNX VM, and passes messages between two VMs. The twin stack itself is being
built.

## Credits

- [`golf`](https://github.com/designonce/DesignOnce) for CAD geometry, clearance and simulation.
- [reBot-DevArm](https://github.com/Seeed-Projects/reBot-DevArm) for the arm model.
- [roboto_origin](https://github.com/Roboparty/roboto_origin) for the humanoid model.

## License

`fore` is licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT), at your option.

The robot models are not part of this repository and keep their own licenses: see the projects
linked above.
