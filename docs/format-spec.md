# MSX — MidStroke eXtension
## Format Specification

*Tracks the binary format's actual `VERSION` byte (currently `2`) and this
repo's current `main` — kept up to date alongside the code, not written
once and left to drift. If something here disagrees with `core/msx-binary`
or `core/msx-ast`, the code is right; that's a doc bug, flag it.*

---

## Overview

MSX is a two-layer vector image format:

1. **Source layer** — A DixScript `.msx` file. The human-readable authoring surface.  
2. **Binary layer** — A compact typed-stream encoding of the evaluated scene graph, optionally MBFA-compressed.

The source layer is optional at runtime. A compiled binary `.msx` file is entirely self-contained and renders to SVG (or PNG, via `msx-render-cpu`/`msx-render-gpu`) without the original source.

---

## Why MSX?

SVG is XML. Nobody writes XML by hand for complex or parametric graphics. MSX source files are **DixScript** — the same `.mdix` format you already use for configs, now driving vectors. The key insight:

| SVG | MSX Source |
|---|---|
| Copy-paste the same `<circle>` 50 times | One QuickFunc `~dot(x,y,r,color)`, call it 50 times |
| No reusable components without JS | QuickFuncs compose freely, evaluated at compile time |
| Gradient/clip IDs must be manually unique | Defs are DixScript objects; IDs are data |
| Verbosity: ~1.2KB per annotated shape | Compact typed binary; MBFA compresses repeating structure |
| Zero compression on SVG | MBFA multi-fold LZ on binary coordinate + opcode streams |

---

## Source Format (DixScript Schema)

An `.msx` file is a valid DixScript file. The MSX compiler evaluates it and produces a `Scene` AST.

### Section contract

| Section | Required | Purpose |
|---|---|---|
| `@CONFIG` | No | Format version, metadata |
| `@ENUMS` | No | Named constants (BlendMode, LineCap, FillRule…) |
| `@QUICKFUNCS` | No | Parametric shape generators and component libraries |
| `@DATA` | **Yes** | Scene definition — canvas, defs, elements |

### `@DATA` top-level keys

```dixscript
@DATA(
  // Canvas — required
  scene: { width = <float>, height = <float>, background = <color> }

  // Optional viewbox
  viewbox: { min_x = <float>, min_y = <float>, width = <float>, height = <float> }

  // Optional gradient / pattern defs (referenced by elements via url(#id))
  defs::
    <def_object>...

  // Element tree — required
  elements::
    <element_object>...
)
```

---

## Element Objects

Every element is a DixScript object literal or a QuickFunc call that returns one.  
All elements share optional `id`, `transform`, and `style` keys.

### `rect`

```dixscript
{
  type   = "rect"
  x      = <float>           // top-left x
  y      = <float>           // top-left y
  width  = <float>
  height = <float>
  rx     = <float>?          // corner radius x (omit for sharp corners)
  ry     = <float>?          // corner radius y (defaults to rx if omitted)
  id        = <string>?
  transform = <transform>?
  style     = <style>
}
```

### `circle`

```dixscript
{
  type = "circle"
  cx   = <float>
  cy   = <float>
  r    = <float>
  id = <string>?  transform = <transform>?  style = <style>
}
```

### `ellipse`

```dixscript
{
  type = "ellipse"
  cx   = <float>   cy = <float>
  rx   = <float>   ry = <float>
  id = <string>?  transform = <transform>?  style = <style>
}
```

### `line`

```dixscript
{
  type = "line"
  x1 = <float>  y1 = <float>
  x2 = <float>  y2 = <float>
  id = <string>?  transform = <transform>?  style = <style>
}
```

### `polyline`

```dixscript
{
  type   = "polyline"
  points = [ [<float>, <float>] ... ]    // array of [x, y] pairs
  id = <string>?  transform = <transform>?  style = <style>
}
```

### `polygon`

Same as `polyline` but closed. `type = "polygon"`.

### `path`

```dixscript
{
  type = "path"
  d    = <string>     // standard SVG path data — M L H V C S Q T A Z (abs + rel)
  id = <string>?  transform = <transform>?  style = <style>
}
```

Supports interpolated strings for parametric paths:

```dixscript
d = $"M {cx - half} {cy} L {cx + half} {cy} Z"
```

### `text`

```dixscript
{
  type    = "text"
  x       = <float>
  y       = <float>     // baseline y
  content = <string>
  path         = <string>?   // path data: the glyphs follow it
  start_offset = <float>?    // with path, where the text starts along it, default 0
  id = <string>?  transform = <transform>?  style = <style>
}
```

With a `path`, the glyphs follow the first subpath of it, in the user space of the text. Each glyph stands on the path with the middle of its baseline, turned to the direction of the path there, and a glyph whose middle falls past either end is not drawn. The text starts `start_offset + x` along the path, moved by `text_anchor`, and `y` moves the baseline across the path, positive on the side away from the glyphs. Decoration lines, `writing_mode` and `dominant_baseline` do not apply to a text on a path.

### `group`

```dixscript
{
  type     = "group"
  elements = [ <element> ... ]     // recursive
  id        = <string>?
  transform = <transform>?
  style     = <style>?             // inheritable styles only; applied to all children
}
```

### `use`

Draws a second copy of another element, found by its `id`. The referenced element still draws at its own position. A reference to an id that does not exist draws nothing.

```dixscript
{
  type      = "use"
  href      = "#<id>"
  x         = <float>?
  y         = <float>?
  transform = <transform>?
}
```

### `image`

```dixscript
{
  type       = "image"
  source_ref = <string>?     // path, resolved relative to the source file — mutually exclusive with `data`
  data       = <string>?     // base64-encoded PNG or JPEG bytes, embedded inline
  x          = <float>       // anchor point's canvas position — NOT necessarily the
  y          = <float>       // rendered top-left corner; see `anchor` below
  width      = <float>
  height     = <float>
  anchor     = "top_left" | "top" | "top_right" | "left" | "center" | "right" | "bottom_left" | "bottom" | "bottom_right"?   // default "top_left"
  id = <string>?  transform = <transform>?  style = <style>
}
```

Embedded `data` is format-sniffed at parse time (PNG and JPEG magic bytes). Base64 that decodes to anything else is a parse error, unlike `audio`'s def below.

### `sdf`

A signed-distance-field shape tree — `tree` is a recursive node graph (primitives combined with union/subtract/intersect, optionally smoothed, optionally offset), evaluated per-pixel by every renderer rather than tessellated.

```dixscript
{
  type          = "sdf"
  tree          = <sdf_node>          // see below
  fill          = <paint>
  stroke        = <paint>?
  stroke_width  = <float>?
  id = <string>?  transform = <transform>?
}
```

`<sdf_node>` is one of:

