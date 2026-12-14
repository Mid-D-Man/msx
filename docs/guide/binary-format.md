# Binary format

A compiled MSX file holds the evaluated scene: every function call is resolved, every color is four bytes and every coordinate is a number. It is the form to ship, store or hand to another tool. The decoder rebuilds the same `Scene` that the parser produces, so every command accepts either form.

```bash
msx compile scene.msx -o scene.bin.msx
msx info scene.bin.msx
```

The commands detect the file type from its first four bytes, so a binary file can be named anything.

## Layout at a glance

A file is a 32 byte header followed by a payload.

| Part | Contents |
|---|---|
| Header | Magic `MSX\0`, version, compression flag, flag bits, canvas size, counts |
| Background | Four bytes of RGBA |
| Viewbox | Four floats, present only when the viewbox flag is set |
| String pool | Every distinct string stored once, referenced by index |
| Defs | Gradients, shaders and audio |
| Elements | A stream of tagged elements, closed by an end marker |
| Animation | Duration, loop mode and tracks, present only when the animation flag is set |

Numbers are little-endian. Coordinates and sizes are 32 bit floats. The element stream is driven by a one byte tag per element: `0x00` is a rect, `0x01` a circle, and so on up to `0x15` for a text on a path. From version 4 a four byte length follows each tag, see Versioning below. Paths are stored as command bytes with their numbers, not as the `d` string, so a path decodes without parsing text. The full tag table, the style block, the paint encoding and the transform block are in the [full specification](format-spec.md).

## Header flags

| Bit | Meaning |
|---|---|
| 0 | A viewbox follows the background |
| 1 | Metadata is present |
| 2 | The file has defs |
| 3 | An animation section follows the elements |
| 4 to 7 | Unused. A reader ignores them, so a later version can gate a new section on one |

The animation flag is set when the scene has a `duration`, a `loop_mode` or any track. A scene with a duration and no tracks still keeps both values through a roundtrip.

## Compression

The compression byte is `1` by default, and the payload after the header is compressed as one unit with MBFA. Compression is optional, and `msx compile --no-compress` writes the payload as is. MSX passes the whole stream to MBFA without splitting it by channel, because tag bytes, coordinates, colors and path commands recur in patterns that a general match finder picks up across element types.

## Versioning

The version byte is `4`, the version of MSX 1.0, and the tools always write it. From version 4 every def, element, layer effect and animation track carries its byte length after its tag. A reader skips a record that holds a tag, op or flag it does not know, reports it, and decodes the rest of the scene. It also skips fields at the end of a record that it does not know. New primitives, effects, filter ops and animation channels therefore need no new version after 1.0, and files that use them still open in a 1.0 reader without those parts. The format specification lists the rules under "Records and versioning".

## What a compiled file keeps

The style block stores fill, stroke, opacity, stroke width, fill rule, line cap, line join, miter limit, the dash array and offset, the font keys, the visibility flags and, from version 3, `fill_opacity`, `stroke_opacity`, `dominant_baseline`, `letter_spacing`, `word_spacing`, `text_decoration`, `font_style` and `writing_mode`. A key the source did not set stays unset after a roundtrip, so a decoded scene renders the same SVG as the source.

## Versions

| Version | Adds |
|---|---|
| 2 | `Sdf`, `Splat`, `Layer` and `ConicGradient` |
| 3 | `fill_opacity`, `stroke_opacity`, `dominant_baseline`, `letter_spacing`, `word_spacing`, `text_decoration`, `font_style` and `writing_mode` on a style, in an extension block after the visibility byte. `units`, `spread`, `transform` and `fr` on gradients, in their own tags. The ten style channels and the eleven geometry channels for tracks. `BlurXY`, `ColorMatrix` and the filter graph. Text on a path |
| 4 | Record lengths, so a reader skips what it does not know. MSX 1.0 |

A reader of this release opens versions 2, 3 and 4. Versions 2 and 3 have no record lengths, so a value the reader does not know in one of them is an error. Files written before version 3 decode with the version 3 style keys unset. `msx info` prints the version of a binary and the records a reader skipped.

## Golden files

`tests/golden` holds the 1.0 freeze. `source` has copies of the examples as they were at the freeze, `legacy` the version 2 and 3 files the earlier writers made of them, and `v4` the uncompressed files the 1.0 writer makes. `tests/golden.rs` checks that every legacy and v4 file decodes to the scene its source parses to, with nothing skipped, and that the writer still writes the v4 files byte for byte. A change that breaks the last check is a format change: it needs a new version under the rules in the specification, and `MSX_BLESS=1 cargo test --test golden` then rewrites the v4 files. The record tests in `msx-binary` cover skipping: an unknown element, def, layer effect or track drops only that record, fields appended to a body are ignored, and a body that runs past its length is an error. The CPU images of the same sources are covered under "Golden images" in [Rendering backends](rendering-backends.md#golden-images).

## Numbers

Coordinates, sizes, times and the other measures are stored as 32 bit floats. A reader turns each one into the 64 bit float of the shortest decimal that reads back as the same 32 bit value, so a `0.6` written in the source comes back as `0.6` and not as `0.6000000238418579`. A value with more than about seven significant digits is rounded to what 32 bits hold, which is the only loss in a compile and decode roundtrip. The same scene therefore renders the same pixels before and after compiling, and `msx info` and `toSource` print the numbers the author wrote.

## Damaged files

A reader never trusts a length or a count from the file. A list reserves memory for at most 4096 items up front and grows as items are actually read, a record cannot read past its own length, and an unknown value skips the record in version 4. `tests/robust.rs` cuts, overwrites and sets lengths to extreme values in each golden file thousands of times and checks that `decode` returns an error and never panics. That holds for uncompressed files.

It does not yet hold for compressed ones. The MBFA decompressor indexes past the end of a cut stream in some modes, and it can try to allocate gigabytes for a damaged length. In a browser a panic ends the module and an allocation that fails ends the page, so a file from an untrusted source should not be decoded until MBFA is hardened. `cargo test --test robust -- --ignored` runs the compressed case and lists where it fails.

## Embedded media

Images and audio defs store their bytes as raw bytes. The base64 text in a source file is decoded once, at parse time, and is not stored. A `source_ref` is stored as a path string through the string pool. `msx compile` checks that every shader `source_ref` resolves to a file relative to the input, so a mistyped shader path stops the build.

## Checking a build

`msx roundtrip` compiles a source file, decodes the binary, renders both scenes to SVG and compares the text. It also compares the duration, loop mode and tracks, which static SVG cannot show. Floats in tracks are compared with a small tolerance, because they pass through 32 bit storage.
