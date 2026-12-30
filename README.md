# Roadkill

This is a viewer for Carmageddon resource files and models.

To load all models:

    $ cargo run

![Progress](https://dl.dropboxusercontent.com/s/8pgxmtmdl90090y/2017-09-08%20at%2019.06.png)

## Local model export (headless)

The exporter reads files you supply on your machine. It does not fetch game data or need an OpenGL display. Keep exports and original game data local; the project does not grant rights to game content.

Build with `cargo build --release`. Run the following from the repository root, substituting paths to your own prepared data (output directory must exist):

```sh
mkdir -p exports
cargo run --release -- --export /path/to/DATA/CARS/EXAMPLE.ENC exports/car.glb
cargo run --release -- --export /path/to/DATA/CARS/EXAMPLE.ENC exports/car.obj
cargo run --release -- --export-dat /path/to/DATA/MODELS/EXAMPLE.DAT exports/mesh.glb
```

- `--export` expects the original loader's **decoded** car descriptor in `DATA/CARS/*.ENC`, with sibling ACTORS, MODELS, MATERIAL, PIXELMAP and REG/PALETTES directories. It uses the highest-detail actor, named meshes, per-face materials and palette-remapped textures. Original encoded TXT files need preparation separately; this command does not decode them.
- `--export-dat` reads every mesh in the supplied DAT, preserving geometry, UVs and material names but **not resolving external textures or actor placement**. This mode is useful for inspecting individual model files.
- GLB is preferred: one binary file with actor nodes, transforms, shared meshes and embedded PNGs. OBJ bakes transforms into positions and writes an MTL and PNG sidecars next to the OBJ. In Blender use File > Import > glTF 2.0 or Wavefront OBJ.
- Normal data is omitted intentionally because the old mesh parser overwrites shared normals; the importing application can calculate normals. Texture alpha follows the existing palette decoder, not a verified BRender transparency implementation. OBJ does not preserve the actor hierarchy or alpha semantics; GLB uses an approximate nonmetallic material, not original rendering effects. Actor-level material overrides, animation, damage state and tracks are not supported. Existing parser limitations still apply; exact transform semantics and appearance require testing with real local data. Output files may be overwritten.
- Running without flags starts the existing viewer as before.

Synthetic exporter tests: `cargo test export::tests`.