```dixscript
{ type = "circle",   cx = <float>, cy = <float>, r = <float> }
{ type = "box",       x = <float>, y = <float>, width = <float>, height = <float>, corner_radius = <float>? }   // x, y is the top left corner
{ type = "line",      x1 = <float>, y1 = <float>, x2 = <float>, y2 = <float>, thickness = <float> }
{ type = "ring",      cx = <float>, cy = <float>, r = <float>, thickness = <float> }
{ type = "arc",       cx = <float>, cy = <float>, r = <float>, thickness = <float>, angle_start = <float>, angle_end = <float> }   // radians; set both
{ type = "union",            children = [ <sdf_node> ... ] }
{ type = "smooth_union",     children = [ <sdf_node> ... ], k = <float> }
{ type = "subtract",         a = <sdf_node>, b = <sdf_node> }
{ type = "smooth_subtract",  a = <sdf_node>, b = <sdf_node>, k = <float> }
{ type = "intersect",        a = <sdf_node>, b = <sdf_node> }
{ type = "smooth_intersect", a = <sdf_node>, b = <sdf_node>, k = <float> }
{ type = "offset",    child = <sdf_node>, amount = <float> }
```

### `splat`

A single 2D Gaussian splat — an elliptical falloff, not a hard-edged shape. Has no `transform` field (position/rotation are its own explicit fields instead).

```dixscript
{
  type     = "splat"
  x        = <float>            // center
  y        = <float>
  sigma_x  = <float>             // standard deviation along the local x axis
  sigma_y  = <float>             // standard deviation along the local y axis
  rotation = <float>             // radians
  color    = <color>             // peak color at center — the fallback every renderer uses
  opacity  = <float>
  fill     = <paint>?            // overrides `color` where present; see msx-ast's own doc for how the two interact
  id = <string>?
}
```

### `layer`

An isolated compositing group: children render into their own offscreen buffer (cleared to transparent, not the canvas background) before that buffer composites onto its parent at `opacity`, through `blend_mode`, with `effects` applied first. This is where blend modes, post-processing effects, and clip live — an ordinary `group` has none of these.

```dixscript
{
  type       = "layer"
  elements   = [ <element> ... ]
  blend_mode = "normal" | "multiply" | "screen" | "overlay" | "add" | "soft_light"
             | "hard_light" | "difference" | "exclusion" | "darken" | "lighten"
             | "subtract" | "divide" | "color_dodge" | "color_burn" | "hue"
             | "saturation" | "color" | "luminosity" | "plus_lighter"   // default "normal"
  opacity    = <float>?                                     // default 1.0
  clip       = <bool>?                                      // clip children to this layer's pixel footprint; default false
  z_index    = <float>?                                     // paint order among SIBLING top-level Layers only — see note below
  effects = [
    { type = "blur", radius = <float> }
    { type = "drop_shadow",  offset_x = <float>, offset_y = <float>, blur_radius = <float>, color = <color>, opacity = <float> }
    { type = "inner_shadow", offset_x = <float>, offset_y = <float>, blur_radius = <float>, color = <color>, opacity = <float> }
    { type = "outer_glow",   color = <color>, blur_radius = <float>, spread = <float>, opacity = <float> }
    { type = "inner_glow",   color = <color>, blur_radius = <float>, opacity = <float> }
    { type = "blur_xy",      rx = <float>, ry = <float> }                                  // wire version 3
    { type = "color_matrix", values = [<20 floats>], linear = <bool>? }                    // wire version 3
    { type = "graph", nodes = [ <filter node>, ... ] }                                     // wire version 3, see the layer guide
    ...
  ]
  id = <string>?  transform = <transform>?
}
```

