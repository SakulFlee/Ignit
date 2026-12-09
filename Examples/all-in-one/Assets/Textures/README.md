# Generated textures

These textures are generated deterministically by
`Examples/all-in-one/examples/generate_marble.rs`. They are committed so the
example runs without a generation step.

Regenerate them from the workspace root:

```bash
cargo run -p template_all_in_one --example generate_marble
```

Check that the committed files still match the generator:

```bash
cargo run -p template_all_in_one --example generate_marble -- --check
```

`bash .ci/check-marble-texture.sh` runs the same check in CI. The comparison
allows a one-step 8-bit difference per channel so platform-specific
`sin`/`powf` rounding does not produce false failures.

| File | Contents |
|------|----------|
| `marble_albedo.png` | sRGB albedo, 2048×1024 |
| `marble_roughness.png` | Linear roughness in the red channel, 2048×1024 |

The all-in-one CLI template embeds copies of these files in
`Crates/cli/src/template/app/`; `.ci/test-templates.sh` keeps them in sync.
