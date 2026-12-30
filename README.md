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


## Cockpit sprite inspection (headless, local files)

This mode is an offline sprite and layout inspector, not a driving simulation.
It consumes only a locally supplied copy of the game data. No assets are fetched,
and the program does not modify the inputs.

```sh
# Use the basename of a car descriptor that exists in the resolution folder.
cargo run --release -- --export-cockpit /path/to/DATA EXAMPLE exports/cockpit
# If the low-resolution descriptor lives directly in DATA/CARS, use '.':
cargo run --release -- --export-cockpit /path/to/DATA EXAMPLE exports/cockpit-low .
# Inspect an individual PIX without needing any car descriptor:
cargo run --release -- --export-pix /path/to/image.PIX /path/to/DRRENDER.PAL exports/sprite
```

Open `preview.html` from the output directory in a browser. The offline inspector
shows each exported PNG on a checkerboard, integer zoom, search and reference
filtering, source names, image dimensions, named cockpit-layer selection and layout metadata. It does not require
a web server or network access.

- The destination must be absent or empty. Output is not atomic: an unsupported
  image or I/O error can leave a partial directory; use a fresh path when retrying.
- Cockpit mode expects **decoded** resolution-specific descriptors in
  `DATA/<resolution>/CARS` (ENC preferred over TXT when no extension is specified).
  It searches resolution-specific PIXELMAP first, then DATA/PIXELMAP, and uses
  DATA/REG/PALETTES/DRRENDER.PAL. Filename resolution is case-insensitive.
  Encoded descriptors are rejected; use the Dethrace project's
  [text decoder](https://github.com/dethrace-labs/dethrace/blob/main/tools/decode_datatxt.py)
  on a local copy, preserving lines already in plain text. Direct PIX mode needs no descriptor.
- Output contains numbered RGBA PNGs and cockpit.json: references, dimensions,
  forward/left/right render rectangles, analog/digital instrument parameters,
  gear positions, hand frames, mirror/driver-camera rectangles, damage data
  when available, and optional resolution-independent head/camera metadata.
  Multi-image PIX files retain all images; references map to the exported entries.
- This mode supports tightly packed 8-bit indexed pixelmaps and 256-entry
  four-byte palettes only. Index 0 is transparent and the rest opaque.
  RGB565, padded data, nonstandard variant formats and original palette effects
  are not yet supported. Legacy chunk-parser limitations still apply.
- The preview is an individual-layer inspector, not a faithful cockpit compositor;
  coordinate origins, instrument frame slicing, lighting and mirror rendering
  are not simulated. Unknown tail metadata is retained as token rows.
- Format reference: Dethrace's loading.c and displays.c; no engine code or assets copied.

Run synthetic tests: `cargo test cockpit::tests`.