**Rendering support today:** all three renderers (SVG/CPU/GPU) agree on Layer nesting semantics (a nested Layer's own z_index/opacity resolve at its own level first, then the parent participates as one unit in its sibling list) and on shader fills reaching shapes inside a Layer. `blend_mode`, `Effect::Blur`, `Effect::BlurXY` and `Effect::ColorMatrix` are implemented on GPU; `DropShadow`/`InnerShadow`/`OuterGlow`/`InnerGlow` and `Graph` are not yet. A Layer using one of those renders today exactly as if that effect weren't present, on GPU specifically (CPU implements all eight).

`z_index` is purely relative: only compared against other top-level Layers, never against ordinary (non-Layer) elements, which always draw before every Layer regardless of z_index. Ties break by document order (a stable sort, same convention as CSS `z-index`).

---

## Def Objects

Defined in the `defs::` group array. Referenced via `"url(#id)"` in paint values.

### `linear_gradient`

```dixscript
{
  type = "linear_gradient"
  id   = <string>
  x1   = <float>    // a fraction of the bounding box of the element that uses the gradient, or a local coordinate with units = "user_space"
  y1   = <float>
  x2   = <float>
  y2   = <float>
  units     = <string>?  // "object_bounding_box" (default) | "user_space"        (version 3)
  spread    = <string>?  // "pad" (default) | "reflect" | "repeat"               (version 3)
  transform = <string>?  // SVG transform list, applied inside the units          (version 3)
  stops = [
    { offset = <float>, color = <color>, opacity = <float> }
    ...
  ]
}
```

### `radial_gradient`

```dixscript
{
  type = "radial_gradient"
  id   = <string>
  cx   = <float>    // center x, 0.0..1.0
  cy   = <float>    // center y
  r    = <float>    // radius
  fx   = <float>?   // focal point x (defaults to cx)
  fy   = <float>?
  fr   = <float>?   // radius of the focal circle, 0 when absent or not above 0     (version 3)
  units     = <string>?  // as for linear_gradient                                (version 3)
  spread    = <string>?                                                           // (version 3)
  transform = <string>?                                                           // (version 3)
  stops = [ ... ]
}
```

### `conic_gradient`

Sweeps stops around a center point, starting at `angle` (degrees). The SVG renderer has no conic gradient and draws nothing for a fill that references one.

```dixscript
{
  type  = "conic_gradient"
  id    = <string>
  cx    = <float>
  cy    = <float>
  angle = <float>
  stops = [ ... ]
}
```

### `shader`

A `Def::Shader` — real WGSL, executed only by `msx-render-gpu` (the `gpu` Cargo feature). Every other renderer paints `fallback_color` wherever this shader is referenced as a fill.

```dixscript
{
  type          = "shader"
  id            = <string>
  source_ref    = <string>          // path to a .wgsl file, resolved relative to the source file
  entry_point   = <string>?         // fragment shader entry point name, default "fs_main"
  fallback_color = <color>          // what CPU/SVG paint instead
  uniforms = [
    { name = <string>, type = "float", value = <float> }
    { name = <string>, type = "vec2",  value = [<float>,<float>] }
    { name = <string>, type = "vec3",  value = [<float>,<float>,<float>] }
    { name = <string>, type = "vec4",  value = [<float>,<float>,<float>,<float>] }
    ...
  ]
}
```

### `audio`

A `Def::Audio` — has no canvas position (it's a resource, not a drawable element). Nothing in this project currently plays audio; see the CLI Reference's `extract-media` entry for the one way to get the bytes back out today.

```dixscript
{
  type       = "audio"
  id         = <string>
  source_ref = <string>?      // path to a .wav/.ogg/.mp3, mutually exclusive with `data`
  data       = <string>?      // base64-encoded audio bytes, embedded inline
}
```

Both `source_ref` and `data` go through the same `MediaSource` machinery `Element::Image` uses (see below) — a def or element is `MediaSource::FileRef(path)` or `MediaSource::Embedded(bytes)`, never both. Unlike images, audio parsing does **not** format-sniff the decoded bytes at parse time — there's no render-time failure mode to protect against yet, since nothing renders (or plays) audio.

---

## Style Object

All keys are optional. Unset keys fall back to the defaults below. Style set on a group reaches its children in SVG output only.

```dixscript
{
  fill              = <paint>        // default "black"
  stroke            = <paint>        // default "none"
  stroke_width      = <float>        // default 1.0
  opacity           = <float>        // 0.0..1.0, default 1.0
  fill_opacity      = <float>?
  stroke_opacity    = <float>?
  fill_rule         = "nonzero" | "evenodd"
  stroke_linecap    = "butt" | "round" | "square"
  stroke_linejoin   = "miter" | "round" | "bevel"
  stroke_miterlimit = <float>?
  stroke_dasharray  = [<float> ...]?
  stroke_dashoffset = <float>?
  font_size         = <float>?
  font_family       = <string>?
  font_weight       = "normal" | "bold" | <int>?
  font_style        = "normal" | "italic" | "oblique"
  writing_mode      = "horizontal-tb" | "vertical-rl"   // also tb, tb-rl, vertical-lr, lr, lr-tb, rl, rl-tb
  letter_spacing    = <float>?       // user units after every glyph
  word_spacing      = <float>?       // user units after every word separator, on top of letter_spacing
  text_decoration   = <string>?      // "underline", "overline", "line-through" in a list, or "none"
  text_anchor       = "start" | "middle" | "end"
  dominant_baseline = <string>?
  visibility        = "visible" | "hidden"
  display           = "inline" | "none"
}
```

**Paint values:**

| Syntax | Meaning |
|---|---|
| `"none"` | Transparent / no paint |
| `"#rgb"` or `"#rrggbb"` | Opaque hex color |
| `"#rrggbbaa"` | Hex color with alpha |
| `"rgb(r, g, b)"` | Functional RGB |
| `"rgba(r, g, b, a)"` | Functional RGBA |
| `"url(#id)"` | Reference to a gradient or shader def |
| `"currentColor"` | Inherited color value |
| `black`, `white`, `red`, `green`, `blue` | Five built-in color names |

---

## Transform Values

As a string (SVG syntax):

```
"translate(tx, ty)"
"scale(sx)"  |  "scale(sx, sy)"
"rotate(deg)"  |  "rotate(deg, cx, cy)"
"skewX(deg)"  |  "skewY(deg)"
"matrix(a, b, c, d, e, f)"
```

Or as a DixScript object:

```dixscript
{ type = "translate",  x = <float>, y = <float> }
{ type = "scale",      x = <float>, y = <float> }
{ type = "rotate",     angle = <float>, cx = <float>?, cy = <float>? }
{ type = "matrix",     a = <float>, b = <float>, c = <float>, d = <float>, e = <float>, f = <float> }
{ type = "skew_x",     angle = <float> }
{ type = "skew_y",     angle = <float> }
```

Or as an array for chained transforms (applied right-to-left):

```dixscript
transform = [
  { type = "rotate", angle = 45 }
  { type = "translate", x = 100, y = 0 }
]
```

---

## Path Command String

The `d` string in `path` elements follows standard SVG path syntax.

| Command | Absolute | Relative | Arguments |
|---|---|---|---|
| Move to | `M` | `m` | `x y` |
| Line to | `L` | `l` | `x y` |
| Horizontal line | `H` | `h` | `x` |
| Vertical line | `V` | `v` | `y` |
| Cubic bezier | `C` | `c` | `cx1 cy1 cx2 cy2 x y` |
| Smooth cubic | `S` | `s` | `cx2 cy2 x y` |
| Quadratic bezier | `Q` | `q` | `cx cy x y` |
| Smooth quadratic | `T` | `t` | `x y` |
| Arc | `A` | `a` | `rx ry x-rotation large-arc-flag sweep-flag x y` |
| Close path | `Z` | `z` | — |

MSX source supports DixScript interpolated strings for parametric paths:

```dixscript
@QUICKFUNCS(
  ~arrow<object>(x1, y1, x2, y2, color) {
    let dx = x2 - x1;
    let dy = y2 - y1;
    return {
      type  = "path"
      d     = $"M {x1} {y1} L {x2} {y2} L {x2 - dx * 0.2} {y2 - dy * 0.2 - 8}"
      style = { fill = "none", stroke = color, stroke_width = 2.0,
                stroke_linecap = "round", opacity = 1.0 }
    }
  }
)
```

---

## Binary Format

### File Header (32 bytes)

| Offset | Size | Field | Type | Notes |
|---|---|---|---|---|
| 0 | 4 | magic | `[u8; 4]` | `0x4D 0x53 0x58 0x00` — "MSX\0" |
| 4 | 1 | version | `u8` | `4`, the version of MSX 1.0. Writers write `4`. A reader accepts `2` to `4` and refuses anything else. Version 4 is the first whose records carry their byte length; versions 2 and 3 have none and are still read. See "Records and versioning" below. |
| 5 | 1 | compress | `u8` | `0`=none `1`=mbfa |
| 6 | 1 | flags | `u8` | bit0=has_viewbox bit1=has_metadata bit2=has_defs bit3=has_animations |
| 7 | 1 | reserved | `u8` | zero |
| 8 | 4 | width | `f32 LE` | canvas width in user units |
| 12 | 4 | height | `f32 LE` | canvas height in user units |
| 16 | 4 | elem_count | `u32 LE` | top-level element count |
| 20 | 4 | str_pool_len | `u32 LE` | string pool byte length |
| 24 | 4 | def_count | `u32 LE` | def count (gradients, shaders, audio) |
| 28 | 4 | reserved | `[u8; 4]` | zeros |

#### Records and versioning

From version 4, the version of MSX 1.0, every def, element, layer effect and animation track is a record that carries its byte length:

```
def, element, layer effect:  [u8 tag] [u32 length] [body, length bytes]
animation track:             [u32 length] [body, length bytes]
```

The body is what versions 2 and 3 write after the tag, and for a track the whole track. A record inside another record, such as a group child or a layer effect, counts toward the length of the outer one.

A reader handles each record in this way:

- It reads the body. When the body ends before the length does, the reader skips the rest. A later version may add fields at the end of a body, and an older reader ignores them.
- When the body holds a value the reader does not know, such as a new tag, filter op, animated property, paint kind, transform kind or flag bit, the reader skips the whole record and reports it. The rest of the scene decodes as written.
- When the body runs past its length, or the length runs past the end of the data, the file is damaged and the reader refuses it.

The skip applies to the innermost record that holds the unknown value: an unknown filter op drops that one layer effect, and an unknown element inside a group drops that one child. The counts in the header and in a group or layer stay the counts written, so a reader that skipped records holds fewer items than the counts say.

Changes after 1.0 follow these rules:

- New element, def and effect tags, filter ops, animated properties and fields at the end of a body need no new version. A 1.0 reader skips what it does not know.
- A new optional section goes after the animation section, behind a header flag bit that is not used yet. A reader ignores flag bits it does not know and the bytes after the last section it reads.
- A change to the meaning of bytes a 1.0 reader already reads needs a new version, and a reader refuses a version newer than it knows.

Versions 2 and 3 have no record lengths, so a reader cannot find where such a record ends. It reads them as before and refuses a value it does not know. Each version added:

| Version | Adds |
|---|---|
| 2 | `Sdf`, `Splat`, `Layer` and `ConicGradient` tags |
| 3 | The style extension block: `fill_opacity`, `stroke_opacity`, `dominant_baseline`, `letter_spacing`, `word_spacing`, `text_decoration`, `font_style` and `writing_mode`. Gradient `units`, `spread`, `transform` and, for a radial gradient, `fr`, in tags `0x13` and `0x14`. The ten animation style channels, `property` bytes 7 to 16, and the eleven geometry channels, bytes 17 to 27. The layer effects `BlurXY`, `ColorMatrix` and `Graph`, effect tags `0x05`, `0x06` and `0x07`. A text on a path, element tag `0x15` |
| 4 | Record lengths on defs, elements, layer effects and animation tracks. Unknown values inside a record skip that record. The tags, fields and flags are those of version 3 |

### Payload Layout (after header; optionally MBFA-compressed as a unit)

```
Background RGBA     4 bytes      [u8 r][u8 g][u8 b][u8 a]
Viewbox             16 bytes     [f32 min_x][f32 min_y][f32 w][f32 h]   (only if flags.bit0)
String pool         variable     [u16 count] ([u16 byte_len][utf8 bytes])*
Def section         variable     def_count × def
Element stream      variable     elem_count × element, then [u8 0xFF]  (TAG_END sentinel)
Animation section    variable     only if flags.bit3 — see "Animation Section" below
```

The `TAG_END` sentinel is always written after the element stream, regardless of whether an animation section follows — decoding always reads exactly `elem_count` elements (never scans for the sentinel) and then consumes that one byte before deciding, from `flags.bit3`, whether to read further.

### Element Type Tags

| Tag | Element | Since |
|---|---|---|
| `0x00` | Rect | v0.1 |
| `0x01` | Circle | v0.1 |
| `0x02` | Ellipse | v0.1 |
| `0x03` | Line | v0.1 |
| `0x04` | Polyline | v0.1 |
| `0x05` | Polygon | v0.1 |
| `0x06` | Path | v0.1 |
| `0x07` | Text | v0.1 |
| `0x08` | Group | v0.1 |
| `0x09` | Use | v0.1 |
| `0x0A` | LinearGradient (def only) | v0.1 |
| `0x0B` | RadialGradient (def only) | v0.1 |
| `0x0C` | ConicGradient (def only) | v0.2 |
| `0x0D` | Sdf | v0.2 |
| `0x0E` | Splat | v0.2 |
| `0x0F` | Layer | v0.2 |
| `0x10` | Shader (def only) | v0.3 |
| `0x11` | Image | v0.4 |
| `0x12` | Audio (def only) | v0.4 |
| `0x13` | LinearGradient with units, spread or transform (def only) | wire version 3 |
| `0x14` | RadialGradient with units, spread or transform (def only) | wire version 3 |
| `0x15` | Text on a path | wire version 3 |
| `0xFF` | End sentinel | v0.1 |

("Since" tracks when each tag was added to `tags.rs`, not the file-header `version` byte — see "Records and versioning" above for why those two numbers don't move together.)

### Element Wire Format

```
[u8  tag]
[u32 length]          version 4 and later: the byte count of the rest of the record
[u8  id_flags]        bit0 = has_id   bit1 = has_transform
[u16 id_str_idx]      (only if id_flags.bit0)
[transform block]     (only if id_flags.bit1)
[geometry fields]     (tag-specific — see below)
[style block]         (most tags — Sdf and Splat use `fill`/`stroke` paint fields directly instead, Layer has none)
```

`Splat` (`0x0E`) has no `transform` field on the AST at all, so it skips the shared `id_flags` header entirely in favor of a simpler one: `[u8 has_id] [u16 id_str_idx if has_id]`.

#### Geometry fields by tag

| Tag | Fields (all f32 LE unless noted) |
|---|---|
| `0x00` Rect | `x y width height rx ry` |
| `0x01` Circle | `cx cy r` |
| `0x02` Ellipse | `cx cy rx ry` |
| `0x03` Line | `x1 y1 x2 y2` |
| `0x04` Polyline | `[u32 count] [f32 x y]*` |
| `0x05` Polygon | `[u32 count] [f32 x y]*` |
| `0x06` Path | `[u32 cmd_bytes] [path_command]*`, then `[u32 d_bytes] [u8 d]*`: the byte length of the commands, the commands, and the source `d` text as UTF-8 for an exact round trip, outside the string pool |
| `0x07` Text | `[u16 str_idx] [f32 x] [f32 y]` |
| `0x08` Group | `[u32 child_count] [element]*`, then the style block, empty for a group without a style |
| `0x09` Use | `[u16 href_str_idx] [f32 x] [f32 y]`. No style block |
| `0x0A` LinearGradient | `[u16 id_str_idx] [f32 x1 y1 x2 y2] [u16 stop_count] [stop]*` |
| `0x0B` RadialGradient | `[u16 id_str_idx] [f32 cx cy r fx fy] [u16 stop_count] [stop]*` |
| `0x0C` ConicGradient | `[u16 id_str_idx] [f32 cx cy angle] [u16 stop_count] [stop]*` |
| `0x0D` Sdf | `[sdf_tree] [paint fill] [u8 has_stroke] ([paint stroke] [f32 stroke_width] if has_stroke)` — note: no style block, `fill`/`stroke` are direct paint fields |
| `0x0E` Splat | `[f32 x y sigma_x sigma_y rotation] [u8 r g b a] [f32 opacity] [u8 has_fill] ([paint fill] if has_fill)` |
| `0x0F` Layer | `[u8 blend_mode] [f32 opacity] [u8 flags] [u16 effect_count] [effect]* [u32 child_count] [element]* [f32 z_index]`, then `[u32 count] [element]*` for the clip path when flags bit 1 is set, and `[u32 count] [element]*` for the mask when flags bit 2 is set. Flags: bit 0 `clip`, bit 1 clip path follows, bit 2 mask follows, bit 3 the mask is `alpha`. Bits 4 to 7 are unused, and a reader skips a layer that sets one. No style block |
| `0x10` Shader | `[u16 id_str_idx source_ref_str_idx entry_point_str_idx] [u8 r g b a fallback_color] [u16 uniform_count] ([u16 name_str_idx] [uniform_value])*` |
| `0x11` Image | `[media_source] [f32 x y width height] [u8 anchor]`, then the shared style block |
| `0x12` Audio | `[u16 id_str_idx] [media_source]` — no style block, def only |
| `0x13` LinearGradient (v3) | as `0x0A`, then `[u8 flags] [transform]?` |
| `0x14` RadialGradient (v3) | as `0x0B`, then `[u8 flags] [transform]?` |
| `0x15` Text on a path (v3) | as `0x07`, then `[u32 cmd_bytes] [path_command]*` as in `0x06` and `[f32 start_offset]`, and last the shared style block. A reader older than version 3 stops at the unknown tag instead of drawing the text flat |

The flags byte of `0x13` and `0x14`: bit 0 is set for `user_space` units, bits 1 and 2 hold the spread (0 pad, 1 reflect, 2 repeat, 3 is invalid), bit 3 says that a transform follows, in the same encoding as an element transform, and bit 4 (radial only) says that an `f32` focal radius follows the transform. A linear gradient with bit 4 set is invalid. The other bits are 0. A gradient that uses none of these, with no `fr` either, is written with `0x0A` or `0x0B`, so its bytes and the file version are as before.

#### Gradient stop

```
[f32 offset]      0.0..1.0
[u8  r g b a]
```

#### Shader uniform value

```
[u8 type]
  0x00  Float   [f32]
  0x01  Vec2    [f32 x y]
  0x02  Vec3    [f32 x y z]
  0x03  Vec4    [f32 x y z w]
```

#### MediaSource encoding

Shared by `Image` and `Audio` — one or the other, never both, decoded at read time only from the discriminant byte:

```
[u8 kind]
  0x00  FileRef    [u16 path_str_idx]                    // through the shared string pool
  0x01  Embedded   [u32 byte_len] [u8 bytes]*             // NOT the string pool — see note below
```

Embedded bytes use their own `u32`-length-prefixed block rather than the string pool: the pool is `u16`-length-prefixed per entry (65,535-byte ceiling per string), which is fine for paths/ids but would silently truncate a real embedded image or audio file past that size. base64 **decoding** happens only in `msx-parser` (source → bytes, at parse time); base64 **re-encoding** happens only in `msx-render-svg` (bytes → `data:` URI, at SVG-emit time) — the binary format itself and every other renderer only ever handle raw bytes.

#### SDF tree encoding (`sdf_tree`)

A recursive node graph — combinators recurse into their own child node(s) inline, no separate length prefix needed since each node's own tag determines how many more nodes follow.

```
[u8 tag]
  0x00  Circle           [f32 cx cy r]
  0x01  Box              [f32 cx cy hx hy] [u8 has_corner_radius] ([f32 corner_radius] if present)
  0x02  Line             [f32 x1 y1 x2 y2 thickness]
  0x03  Ring             [f32 cx cy r thickness]
  0x04  Arc              [f32 cx cy r thickness start_angle sweep_angle]
  0x05  Union            [sdf_tree a] [sdf_tree b]
  0x06  SmoothUnion      [sdf_tree a] [sdf_tree b] [f32 k]
  0x07  Subtract         [sdf_tree a] [sdf_tree b]
  0x08  SmoothSubtract   [sdf_tree a] [sdf_tree b] [f32 k]
  0x09  Intersect        [sdf_tree a] [sdf_tree b]
  0x0A  SmoothIntersect  [sdf_tree a] [sdf_tree b] [f32 k]
  0x0B  Offset           [sdf_tree node] [f32 amount]
```

#### Effect encoding

```
[u8 tag] [u32 length, version 4 and later]
  0x00  Blur          [f32 radius]
  0x01  DropShadow    [f32 offset_x offset_y blur_radius] [u8 r g b a color] [f32 opacity]
  0x02  InnerShadow   [f32 offset_x offset_y blur_radius] [u8 r g b a color] [f32 opacity]
  0x03  OuterGlow     [u8 r g b a color] [f32 blur_radius spread opacity]
  0x04  InnerGlow     [u8 r g b a color] [f32 blur_radius opacity]
  0x05  BlurXY        [f32 rx ry]                                  version 3
  0x06  ColorMatrix   [u8 flags: bit0 linear] [f32 x 20 values]    version 3
  0x07  Graph         [u16 node count] [node]...                   version 3

  node:    [u8 op] [u8 flags: bit0 linear, bit1 has region] [f32 x 4 region x y w h, when bit1] [payload]
  input:   [u8 kind: 0 source graphic, 1 source alpha, 2 node] [u16 index, when kind 2]
  payload: 0 Flood      [u8 r g b a]
           1 Composite  [input] [input] [u8 operator: 0 over 1 in 2 out 3 atop 4 xor 5 arithmetic] [f32 k1 k2 k3 k4, when 5]
           2 Merge      [u8 count] [input]...
           3 Blend      [input] [input] [u8 BlendMode]
           4 Offset     [input] [f32 dx dy]
           5 Blur       [input] [f32 rx ry]
           6 ColorMatrix [input] [f32 x 20]
           7 ComponentTransfer [input] 4 x [u8 tag: 0 identity 1 table 2 discrete 3 linear 4 gamma] and
                        table, discrete [u16 n] [f32 x n]; linear [f32 slope intercept]; gamma [f32 amplitude exponent offset]
           8 Morphology [input] [u8 operator: 0 erode 1 dilate] [f32 rx ry]
           9 Tile       [input]
          10 ConvolveMatrix [input] [u16 columns] [u16 rows] [f32 x columns*rows kernel] [f32 divisor] [f32 bias]
                        [u16 target_x] [u16 target_y] [u8 flags: bits 0-1 edge mode 0 duplicate 1 wrap 2 none, bit 2 preserve alpha]
          11 Turbulence [u8 flags: bit 0 fractal noise, bit 1 stitch] [f32 base_x] [f32 base_y] [u8 octaves] [u32 seed, two's complement]
          12 DisplacementMap [input] [input map] [f32 scale_x] [f32 scale_y] [u8 channels: bits 0-1 x channel, bits 2-3 y channel, 0 r 1 g 2 b 3 a]
          13 Lighting [input] [u8 flags: bit 0 specular, bits 1-2 light 0 distant 1 point 2 spot, bit 3 a spot has a cone] [u8 r] [u8 g] [u8 b]
                      [f32 surface_scale] [f32 constant] [f32 exponent, specular only] [light: distant f32 azimuth, f32 elevation;
                      point f32 x, y, z; spot f32 x, y, z, at_x, at_y, at_z, focus and f32 cone with bit 3]
```

A `Graph` is a list of primitives where each reads the layer pixels or the result of an earlier one, and the result of the last one replaces the layer. A node can read only nodes before it. The reader refuses a graph with more than 256 nodes, a node that reads a later one, a merge of more than 64 inputs, a transfer table of more than 1024 values, a region without area and a number that is not finite. `Flood` fills its region with the color and its alpha is the flood opacity. `Composite` takes the first input as `in` and the second as `in2`, and `Blend` draws the first input over the second. A node works on linear light when its `linear` flag is set. It converts what it reads to that space first, except for `Flood` and `Offset`, which keep the space of what they hold. A region clears everything outside it. The graph is in the units of the layer and follows its transform. A convolve matrix of more than 1024 values, a kernel that does not hold `columns * rows` values, a divisor of zero, a target outside the kernel and a negative morphology radius are refused the same way.
`ColorMatrix` holds a 4x5 matrix row major: the rows give the new red, green, blue and alpha, and the columns weigh the old red, green, blue, alpha and a constant. It works on straight (not premultiplied) channels in 0 to 1 and the results are held to 0 to 1. With the `linear` flag the red, green and blue go through linear light for the matrix and back. Both effects need version 3 or later.

`Morphology` takes the smallest (erode) or the largest (dilate) premultiplied value of each channel in a window of `2 * ceil(r)` pixels per axis, from `ceil(r)` before the pixel to `ceil(r) - 1` after it. A radius of zero or less leaves its axis alone, and a window that reaches past the region covers all of the line. The work stays inside the region of the node, and what lies outside it counts for nothing. `Tile` repeats the region of the node it reads over the whole layer, and an input without a region is the whole layer, which tiles to itself. `ConvolveMatrix` sums the kernel, turned half a turn as in a convolution, times the neighbors, divides by `divisor` and adds `bias`, with the kernel cell `target_x`, `target_y` on the pixel. The edge mode decides what lies beyond the region of the node: the nearest pixel, the region repeated, or transparent black. With `preserve_alpha` the alpha is kept and the colors are convolved on straight values.

`Turbulence` has no input. It makes the noise of the Perlin code of the SVG 1.1 specification in the four channels, from the seed, with the lattice set up as that code does (the redraw of Filter Effects 1 is left out, as in the browsers and resvg). The frequencies are cycles per unit of the layer and may not be negative, and a renderer reads the noise at the top left corner of each pixel. Fractal noise sums the octaves and maps the sum to 0 to 1, turbulence sums their absolute values. A renderer draws at most 24 octaves. With the stitch flag the noise tiles over the region of the node, and a node without a region tiles over the whole layer. `DisplacementMap` reads `input` from `scale * (channel - 0.5)` pixels away, rounded half away from zero, where the x and y channel come from the map on straight values, and a place outside the layer reads as transparent. A negative scale turns the direction around. The map is read in the space of the node and the result keeps the space of `input`. The reader refuses unknown flag bits and unknown channel bits, and a negative or non finite frequency. The origin that a renderer needs for the noise is not stored: it is where the layer origin lies on the pixels.

`Lighting` is `feDiffuseLighting` and `feSpecularLighting`. The alpha of the input is a surface that is `surface_scale` units high where it is opaque, and the light shades it. Its normals come from the Sobel kernels of Filter Effects 1 with the edge kernels of the rectangle of the node, so a node works on the pixels of its own region. The light is `distant` (a direction from `azimuth` and `elevation` in degrees), `point`, or `spot` (a position, the point it aims at, the exponent `focus` and an optional half angle `cone` in degrees, whose edge is anti-aliased over one pixel). The positions are in the units of the layer. The color is read in the space of the node. Diffuse light is opaque and its color is the light color times `constant` times the dot product of normal and light. Specular light uses the halfway vector between the light and an eye at (0, 0, 1), raised to `exponent`, and its alpha is its largest color with the colors already premultiplied by it. A renderer needs the pixels per unit of the layer on each axis (negative where the layer is flipped) and the place of the layer origin in pixels, which are not stored. A zero scale lights nothing. The reader refuses unknown flag bits, the light kind 3, and a cone on a light that is not a spot.

#### BlendMode byte values

`Normal` is the `#[default]` (byte `0`). This exact numbering is what a `Layer`'s `blend_mode` field serializes to, and is also what GPU's blend shader receives directly as its `mode` uniform — no remapping table between the wire format and the shader.

| Byte | Mode | Byte | Mode |
|---|---|---|---|
| 0 | Normal | 7 | Difference |
| 1 | Multiply | 8 | Exclusion |
| 2 | Screen | 9 | Darken |
| 3 | Overlay | 10 | Lighten |
| 4 | Add | 11 | Subtract |
| 5 | SoftLight | 12 | Divide |
| 6 | HardLight | 13 | ColorDodge |
| 14 | ColorBurn | 15 | Hue |
| 16 | Saturation | 17 | Color |
| 18 | Luminosity | 19 | PlusLighter |

A decoder that does not know a byte reads it as `Normal`, so files that use bytes 13 to 19 still open in older readers and draw those layers without blending.

### Animation Section

Only present when header `flags.bit3` (has_animations) is set — gated on whether the scene has any non-default animation-related state (`duration`, `loop_mode`, or a non-empty `animations` list), not on whether the scene is *currently* animated in the rendering sense (a `duration`/`loop_mode` explicitly authored alongside zero real keyframe tracks still round-trips through this section — that's a fidelity guarantee, not a rendering one).

```
[f32 duration]
[u8  loop_mode]            0=Once  1=Loop  2=PingPong  (#[default] = Once)
[u16 track_count]
  track:
    [u32 length]                // version 4 and later: the byte count of the rest of the track
    [u16 target_id_str_idx]     // through the shared string pool
    [u8  property]              // AnimatedProperty discriminant
    [u16 keyframe_count]
      keyframe:
        [f32 time]
        [f32 value]
        [u8  easing]             // Easing discriminant
```

The `property` byte is the `AnimatedProperty` discriminant:

| Byte | Source name | Unit | Wire version |
|---|---|---|---|
| 0, 1 | `translate_x`, `translate_y` | pixels | 2 |
| 2, 3 | `scale_x`, `scale_y` | multiplier | 2 |
| 4 | `rotate` | degrees | 2 |
| 5 | `opacity` | multiplier | 2 |
| 6 | `z_index` | sort key | 2 |
| 7 to 10 | `fill_r`, `fill_g`, `fill_b`, `fill_a` | 0 to 255 | 3 |
| 11 to 14 | `stroke_r`, `stroke_g`, `stroke_b`, `stroke_a` | 0 to 255 | 3 |
| 15 | `stroke_width` | user units, 0 or more | 3 |
| 16 | `dash_offset` | user units | 3 |
| 17, 18 | `width`, `height` | user units, 0 or more | 3 |
| 19, 20 | `rx`, `ry` | user units, 0 or more | 3 |
| 21 | `r` | user units, 0 or more | 3 |
| 22 to 25 | `x1`, `y1`, `x2`, `y2` | user units | 3 |
| 26, 27 | `dash_array_0`, `dash_array_1` | user units, 0 or more | 3 |

The track layout does not change for the style channels. Bytes 7 to 27 need version 3 or later. A version 4 reader that meets a byte it does not know skips that track. The style channels replace the value on the shape and do not combine with it, the Style channels section of the Keyframe animation guide explains the rules.

`target_id` goes through the shared string pool rather than being inlined — several properties on the same element each get their own track, so the same id repeats often enough that pool dedup is worth it, same reasoning as `MediaSource::FileRef` paths.

**Rendering support:** `msx-anim::resolve_at_time` reads this data to drive `msx-viewer`'s live keyframe playback and `msx animate`'s GIF export. It does not drive the GPU shader `time` uniform — that's a separate clock (see `msx animate-gpu` in the CLI Reference below), and live GPU playback in the viewer hasn't been started.

### Style Block

```
[u8 present_flags]
  bit 0 = fill present
  bit 1 = stroke present
  bit 2 = opacity present
  bit 3 = stroke_width present
  bit 4 = fill_rule, linecap, linejoin or miterlimit present
  bit 5 = font fields present
  bit 6 = dash array or dash offset present
  bit 7 = visibility / display present, or an extension block (version 3)

[paint]                     if bit 0   (fill)
[paint]                     if bit 1   (stroke)
[f32]                       if bit 2   (opacity)
[f32]                       if bit 3   (stroke_width)
[u8 fill_rule]              if bit 4   (0=nonzero  1=evenodd  0xFF=unset)
[u8 linecap]                           (0=butt 1=round 2=square  0xFF=unset)
[u8 linejoin]                          (0=miter 1=round 2=bevel  0xFF=unset)
[f32 miterlimit]                       (NaN=unset)
[u16 font_size_x100]        if bit 5   (stored as integer × 100, 0xFFFF=unset)
[u16 font_family_str_idx]              (the empty string=unset)
[u8  font_weight]                      (0=unset 1=normal 2=bold, numeric weight=weight/100 + 3)
[u8  text_anchor]                      (0=unset 1=start 2=middle 3=end)
[u16 dash_count]            if bit 6   (0=no dash array)
[f32 dash]*
[f32 dashoffset]                       (NaN=unset)
[u8  vis_display_flags]     if bit 7   bit0=hidden  bit1=display_none  bit2=extension follows (version 3)
[u8  ext_present]           if vis_display_flags.bit2
  bit 0 = fill_opacity present
  bit 1 = stroke_opacity present
  bit 2 = dominant_baseline present
  bit 3 = letter_spacing present
  bit 4 = text_decoration present
  bit 5 = font_style present
  bit 6 = writing_mode present
  bit 7 = a second presence byte follows (ext_present2)
[u8  ext_present2]          if ext_present.bit7
  bit 0 = word_spacing present
  bits 1 to 7 unused: a reader skips the record that sets one
[f32 fill_opacity]          if ext_present.bit0
[f32 stroke_opacity]        if ext_present.bit1
[u16 dominant_baseline_str_idx]  if ext_present.bit2
[f32 letter_spacing]        if ext_present.bit3
[u8  text_decoration]       if ext_present.bit4   (bit0=underline bit1=overline bit2=line-through)
[u8  font_style]            if ext_present.bit5   (0=normal 1=italic 2=oblique)
[u8  writing_mode]          if ext_present.bit6   (0=horizontal 1=vertical)
[f32 word_spacing]          if ext_present2.bit0
```

One flag bit covers each group of fields, so a field that the source left unset carries its own marker inside the group. A decoder returns `None` for a marker and an explicit value otherwise. Files written before the markers existed hold the default value in those slots and decode to explicit values, which renders identically.

`fill_opacity`, `stroke_opacity`, `dominant_baseline`, `letter_spacing`, `word_spacing`, `text_decoration`, `font_style` and `writing_mode` are stored in the extension block, which exists from version 3 on. The first presence byte has no free bit left, so bit 7 of it says that a second presence byte follows, and `word_spacing` is its bit 0. A scene that sets none of the keys of the second byte has no second byte, so its bytes do not change. Bit 7 of `present_flags` is set when any of them is set, even when neither `hidden` nor `display_none` is, and `vis_display_flags` then carries bit 2. Files written before version 3 have no such block and decode with those eight keys unset. A `text_decoration` of `none` is stored as a zero byte, so it stays set. An unset key has no presence bit and decodes to `None`. A value of `fill_opacity` or `stroke_opacity` above 1 or below 0 is held to the range 0 to 1 when drawn.

Note: `Sdf`, `Layer`, `Splat` and `Use` don't have a style block at all — `Sdf` has direct `fill`/`stroke` paint fields instead (see its geometry-fields row above), and `Layer` has no fill/stroke concept at all (it's a compositing group, not a drawable shape).

### Paint Encoding

```
[u8 type]
  0x00  None                (transparent)
  0x01  Color               [u8 r][u8 g][u8 b][u8 a]
  0x02  Gradient reference  [u16 str_idx]   (points into string pool)
  0x03  Pattern reference   [u16 str_idx]
```

### Transform Block

```
[u8 type]
  0x00  None              (no further bytes)
  0x01  Matrix            [f32 a b c d e f]
  0x02  Translate         [f32 tx ty]
  0x03  Scale             [f32 sx sy]
  0x04  Rotate            [f32 angle] [u8 has_center] ([f32 cx cy] if has_center)
  0x05  SkewX             [f32 angle]
  0x06  SkewY             [f32 angle]
  0x07  Multiple          [u8 count] [transform_block]*
```

### Path Command Encoding

```
[u8 cmd_tag]
  Absolute commands:
  0x00  MoveTo         [f32 x y]
  0x01  LineTo         [f32 x y]
  0x02  HLineTo        [f32 x]
  0x03  VLineTo        [f32 y]
  0x04  CubicBezier    [f32 cx1 cy1 cx2 cy2 x y]
  0x05  SmoothCubic    [f32 cx2 cy2 x y]
  0x06  QuadBezier     [f32 cx cy x y]
  0x07  SmoothQuad     [f32 x y]
  0x08  Arc            [f32 rx ry x_rotation] [u8 flags: bit0=large_arc bit1=sweep] [f32 x y]

  Relative commands (same wire layout, tag = absolute + 0x10):
  0x10  rel MoveTo
  0x11  rel LineTo
  0x12  rel HLineTo
  0x13  rel VLineTo
  0x14  rel CubicBezier
  0x15  rel SmoothCubic
  0x16  rel QuadBezier
  0x17  rel SmoothQuad
  0x18  rel Arc

  0xFF  ClosePath       (no further bytes)
```

---

## Compression Pipeline

When `header.compress == 1`, the entire payload (everything after the 32-byte header) is passed through `mbfa::compress(&payload, 8)` before writing and `mbfa::decompress` before reading.

**Why MBFA exploits MSX binary well:**

| Binary structure | MBFA mechanism |
|---|---|
| Repeated element tags (`0x01 cx cy r` for many circles) | Fold-1 LZ finds back-references across the opcode + geometry prefix |
| Coordinate locality (nearby shapes share high bytes of f32) | LZ window covers full coordinate stream; partial matches still compress |
| Palette reuse (same RGBA repeated across elements) | 4-byte color block → frequent LZ back-ref |
| Path command repetition (`M L L Z` patterns) | Opcode byte stream compresses like source code |
| Style blocks for uniform elements (many shapes same fill) | LZ matches the entire style block verbatim |

Unlike MPX (which splits by channel), MSX passes the stream as-is because opcode-interleaved data actually benefits from LZ finding cross-type patterns (e.g., a `circle` tag byte followed by its color is a recurring 5-byte sequence in icon sets).

---

## CLI Reference

`msx-cli`'s commands all accept either DixScript source or a compiled binary for any `<file>` argument — `load_scene`/`load_scene_bytes` sniff the `"MSX\0"` magic bytes and dispatch to `msx-parser` or `msx-binary` accordingly.

```
msx render        <file.msx>              Evaluate/decode → SVG
                  [-o out.svg]

msx compile       <source.msx>            DixScript → binary .msx
                  [-o out.msx]
                  [--no-compress]         Skip MBFA on the binary payload

msx rasterize     <file.msx>              → PNG via msx-render-cpu
                  [-o out.png]

msx rasterize-gpu <file.msx>              → PNG via msx-render-gpu instead —
                  [-o out.png]            the only path that actually executes
                  [--time <seconds>]      `Def::Shader` WGSL rather than painting
                                          `fallback_color`. Only in `--features gpu`
                                          builds; a clear error (not a panic) if no
                                          GPU adapter is available.

msx animate       <source.msx>            Samples msx-anim's keyframe timeline,
                  [-o out.gif]            exports a looping GIF via msx-render-cpu.
                  [--fps <n>]             Errors if the scene has no animation
                  [--background <color>]  tracks, use `rasterize` for a static one.
                                          A background keeps partial fades, which
                                          a GIF cannot hold on a transparent canvas.

msx animate-gpu   <source.msx>            GPU counterpart — samples BOTH clocks
                  [-o out.gif]            that can move at once (msx-anim's
                  [--fps <n>]             keyframe timeline AND a shader-def's
                                          `time` uniform) at the same t per frame.
                                          The right tool whenever a scene uses (or
                                          might use) a shader def and keyframes
                                          together.

msx info          <file.msx>              Print header + scene stats
msx validate      <source.msx>            Parse + type-check only; exit code
msx roundtrip     <source.msx>            source → binary → SVG text comparison,
                                          plus a float-tolerant check of
                                          duration/loop_mode/animations (the SVG
                                          comparison alone can't see those —
                                          static SVG output doesn't depend on them)
msx view          <file.msx>              Rasterize to a temp PNG and open it in
                                          the system's default image viewer — a
                                          quick one-shot preview, distinct from
                                          the separate `msx-viewer` app below
msx extract-media <file.msx> --id <id>    Pull a Def::Audio's raw bytes back out
                  [-o out.wav]            to a real file — `.wav`/`.ogg`/`.mp3`
                                          if the bytes sniff as one, `.bin`
                                          otherwise (sniffing is informational
                                          here, not a gate). The only way to
                                          actually verify embedded/referenced
                                          audio with a real audio-aware tool.
```

`msx-viewer` (a **separate** binary, `apps/msx-viewer` — not the `msx view` subcommand above) opens an `.msx` file in a persistent native window. It plays a scene's keyframe timeline live if it has one (see `apps/msx-viewer/src/playback.rs`) — the shader `time` uniform is a separate, GPU-only clock the viewer doesn't drive yet.

---

## Example: Parametric Badge Component

```dixscript
// badge.msx

@CONFIG( version -> "1.0.0" )

@ENUMS(
  Variant { Primary = 0, Success = 1, Warning = 2, Danger = 3 }
)

@QUICKFUNCS(
  ~badge<object>(x, y, label, color) {
    return {
      type     = "group"
      elements = [
        { type = "rect", x = x, y = y, width = 90, height = 30, rx = 15,
          style = { fill = color, stroke = "none", stroke_width = 0, opacity = 1.0 } }
        { type = "text", x = x + 45, y = y + 20, content = label,
          style = { fill = "#ffffff", font_size = 12, text_anchor = "middle",
                    font_weight = "bold", stroke = "none", stroke_width = 0, opacity = 1.0 } }
      ]
    }
  }

  ~card<object>(x, y, w, h, accent) {
    return {
      type     = "group"
      elements = [
        { type = "rect", x = x, y = y, width = w, height = h, rx = 8,
          style = { fill = "#ffffff", stroke = "#e0e0e0", stroke_width = 1, opacity = 1.0 } }
        { type = "rect", x = x, y = y, width = w, height = 4, rx = 2,
          style = { fill = accent, stroke = "none", stroke_width = 0, opacity = 1.0 } }
      ]
    }
  }
)

@DATA(
  scene: { width = 700, height = 300, background = "#f4f5f7" }

  elements::
    badge(40,  30, "primary", "#007bff")
    badge(150, 30, "success", "#28a745")
    badge(260, 30, "warning", "#ffc107")
    badge(370, 30, "danger",  "#dc3545")
    card(40,  100, 180, 160, "#007bff")
    card(250, 100, 180, 160, "#28a745")
    card(460, 100, 180, 160, "#dc3545")
)
```

---

## Scope and Non-goals

**MSX is:**
- A source format for authoring parametric/reusable vector graphics in DixScript
- A compact binary interchange format for tool-to-tool transfer, including keyframe animation data
- A compression target for MBFA on coordinate + opcode streams

**MSX is not:**
- A raster image format (that is MPX)
- A browser-native format — SVG is an export target, not the runtime format
- A format with pattern fills, clip-path/mask, or CSS-style timing functions beyond the fixed `Easing` set below — none of these exist yet in any renderer

**Current feature scope:**

| Feature | Status |
|---|---|
| rect, circle, ellipse, line, polygon, polyline | ✅ all three renderers (SVG/CPU/GPU) |
| path (all SVG commands) | ✅ all three renderers |
| text | ✅ SVG, CPU and GPU. The CPU and GPU renderers use embedded Noto Sans faces and ignore `font_family` |
| group + transform | ✅ all three renderers |
| linear, radial gradient | ✅ interpolated on fills and strokes in SVG, CPU and GPU |
| conic gradient | ⚠️ stored and round-tripped. CPU and GPU draw it, SVG draws nothing |
| use (reference an element by id) | ✅ all three renderers |
| SDF shape trees (circle/box/line/ring/arc + boolean combinators) | ✅ CPU, GPU · ❌ SVG (written as a comment) |
| Gaussian splats | ✅ CPU, GPU · ⚠️ SVG approximates with a radial gradient |
| Image (file-ref or embedded, PNG/JPEG) | ✅ all three renderers |
| Audio (file-ref or embedded) as a def | ✅ round-trips losslessly; nothing anywhere plays it — `extract-media` is the only way to pull it back out and verify with a real tool |
| Layer (isolated compositing group) | ✅ all three renderers agree on nesting/paint-order semantics. `clip` is not enforced in SVG |
| Layer blend modes (Multiply/Screen/etc.) | ✅ CPU, SVG, GPU |
| Layer effects: Blur, BlurXY, ColorMatrix | ✅ CPU, SVG, GPU |
| Layer effects: Graph | ✅ CPU, SVG. Not drawn on GPU |
| Layer effects — DropShadow/InnerShadow/OuterGlow/InnerGlow | ✅ CPU, SVG · ❌ GPU (flagged, not silent — see `msx-render-gpu`'s `effects.rs`) |
| Shader defs (real WGSL fills) | ✅ GPU only (`--features gpu`) — CPU/SVG paint `fallback_color` instead, by design |
| Keyframe animation (`animations::`, `duration`, `loop_mode`) | ✅ parses, compiles to binary, round-trips, bakes to GIF (`msx animate`/`msx animate-gpu`), plays live in `msx-viewer` |
| Live GPU playback (shader `time` uniform driven continuously in the viewer) | ❌ not started — see `apps/msx-viewer/src/window.rs`'s module doc |
| MBFA binary compression | ✅ |
| SVG export | ✅ |
| Per-element paint order within one run (vector, SDF, splat, image interleaving) | ✅ document order on SVG, CPU and GPU. The GPU starts a new draw where the kind of element changes |
| Pattern fills | ❌ |
| clip-path / mask (beyond a Layer's own `clip: bool`, which only clips to the layer's own pixel footprint) | ❌ |
| Font embedding | ❌ |
