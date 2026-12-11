# Fore! /fɔːr/

> _a warning shout used by players to alert others who may be in the path of an errant golf ball_
>
> > Or in this case, a system allowing robots to use a
> > [`golf`](https://github.com/designonce/DesignOnce) digital twin that other robots can be alerted
> > to (get it?).

`fore` is an infinitely scalable software stack for digital twinning of networked robotics.

This is achieved by distributing ownership of the digital twin of every robot in the network to the
robots themselves.

- Each robot knows:
  - exactly where it is in real time,
  - where it _plans to be_ at some point in the near future (t+dt)
  - where it _could be_ at t+dt

The `fore` network allows robots to perform spacial queries within in the physical region them to
build a local model of the world around them. From each robots perspective, this looks something
like a "fog of war" view into the network as a whole, localized around itself.

At any given point in time, other robots "appear" from the fog whenever they are, or could be,
within the physical space the robot wants to "see" as part of its digital twin (typically this will
be the space in immediate proximity to the robot itself).

With all robots running a RTOS (QNX), at any point in time, its "view" of the distributed digital
twin world is **precise** at any point in time:

- The twin of itself is as accurate as the sensors its using for control permit,
- Twins of nearby robots are as accurate as other robots ability to project into the future by `dt`,
  where `dt` is the latency of the p2p connection between the robots
  - This latency depends on the physical network itself. For static robots in a manufacturing plant,
    the network could be set up to provide hard-wire links between nearby robots; if robots are
    moving around (e.g. a warehouse, factory with untethered humanoid bots, etc), a wireless will
    add latency.
- In cases where latency is non-negligible (i.e. `dt >> 0`), the digital twin view of other robots
  from any given robot's perspective is a future-cone of possible states, `dt` in the future, of its
  neighbors.
- Where `dt` is large (e.g. two robots negotiating a meeting point minutes into the future), the
  same system can be used

## Setup

Fore targets QNX OS 8.0 on x86_64, running in QEMU. See [SETUP.md](SETUP.md) for build and run
instructions.
