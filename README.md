# Roadkill

This is a viewer for Carmageddon resource files and models.

To open BRRR Asset Studio:

    $ cargo run --release

The old all-car grid remains available with `cargo run -- --legacy-viewer`.

![Progress](https://dl.dropboxusercontent.com/s/8pgxmtmdl90090y/2017-09-08%20at%2019.06.png)

## Local model export (headless)

The exporter reads files you supply on your machine. It does not fetch game data or need an OpenGL display. Keep exports and original game data local; the project does not grant rights to game content.

Build with `cargo build --release`. Run the following from the repository root, substituting paths to your own local data (output directory must exist):

```sh
mkdir -p exports
cargo run --release -- --export /path/to/DATA/CARS/EXAMPLE.ENC exports/car.glb
cargo run --release -- --export /path/to/DATA/CARS/EXAMPLE.ENC exports/car.obj
cargo run --release -- --export-dat /path/to/DATA/MODELS/EXAMPLE.DAT exports/mesh.glb
```

- `--export` accepts a supported car descriptor in `DATA/CARS/*.TXT` or `*.ENC`, with sibling ACTORS, MODELS, MATERIAL, PIXELMAP and REG/PALETTES directories. It uses the highest-detail actor, named meshes, per-face materials and palette-remapped textures. Encoded lines are decoded in memory; source files remain untouched. Legacy vehicle layout limitations remain.
- `--export-dat` reads every mesh in the supplied DAT, preserving geometry, UVs and material names and attempts to resolve material/pixelmap references when the DAT resides inside DATA/MODELS. Same-stem MAT libraries are preferred; ambiguous materials are left unresolved. Actor placement is not applied in raw mode.
- GLB is preferred: one binary file with actor nodes, transforms, shared meshes and embedded PNGs. OBJ bakes transforms into positions and writes an MTL and PNG sidecars next to the OBJ. In Blender use File > Import > glTF 2.0 or Wavefront OBJ.
- Normal data is omitted intentionally because the old mesh parser overwrites shared normals; the importing application can calculate normals. Texture alpha follows the existing palette decoder, not a verified BRender transparency implementation. OBJ does not preserve the actor hierarchy or alpha semantics; GLB uses an approximate nonmetallic material, not original rendering effects. Actor-level material overrides, animation, damage state and tracks are not supported. Existing parser limitations still apply; exact transform semantics and appearance require testing with real local data. Output files may be overwritten.
- Running without flags starts Asset Studio; use `--legacy-viewer` for the old all-car grid.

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
- Cockpit mode accepts encoded or plaintext resolution-specific descriptors in
  `DATA/<resolution>/CARS` (ENC preferred over TXT when no extension is specified).
  It searches resolution-specific PIXELMAP first, then DATA/PIXELMAP, and uses
  DATA/REG/PALETTES/DRRENDER.PAL. Filename resolution is case-insensitive.
  Encoded lines are decoded in memory using the format documented by the Dethrace project's
  [text decoder](https://github.com/dethrace-labs/dethrace/blob/main/tools/decode_datatxt.py).
  If auxiliary layout data is unsupported, the three view images can still be inspected; the manifest reports the omitted metadata. Direct PIX mode needs no descriptor.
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


## Native desktop application

The default build includes a native Rust desktop UI (egui/eframe, OpenGL).
There is no web server and no game asset download.

```sh
cargo build --release
cargo run --release --bin brrr-app
```

On macOS, build a Finder-launchable, locally ad-hoc-signed app bundle:

```sh
bash scripts/package-macos.sh
open dist/BRRR.app
```

The packaging script targets macOS 12 by default; compatibility with macOS 12
and Apple Silicon must still be verified on a real machine. It is not notarized.
On Windows launch `target/release/brrr-app.exe` (no console); on Linux run
`target/release/brrr-app` from a file manager. Linux native dialogs require a
working desktop portal; path entry is also available for the source folder.

1. Click Open folder and select DATA (or its immediate parent).
2. Choose Vehicles, Meshes, Cockpits or Sprites and select an entry.
3. Orbit geometry with the mouse; for cockpits choose Look left, Forward or Look right, or inspect individual sprite frames at integer zoom. Each direction reports its original reference and why it is unavailable if it could not be loaded. Shared references intentionally open the same sprite.
4. Export using the right-side buttons. GLB/OBJ use save dialogs. PNG packages
   use a parent directory and create a fresh subdirectory automatically.

The geometry viewport uses a depth-tested orthographic CPU rasterizer for textured
faces, with nearest-neighbor repeat sampling, a geometry fallback and wireframe.
The preview is capped at 800 pixels on its longer axis and large meshes are
sampled for preview only. Exports use full source geometry. Texture resolution
for raw meshes searches local MAT/PIX files and DRRENDER.PAL; material ambiguity
or missing maps may produce flat faces. Raw indexed textures are treated as opaque;
assembled vehicles use the legacy palette decoder. Blended glass, original lighting,
material effects, exact game rendering and interactive cockpit compositing are not
implemented. Cockpits remain individual sprite layers; encoded TXT and ENC
descriptors are read without writing to the input folder. The legacy model record accepts BRender flags rather than requiring the constant 3. Parser compatibility with
all retail variants remains unverified; unsupported chunks report their ID and size. The GUI reports unresolved textures and
parser errors, and performs loading/export operations in a worker.
The standalone sprite mode allows choosing a different palette.
OBJ export can overwrite existing sidecars in the selected destination.

The CLI is retained, and a smaller build without the desktop UI is available:
```sh
cargo build --release --no-default-features --bin carma
cargo test --no-default-features --lib
```

The Package desktop app workflow builds macOS, Linux and Windows artifacts when enabled; see the Actions tab. A successful build is required before downloads appear.
