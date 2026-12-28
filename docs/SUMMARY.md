# Summary

[Ignit](README.md)

# Getting started

- [Installation](getting-started/installation.md)
- [Your first app](getting-started/first-app.md)
- [Projects and the CLI](getting-started/projects.md)
- [Platforms](getting-started/platforms.md)

# Core concepts

- [The ECS is the engine](concepts/ecs.md)
  - [Entities, components, and resources](concepts/ecs/entities-components-resources.md)
  - [Systems and queries](concepts/ecs/systems-and-queries.md)
  - [Commands, events, and frame boundaries](concepts/ecs/commands-events.md)
  - [Patterns and pitfalls](concepts/ecs/patterns.md)
- [Descriptors and realization](concepts/descriptors.md)
- [Core, modules, and replaceable backends](concepts/architecture.md)
- [Schedules and the frame](concepts/schedules.md)
- [Assets and the content pipeline](concepts/assets.md)

# Coming from another engine

- [Overview](coming-from/README.md)
- [Unity](coming-from/unity.md)
- [Unreal Engine](coming-from/unreal.md)
- [Godot](coming-from/godot.md)
- [Bevy](coming-from/bevy.md)

# Rendering

- [Rendering overview](rendering/README.md)
  - [Anti-aliasing](rendering/anti-aliasing.md)
  - [Clouds](rendering/clouds.md)
  - [Compressed textures](rendering/compressed-textures.md)
  - [Debug views](rendering/debug-views.md)
  - [Particles](rendering/particles.md)
  - [Reflections](rendering/reflections.md)

# Physics

- [Physics overview](physics/README.md)
  - [2D physics](physics/2d.md)
  - [3D physics](physics/3d.md)
  - [glTF physics and VRM spring bones](physics/gltf-and-vrm.md)
  - [Design notes](physics/decisions.md)
  - [Platforms and release](physics/platforms.md)

# Audio

- [Audio overview](audio/README.md)
  - [Audio architecture](audio/architecture.md)

# UI

- [UI overview](ui/README.md)
  - [UI architecture](ui/architecture.md)
  - [Migrating from iced](ui/migration.md)

# Editor

- [Editor overview](editor/README.md)
  - [Editor architecture](editor/architecture.md)

# 2D

- [2D overview](2d/README.md)
  - [Vertex layout](2d/vertex-layout.md)
  - [World-anchored UI](2d/world-anchored-ui.md)

# Extending Ignit

- [Writing a module](extending/writing-a-module.md)
- [Replacing a subsystem backend](extending/replacing-a-backend.md)
- [Custom overlays and render layers](extending/overlays.md)

# CI and environments

- [CI and headless builds](ci/README.md)
- [Nix and NixOS](ci/nixos.md)
- [Containers](ci/containers.md)
- [Distrobox](ci/distrobox.md)

# Cookbook

- [Cookbook](cookbook/README.md)
  - [Spawn an entity](cookbook/spawn-an-entity.md)
  - [Change or remove components](cookbook/change-components.md)
  - [Change the world from a system](cookbook/commands.md)
  - [Keep track of an entity](cookbook/entity-handles.md)
  - [Use a resource](cookbook/resources.md)
  - [Write a system](cookbook/systems.md)
  - [Query components](cookbook/query-components.md)
  - [Send and consume events](cookbook/events.md)
  - [Group, parent, and attach objects](cookbook/transform-hierarchy.md)
  - [Add physics to an object](cookbook/add-physics.md)

# Reference

- [CLI reference](reference/cli.md)
- [Ignit.toml reference](reference/ignit-toml.md)
- [Feature flags](reference/feature-flags.md)
- [Asset conversion](reference/assets.md)
- [Performance reporting](reference/performance.md)
