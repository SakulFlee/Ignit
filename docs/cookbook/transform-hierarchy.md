# Group, parent, and attach objects

Use a transform hierarchy when a group of entities should move, rotate, and
scale together. Use named slots and attachments when one entity should follow
a frame on another entity, such as a hand holding a weapon or a rider on a
horse.

## Parent a group of entities

An empty group is an entity with a `LocalTransform`. Scene children get their
own `LocalTransform`, which is relative to the parent. The engine's transform
pass resolves the tree into `GlobalTransform` and updates the `Position` and
`Rotation` world cache that cameras, lights, models, and audio read.

```rust
# extern crate ignit;
use ignit::cgmath::{Quaternion, Vector3};
use ignit::ecs::World;
use ignit::ecs::hierarchy::add_child;
use ignit::ecs_bridge::{LocalTransform, Transform, propagate_transforms};

let translation = |x, y, z| {
    Transform::new(
        Vector3::new(x, y, z),
        Quaternion::new(1.0, 0.0, 0.0, 0.0),
        Vector3::new(1.0, 1.0, 1.0),
    )
};

let mut world = World::new();
let group = world.spawn_bundle((LocalTransform(translation(10.0, 0.0, 0.0)),));
let child = world.spawn_bundle((LocalTransform(translation(1.0, 0.0, 0.0)),));

add_child(&mut world, &group, &child).unwrap();
propagate_transforms(&mut world);

let position = world
    .get_component_store::<ignit::ecs_bridge::Position>()
    .unwrap()
    .get_component(child.index)
    .copied()
    .unwrap();
assert!((position.0.x - 11.0).abs() < 1e-4);
```

Use `set_parent_keep_world` instead of `add_child` when reparenting an entity
that is already placed: it computes the new local transform so the entity does
not jump. `clear_parent_keep_world` is the inverse. Both reject cycles.

The runtime calls `propagate_transforms` automatically after gameplay, physics,
and animation and before realization. Call it yourself in standalone tests or
tools that do not run the app loop, or in a late system before code that reads
`GlobalTransform` in the same tick.

## Give an entity named slots

A slot is a named frame owned by an entity. Add a `Slots` component with as many
entries as the host needs: two hands, a hat mount, two saddle seats, or four car
seats are independent entries.

```rust
# extern crate ignit;
use ignit::cgmath::{Quaternion, Vector3};
use ignit::ecs::World;
use ignit::ecs_bridge::{LocalTransform, Slot, Slots, Transform};

let translation = |x, y, z| {
    Transform::new(
        Vector3::new(x, y, z),
        Quaternion::new(1.0, 0.0, 0.0, 0.0),
        Vector3::new(1.0, 1.0, 1.0),
    )
};

let mut world = World::new();
let mut horse_slots = Slots::new();
horse_slots.insert("saddle.front", Slot::host(translation(0.4, 0.0, 0.0)));
horse_slots.insert("saddle.back", Slot::host(translation(-0.4, 0.0, 0.0)));

let horse = world.spawn_bundle((
    LocalTransform(translation(0.0, 1.0, 0.0)),
    horse_slots,
));
```

A slot can instead anchor to a named joint on the host's imported skeleton:
`Slot::joint(offset, "rightHand")`. Joint slots resolve after the animation and
IK passes update the skeleton for the frame.

## Attach an object to a slot

`attach_to_slot` creates an `Attachment` link without changing the scene tree.
Several entities may reference the same slot, and an attached entity can expose
its own slots while attached, forming chains such as horse → rider → hand →
weapon.

```rust
# extern crate ignit;
use ignit::cgmath::{Quaternion, Vector3};
use ignit::ecs::World;
use ignit::ecs_bridge::{
    LocalTransform, Slot, Slots, Transform, TransformInheritance, attach_to_slot,
    detach_attachment_keep_world, propagate_transforms,
};

let translation = |x, y, z| {
    Transform::new(
        Vector3::new(x, y, z),
        Quaternion::new(1.0, 0.0, 0.0, 0.0),
        Vector3::new(1.0, 1.0, 1.0),
    )
};

let mut world = World::new();
let mut horse_slots = Slots::new();
horse_slots.insert("saddle.front", Slot::host(translation(0.4, 0.0, 0.0)));
let horse = world.spawn_bundle((
    LocalTransform(translation(0.0, 1.0, 0.0)),
    horse_slots,
));

let mut rider_slots = Slots::new();
rider_slots.insert("hand.right", Slot::host(translation(0.25, 0.5, 0.0)));
let rider = world.spawn_bundle((Slots::new(), rider_slots));

let weapon = world.spawn_entity();

attach_to_slot(
    &mut world,
    &rider,
    &horse,
    "saddle.front",
    Transform::new(
        Vector3::new(0.0, 0.0, 0.0),
        Quaternion::new(1.0, 0.0, 0.0, 0.0),
        Vector3::new(1.0, 1.0, 1.0),
    ),
    TransformInheritance::FULL,
)
.unwrap();
attach_to_slot(
    &mut world,
    &weapon,
    &rider,
    "hand.right",
    Transform::identity(),
    TransformInheritance::FULL,
)
.unwrap();

propagate_transforms(&mut world);
```

`TransformInheritance` can disable translation, rotation, or scale when a
follower should only copy part of the slot frame. `detach_attachment_keep_world`
removes the link while leaving the follower where it was.

An entity should have one active transform authority: a scene parent, an
attachment, or physics. `attach_to_slot` replaces a scene parent, and
`set_parent_keep_world` removes an attachment. A physics-driven dynamic body
should stay at the root unless you drive it through physics constraints or
kinematic targets; hierarchy motion writes the world pose, it does not create a
physics joint.

## Visualize hierarchy and attachments

Add `ignit::debug_render::TransformDebug::new()` alongside
`DebugModule::new()`. When the debug overlay renders, the module publishes
world-space lines to `TransformDebugLineSegments`:

- parent/child links and node axes,
- named slot links and slot axes,
- attachment links from each slot to its follower.

The categories are off until enabled. Open Quick Settings (physical backquote or
controller `L1+R1`) and use the **Transforms** section to toggle the master
overlay, **Parent / child links**, **Named slots**, and **Attachments**. The
same toggles appear in the Rendering panel, and `TransformDebugSettings` is the
live ECS resource if a game wants to switch them from code.

## Limits and cleanup

- Attachments and parent links reject cycles through both scene parents and
  attachment targets.
- A missing slot or joint leaves the attachment unresolved and falls back to
  the follower's local transform; adding the slot later lets it resolve on the
  next pass.
- Despawning an attachment target removes stale attachments on the next
  transform pass. Despawning a parent cleans stale child links, but does not
  despawn the children.
- Transform propagation is 3D. `Transform2D` still follows its own system
  rules.
