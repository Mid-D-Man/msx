# Importing SVG

The importer reads an SVG file into an MSX scene. `msx import` writes that scene as editable `.msx` source. Every other command that takes an input also accepts an `.svg` file directly, so an SVG can be rasterized, compiled or rendered without an intermediate file.

```bash
msx import icon.svg -o icon.msx
msx rasterize icon.svg -o icon.png
msx compile icon.svg -o icon.msxb
```

Anything the SVG uses that MSX cannot express is listed as a warning on stderr. The file is still written, without that feature.

## What the importer resolves

The importer does the work that the CPU and GPU renderers do not, so an imported file renders the same on the SVG, CPU and GPU backends.

- **Style.** Presentation attributes, `<style>` rules, the `style` attribute and `!important` are cascaded in CSS order. Selectors may combine types, ids, classes, attribute selectors (`[a]`, `=`, `~=`, `|=`, `^=`, `$=` and `*=`) and `:first-child`, joined by descendant and child combinators, and the specificity adds up over the whole selector. Inheritance is resolved, so every shape carries explicit values and groups carry no style.
- **Opacity and color.** `fill-opacity`, `stroke-opacity` and `currentColor` become plain colors and gradient stop alphas. The raster renderers do not read the opacity keys, so none are written.
- **Reuse.** `use` is expanded in place with the style of the `use` element. A `symbol` and a nested `svg` keep their `viewBox` mapping. Ids stay on the original shape only.
- **Size.** The canvas takes its size from `width`, `height` and `viewBox`. The mapping, including `preserveAspectRatio`, becomes one wrapper transform, so no `viewbox` block is written. The background is transparent. An SVG with no usable `width`, `height` or `viewBox` (missing, zero or negative) gets a canvas that reaches from the origin to the far edge of its content, as in resvg. When only one of `width` and `height` is given and there is no `viewBox`, the other side is 150 for the height and 300 for the width, and the importer says so. An empty SVG is 300 by 150.
- **Gradients.** Linear and radial gradients keep their `gradientUnits`, `spreadMethod` and `gradientTransform`, which the format has from binary version 3, so nothing is approximated and one gradient def serves every shape that uses it (one per opacity, which is folded into the stop colors). An `href` chain, lengths and percentages are resolved by the importer. Two coinciding points or a radius of zero paint the last stop color, and a gradient in box units on a shape without area paints the fallback color, or nothing. `fr` is carried, a negative one counts as 0, and a focal point outside the circle is kept and draws a cone. A `gradientTransform` that cannot be undone is ignored, with a warning, as resvg draws it.
- **Compositing.** `opacity` on a group becomes an isolated layer. `mix-blend-mode` becomes the blend mode of a layer for every CSS keyword: multiply, screen, overlay, darken, lighten, color-dodge, color-burn, hard-light, soft-light, difference, exclusion, hue, saturation, color, luminosity and plus-lighter. `isolation: isolate` becomes a layer. `paint-order: stroke` becomes two shapes, the stroke first.
- **Clipping.** `clip-path: url(#id)` on any element becomes a layer with a `clip_path`. `clipPathUnits` of `userSpaceOnUse` and `objectBoundingBox`, the `transform` of the `clipPath`, `clip-rule` and a `clip-path` on the `clipPath` itself (the clips nest, so both apply) are honored. Only shapes with an area, text and a `use` of one of those count, and fill, stroke and opacity inside the clip path are ignored, as in SVG. A `symbol` and a nested `svg` clip to their viewport the same way, unless `overflow` is `visible` or `auto`. The clip is added only when the content can reach past the viewport, so a symbol that fits costs no extra layer.
- **Masks.** `mask: url(#id)` on any element becomes a layer with a `mask`. `maskUnits` and `maskContentUnits` in both units, the `x`, `y`, `width` and `height` region (default 120 percent of the box, kept as a clip of the mask content when the content reaches past it), `mask-type` as an attribute or in style, and a `mask` on the `mask` itself are honored. The mask content keeps its paint, gradients, opacity and nested masks, since it is drawn as normal elements. A box based mask on a shape with no area, or a region with no area, hides the element, as in SVG.
- **Images.** `<image>` with a PNG or JPEG becomes an image element. The bytes come from a `data:` URI, with line breaks and any padding in the base64 accepted, or from a file. A file is read from the SVG's directory and embedded when the importer is given one, as `msx import` and every command that takes an SVG do. Without a directory, as in the browser converter, the path is kept and reported, and the size must then come from the SVG. The format is decided by the bytes, not the mime type. A missing `width` or `height` is taken from the image, the other side keeping its ratio. `preserveAspectRatio` is worked out by the importer: the image is placed and sized inside the box, and a `slice` that spills over the box is clipped to it. Opacity, `transform`, `clip-path` and `mask` apply as for shapes.
- **SVG images.** An `<image>` that holds an SVG, from a `data:` URI or a file, is imported with a nested importer and placed like a bitmap of the size of the inner canvas, with the same `preserveAspectRatio` and the same clip for a `slice`. What the inner document draws outside its own canvas is cut off. A file the inner document names is read from the folder of that file, and a data URI has no folder. The inner document keeps its own ids and styles, and its gradients move into the scene under ids that are free. Its warnings are reported with the image. A document that already contains the one it sits in is skipped, which stops an image that embeds itself, and a chain of different documents stops after four.
- **Patterns.** MSX has no pattern paint, so the importer draws the tiles. The pattern content is built once with the style it has where the pattern is defined, copied into every tile that meets the bounds of the shape, and the copies are clipped to the shape, in a layer that sits under the shape. The shape keeps its stroke and loses its fill. This follows `patternUnits`, `patternContentUnits`, `x`, `y`, `width`, `height`, `viewBox` with `preserveAspectRatio`, `patternTransform` and inheritance through `href`, and nested patterns work. Content that fits its tile needs one group per tile. Content that reaches past the tile needs a clipped layer per tile, which is slower, so fewer tiles are allowed. A pattern on text clips to the glyphs. The opacity, blend mode, clip and mask of the shape cover the tiles and the shape together, and `fill-opacity` fades the tiles. A pattern on a stroke is not drawn, because the outline of a stroke is not available to clip with.
- **Paint context.** `context-fill` and `context-stroke` take the paint of the `use` that is being expanded or of the shape that a marker is drawn for, including its opacity. A context paint on an element inside a context refers to the enclosing one. A marker whose content uses a context paint is built once for each distinct context, and any other marker once.
- **Markers.** `marker-start`, `marker-mid` and `marker-end`, and the CSS `marker` shorthand, are expanded into copies of the marker content at the vertices of the shape, placed after the shape inside one layer so the shape and its markers fade, clip and mask together. The properties are inherited, and the `marker` presentation attribute is ignored, as it is only valid in CSS. Markers go on paths, lines, polylines and polygons, and also on rectangles, circles and ellipses through their outline, which is how SVG 2 defines it. `markerWidth`, `markerHeight`, `viewBox`, `preserveAspectRatio`, `refX`, `refY`, `markerUnits` (stroke width by default), `orient` (`auto`, `auto-start-reverse` or an angle with `deg`, `grad`, `rad` or `turn`) and `overflow` are honored, and content past the marker viewport is clipped. At a vertex between two segments a marker faces the bisector of the two directions. The first vertex of a subpath faces along its first segment and the last along its last segment, also for a closed one, which is how resvg draws it. A zero stroke width scales a marker to nothing. Markers on text are ignored, as in SVG.
- **Animation.** SMIL animation of transforms, opacity, visibility and motion paths, and CSS animation, become MSX animation tracks, so an animated SVG plays in `msx animate`, in `msx-viewer` and on the converter page. See [Animation](#animation) below.
- **Transforms.** The `transform` attribute and the CSS `transform` property, with angle and length units, and `transform-origin`.
- **Conditions.** `switch` draws its first child that passes, and `systemLanguage` and `requiredExtensions` apply to any element. The language is English.
- **Text.** Whitespace collapses across the whole chunk, and the space at both ends of it goes. A chunk starts at the `text` or at a `tspan` with `x` or `y`, and `text-anchor` moves a chunk as a whole.
  - Neighbouring spans with one style stay one text element.
  - Spans that differ in fill, stroke, size, weight, slant, spacing or decoration become one text element each. They are measured with the embedded font and placed one after another, each anchored at its start. A lone span keeps its anchor.
  - `writing-mode` is read from the `text` element and its ancestors, and a value on a `tspan` is ignored. `tb`, `tb-rl`, `vertical-rl` and `vertical-lr` make vertical text, and `lr`, `lr-tb`, `rl`, `rl-tb` and `horizontal-tb` keep it horizontal. In vertical text the chunks, `dx` and `dy` swap their axes.
  - `dx` moves the pen and `dy` shifts the baseline for the characters that follow. A `tspan` with only `y` starts a chunk where the pen stopped.
  - `baseline-shift` on a `tspan` or a `textPath` raises its text above the baseline of its parent, and the shifts of nested spans add up. A length takes a unit, a percentage is of the font size of the span, `baseline` adds nothing, `sub` and `super` lower and raise by 0.075 and 0.35 of the font size (the offsets of Noto Sans, the font of the reference renders), and `inherit` takes the value of the parent span. The value is not inherited, so on the `text` element or a `g` it does nothing, and an invalid value is no shift. The shift is baked into the position of each piece: it moves `y` in horizontal text and on a path (a `textPath` shift moves the baseline across the path) and `x` in vertical text, in the direction the glyphs point up. The pen along the text does not change, and text after a `textPath` is not shifted by it.
  - `alignment-baseline` on a `text`, `tspan` or `textPath` sets the baseline its characters are set on, through the `dominant_baseline` key of each piece. `hanging`, `middle`, `central`, `mathematical` and `ideographic` are kept, `before-edge`, `text-before-edge` and `text-top` become `text-before-edge`, `after-edge`, `text-after-edge` and `text-bottom` become `text-after-edge`, and `alphabetic` clears the baseline the text had. `auto`, `baseline` and unknown words change nothing. The value is not inherited, so on a `g` it does nothing, but `inherit` takes the value of the parent. What is inside an aligned span goes with it, and when spans nest the innermost value is used and not the sum of both. A piece with its own baseline is its own text, and `baseline-shift` adds to it. Vertical text ignores the baseline.
  - `word-spacing` is inherited like `letter-spacing` and becomes the `word_spacing` of each piece. It takes a length, a percentage of the viewport (the normalized diagonal) or `normal`, and an invalid value is no spacing. A span with another value is its own text, and its pen position uses its own spacing.
  - A `textPath`, a direct child of the `text`, becomes text on a path. Its path is the `path` attribute, or the `path`, `rect`, `circle`, `ellipse`, `line`, `polyline` or `polygon` that `href` points at, with the transform of that element and only that one. A transform turns curves into short lines. `startOffset` takes a number, a length with a unit or a percentage of the path length. The `x` of the `text` is a distance along the path, and `x` and `y` on the `textPath` are not used. Inside a `textPath`, `dx` and `dy` shift along and across and stay for what follows, and an `x` on a `tspan` is a distance from the path start. Text before and after the `textPath` stays flat, and the text after it starts where the last glyph ended. Several `textPath` elements each start at their own path. Only the first subpath is followed, and `side`, `method` and `spacing` are ignored, as in resvg.
  - A `text` with a list of several values in `x`, `y`, `dx` or `dy`, or with a `rotate`, is placed one character at a time, as resvg does. The lists count the characters of the whole `text` after white space is collapsed, a span writes its own list over the characters it covers, a character with an `x` or `y` starts a new chunk, and a `dx` or `dy` moves that character and the ones after it. A `rotate` turns each character about its own origin and its last value carries on to the characters left, and an entry that is not a number drops the whole `rotate`. A turned character becomes its own text with a `rotate` transform, and neighbouring characters of one font keep their pair kerning. A text is anchored by the extent of its characters, so a negative `dx` that puts one before the start moves the left edge back to it. A text with a `textPath` or a `tref` keeps the span by span placement, which reads only the first value of each list, and kerning does not cross a span boundary. A `textLength` on a `text` or `tspan` stretches the characters directly inside that element to the length. With `lengthAdjust="spacing"` the extra goes evenly into every character advance and replaces the letter and word spacing of the span, and with `spacingAndGlyphs` the glyphs scale along x about the start of the text. The attribute is not inherited, a negative length is ignored, and text on a path or in vertical writing mode is not stretched.
- **Paths.** Path data is parsed leniently and written back normalized. A path with an error draws up to the error, and a path that does not start with a moveto is not drawn, as in SVG.

## Animation

SMIL animation is imported into MSX animation tracks. The written `.msx` source then carries `duration`, `loop_mode` and an `animations::` list, and the compiled binary carries the same in its animation section.

| SMIL | MSX |
|---|---|
| `animateTransform` of type `translate`, `scale` or `rotate`, with or without a rotation centre | `translate_x` and `translate_y`, `scale_x` and `scale_y`, or `rotate` tracks |
| `animate` of `opacity` | An `opacity` track |
| `animate` of `fill-opacity` on a shape that paints only its fill, or of `stroke-opacity` on a shape that paints only its stroke | An `opacity` track on a wrapper layer. Fading the layer is the same picture as fading the one paint, and a shape that paints both is refused. As in SVG the animation replaces the static value, so the shape is drawn at full alpha inside the layer, and the static value applies before the animation begins and after it ends |
| `animate` of `r` on a circle without a stroke | `scale_x` and `scale_y` tracks about the centre. A stroke would scale with the radius, which SVG does not do, so a stroked circle is refused |
| `animate` of `x` and `y` on `rect`, `image`, `use` and nested `svg`, and of `cx` and `cy` on `circle` and `ellipse` | A translate track that holds the difference from the attribute |
| `animate` of `width` or `height` on a `rect`, `rx` or `ry` on a `rect` or `ellipse`, `r` on a `circle`, `x1`, `y1`, `x2` or `y2` on a `line` | A geometry channel track (`width`, `height`, `rx`, `ry`, `r`, `x1`, `y1`, `x2`, `y2`) on the shape itself. A size of 0, or no size, still builds the shape so there is something to grow. A stroked circle keeps its stroke width |
| `animate` of `stroke-dasharray` on a shape | The two dash array channels. The values are one number (a dash and the same gap) or two. Three or more are not read |
| `animate` or `animateColor` of `fill` or `stroke` on a shape that paints that color | Four tracks (`fill_r` to `fill_a`, or `stroke_r` to `stroke_a`) on the shape itself. See [Style animation](#style-animation) |
| `animate` of `stroke-width` or `stroke-dashoffset` | A `stroke_width` or `dash_offset` track on the shape itself |
| `set` of `opacity`, `fill-opacity`, `stroke-opacity`, `fill`, `stroke`, `stroke-width`, `stroke-dashoffset`, `r`, `x`, `y`, `cx` or `cy` | The track `animate` of that attribute gets, with one constant value |
| `set` or `animate` of `visibility` or `display` | An `opacity` track on a wrapper layer that is 1 while the element shows and 0 while it is hidden. The values of these properties cannot be blended, so `animate` switches between them as `calcMode="discrete"` does, and the opacity of the element itself stays inside the layer |
| `animateMotion` with `path`, `mpath` or `values` (or `from`, `to` and `by`), and `rotate` | `translate_x` and `translate_y` tracks, and a `rotate` track for `rotate="auto"`, `"auto-reverse"` or an angle. See [Motion paths](#motion-paths) |

Timing is read from `begin` (a clock value, or a list of them, of which the earliest counts, or a [start that names another animation](#begin-that-names-another-animation)), `dur`, `repeatCount`, `repeatDur`, `end` and `fill="freeze"`. Values come from `values`, from `from`, `to` and `by`, or from `to` and `by` alone, which start at the value the element has without the animation. `keyTimes`, `calcMode` (`linear`, `discrete`, `paced` and `spline`) and `keySplines` are honored. An animation element can be a child of its target or name the target with `href`.

A `set` mostly has no `dur`. Without one the value holds from `begin` to the end of the scene, so a scene whose only animation is a `set` plays once and lasts a few milliseconds past `begin`, and in a looping scene the value holds until the end of the loop, which then starts again from the static value. With a `dur`, `repeatCount`, `repeatDur` or `end` the value holds for the active time and goes back afterwards, unless `fill="freeze"`. A constant does not change when it repeats, so a repeated `set` is one hold.

An element that is hidden without the animation (`display: none`, `visibility: hidden`, as an attribute, in `style` or in a stylesheet) and shown by it is built as if it were visible, inside the layer that holds it back until the animation shows it. Only that element is built this way, so its hidden siblings stay out of the scene. A `set` that never shows a hidden element is reported, and the element stays hidden. A `set` of `visibility` on a group hides the whole group, including children that set `visibility: visible` themselves.

An MSX scene has one timeline and its tracks hold linear keyframes with four easings, so the importer bakes every animation onto the scene timeline:

- A `spline` segment is cut into 12 straight pieces, and a `discrete` value becomes a step with a ramp of one millisecond.
- Repeats are unrolled into whole iterations. The jump from the end of one iteration to the start of the next is also a ramp of one millisecond.
- When some animation repeats forever, the scene loops with the least common multiple of the periods as its duration, counted to the millisecond and capped at 60 seconds. A longer common period is reported, and the scene loops at the longest period instead.
- A delay on an animation that repeats forever becomes a phase shift. The animation is treated as already running at time 0, so the loop closes without a seam. A browser shows the delay once, and a looping MSX scene would show it on every loop.
- Without a repeating animation the scene plays once and lasts until the last animation ends. A finite animation in a looping scene plays again on every loop. Before it begins, and after it ends without `fill="freeze"`, the element has the value it has without the animation.

An MSX track moves one element by id, and its change wraps the static transform of the element from the outside. So each imported animation gets a wrapper node of its own around the element:

- A transform animation, and `x`, `y`, `cx` and `cy`, get a group. The element's own `transform` goes outside the wrappers, which is how SMIL adds an animation to a static transform.
- A rotation about a centre is a group that moves the centre to the origin inside the wrapper and back outside it, so no track has to follow a curved path.
- An opacity animation gets a layer, since only a layer composites opacity the same way on every renderer. The animated value replaces the opacity of the element. A `visibility` or `display` animation also gets a layer, but it multiplies with the opacity of the element instead of replacing it.
- A motion path gets a group like a transform animation, and the element's own `transform` goes outside it.
- Several animations on one element nest in a fixed order, outermost first: opacity layers, then `animateTransform` in document order, then motion, then position (`x`, `y`, `cx`, `cy`), then radius. The attributes change the geometry, which SVG places inside the transform whatever the order in the file, and a moved circle is a translation of the scaled circle. Each `use` copy gets its own wrappers, so copies animate independently.

Wrapper ids are named `anim1`, `anim2` and so on, and skip any id that the SVG already uses.

### Motion paths

`animateMotion` takes its path from an `mpath` child that points at a `path` element, from the `path` attribute, or from `values`, or `from`, `to` and `by`, in that order of precedence. A value is an `x,y` point, and the points are joined by straight lines. The path is cut into samples: curves into pieces of a fraction of a pixel, and each sample holds the position and the heading, which comes from the exact tangent. The samples become keyframes of linear tracks, so the element follows the path to a fraction of a pixel and turns smoothly on a curve.

- The element moves at constant speed along the path. Over `values` that is the default `calcMode="paced"`, and with `calcMode="linear"` the values are evenly spaced in time unless `keyTimes` says otherwise.
- Over a path, `keyPoints` and `keyTimes` set how far along the path the element is at each key time, forwards or backwards, and between two key times it moves at constant speed. A `keyPoints` that is not a list of numbers, lies outside 0 to 1, has another length than `keyTimes` or comes without `keyTimes` is ignored, with a note, as the SVG specification says.
- `rotate="auto"` turns the element to the heading of the path, `auto-reverse` to the opposite one, and a number to that angle. The heading is a function of the position on the path, whichever way the element moves. At a corner, and where a path jumps to a new subpath, the heading changes in a ramp of one millisecond. The heading never jumps by a whole turn, so a closed path turns the element 360 degrees per lap, and a loop closes with a ramp of one millisecond back to the start.
- The motion goes inside the `animateTransform` of the element and outside its `x`, `y`, `cx` and `cy`, and the element's own `transform` goes outside it.
- Before `begin`, and after the end without `fill="freeze"`, the element is at its own position and unturned.

### Begin that names another animation

A `begin` such as `a.begin+0.2s`, `a.end` or `0;c.end+0.25s` cannot wait for anything here, so the importer solves it. It takes every animation of the document together and finds the moments each one starts: the start of `a` plus an offset, or every moment `a` ends. Animations that start each other in a ring, such as the dots of a spinner where the last one starts the first again, have starts that never run out. The search keeps 48 starts for each and reads a list that keeps its spacing as an even repeat.

- One start is a plain `begin`. A start that is a repeat gives the animation a period. The animation runs for its `dur`, and in the rest of the period it holds its last value with `fill="freeze"` and is back at the value without it otherwise. All the animations of a ring share the period, which is the length of the loop.
- A start that depends on an animation that never starts, a list of starts that is not even, an animation that repeats inside each start, and one that is started again before it ends are reported and the static frame is drawn. An event (`click`), `id.repeat(2)` and `indefinite` still wait for something this scene does not have.
- A list of plain times (`0;1s;3s`) is not touched and its earliest time counts, as before.
- A `dur` below 4 ms is held to 4 ms, because the timeline cannot hold a change faster. Spinners write the jump back to the start as 1 ms.
- An `animateTransform` that replaces the `transform` attribute (no `additive="sum"`) drops the static transform when it repeats forever, and keeps it with a note otherwise.
- `fill-opacity` and `stroke-opacity` on a shape that paints both fill and stroke become the alpha channel of that color, as long as it is a plain color.

### Style animation

The style channels cannot go on a wrapper, because a group's style is not inherited by the CPU and GPU renderers. The track therefore targets the shape: the importer builds the element, finds the one shape inside the layers and groups that wrap it, and gives that shape an id.

- The animation has to be on a `rect`, `circle`, `ellipse`, `line`, `polyline`, `polygon` or `path`. A color animation on a `g` is reported, because every child that inherits the color would need its own tracks. A line has no fill.
- The base is the static color of the shape. A shape that paints `none`, a gradient, a pattern or a context paint has no color to animate from and is reported. `currentColor` works as a value and as a base.
- The opacity of the paint (`fill-opacity`, `stroke-opacity`) is already part of the alpha of the color, so every animated color gets the same factor. An animation of the color together with an animation of the opacity of the same paint is not combined and is reported, and the opacity animation runs.
- A channel that never leaves its static value gets no track, so a color change that only moves red is one track.
- A shape that builds to more than one element (markers, or a paint order that separates fill and stroke) is reported, and the static frame is drawn.
- A `stroke-width` below 0 or a length with a unit other than `px` is not read. `animateColor` is read as `animate`.
- An animated file is binary version 3.

### CSS animations

CSS animations are imported the same way. The `animation` property and its longhands name an `@keyframes` rule, and the `transform`, `opacity`, `fill-opacity`, `stroke-opacity`, `fill`, `stroke`, `stroke-width` and `stroke-dashoffset` of its keyframes become tracks:

- The transform functions are `translate`, `translateX`, `translateY`, `scale`, `scaleX`, `scaleY` and `rotate`, with lengths in `px` and angles in `deg`, `grad`, `rad` or `turn`. Each function of a keyframe list gets a wrapper of its own in list order, so `translate(10px) rotate(90deg)` and `rotate(90deg) translate(10px)` differ as they do in CSS. All keyframes of one animation must use the same functions in the same order, where `none` and a keyframe that is missing count as the identity. Anything else would need matrix interpolation.
- `transform-origin` is the pivot of a scale or a rotation, with the default of `0 0`. It is measured in the viewport, or in the box of the element when `transform-box` is `fill-box`.
- Timing comes from the duration, the delay (a negative delay starts part way in), the iteration count (`infinite` included), the direction (`reverse`, `alternate` and `alternate-reverse`, where the easing of each interval is reversed with it), the fill mode (`forwards` holds the last value, `backwards` holds the first during the delay) and the timing function: `linear`, `ease`, `ease-in`, `ease-out`, `ease-in-out`, `cubic-bezier()` and `steps()`, also per keyframe. `steps(n)` and `step-end` jump at the end of each piece, `steps(n, jump-start)` and `step-start` at the start, `jump-none` holds both ends and `jump-both` jumps at both. A step is baked as a hold of one piece followed by a ramp of one millisecond to the next value, and a reversed direction turns `jump-start` into `jump-end` and the other way round. Several animations in one `animation` list all run.
- A finite animation without `forwards` goes back to the static value after its end, so a scene that plays once lasts one millisecond longer than its last animation.
- CSS replaces the `transform` of an element with the animated one. The importer keeps the static transform and adds the animation to it, and says so.

### What the animation import reports

What is reported, with the static frame drawn:

| SVG feature | Reason |
|---|---|
| `animate` of `d`, `points`, `width`, `height`, `rx`, `ry` or any other attribute, and `r` on an ellipse | MSX tracks have no channel for it |
| `fill` or `stroke` animations on a group, on a paint that is not a color, with a value that is not a plain color, or together with the opacity of the same paint, and any style animation on a shape that builds to several elements | No single plain color to write to, see [Style animation](#style-animation) |
| `fill-opacity` where the stroke also paints (and `stroke-opacity` where the fill does), `r` on a stroked circle | The fade or scale would not be the same picture |
| `animateTransform` of type `skewX` or `skewY` | No channel |
| `animateMotion` with `calcMode="discrete"` or `"spline"`, with a path that has no length, with an `mpath` that points at anything but a `path` | Not mapped. A `transform` on the path of an `mpath` and `accumulate="sum"` are ignored, with a note |
| `set` or `animate` of `visibility` or `display` with the value `inherit`, and of any attribute that has no channel | Not mapped |
| `begin` that waits for an event (`click`), `id.repeat(2)`, a start that never comes, uneven starts, and an animation without a finite `dur` | A scene has no input to wait for, or no even repeat to bake |
| An animation inside a `mask` or a `marker` | The resolver does not reach those elements |
| `additive="replace"` on an element that has a static `transform` | SMIL would drop the static transform. The importer adds the animation to it and says so |
| CSS `animation` with `paused`, a zero duration, skews, matrices, percentages in `translate`, keyframes whose `transform` lists use different functions, and keyframe properties other than `transform`, `opacity`, `fill-opacity`, `stroke-opacity`, `fill`, `stroke`, `stroke-width` and `stroke-dashoffset` | No channel, or it would need matrix interpolation |

An `end` that waits for an event is ignored, with a note. At most 4,000 wrappers are written, and an animation that would need more than 20,000 keyframes on the scene timeline is left static.

## Filters

A layer carries effects, and a filter that is a chain of single input primitives (`feGaussianBlur`, `feColorMatrix`, `feDropShadow`, `feOffset`) becomes a chain of effects, so the importer reads those and the CSS functions `blur()`, `drop-shadow()`, `grayscale()`, `sepia()`, `saturate()`, `hue-rotate()`, `brightness()`, `contrast()`, `invert()` and `opacity()` that way. A filter that a chain cannot say, with `feFlood`, `feComposite`, `feMerge`, `feBlend`, `feComponentTransfer`, a result that is read twice or out of order, a standard input such as `SourceAlpha`, or a primitive region, becomes one [`graph` effect](layers.md#filter-graph). A filter that works as a chain is never turned into a graph, so files without the new primitives are written as before.

| SVG | Result |
|---|---|
| `feGaussianBlur` with one `stdDeviation`, or two equal ones | A `blur` effect with that radius |
| `feGaussianBlur` with two different values | A `blur_xy` effect. A zero on one axis blurs only the other |
| `feGaussianBlur` with an empty, negative, zero or three or more values | The input passes through, as in resvg |
| `feColorMatrix` of type `matrix` (the default), `saturate`, `hueRotate` or `luminanceToAlpha` | A `color_matrix` effect. `saturate` is held to 0 to 1. A `matrix` needs exactly 20 values, and a missing `values`, a wrong count or an unknown `type` leaves the input unchanged, as in resvg |
| `color-interpolation-filters` | `linear = true` for `linearRGB`, which is the default, and `linear = false` for `sRGB`. The primitive, the filter and the ancestors are read in that order |
| `feDropShadow` | A `drop_shadow` effect. `dx` and `dy` default to 2, `stdDeviation` to 2, the color to `flood-color` and the opacity to `flood-opacity` times the alpha of the color |
| `feOffset` | The content moves by `dx`, `dy` before the effects, which gives the same picture as moving the result |
| A chain of these | The effects apply in order. A primitive reads the previous result, or `SourceGraphic` when it is the first |
| `feFlood` | A `flood` node of a graph. The color is `flood-color` (with `inherit` and `currentColor`, which is the `color` of the filter) and its alpha is multiplied by `flood-opacity` |
| `feComposite` | A `composite` node: `over` (also for an unknown operator), `in`, `out`, `atop`, `xor`, and `arithmetic` with `k1` to `k4` |
| `feMerge` | A `merge` node of its `feMergeNode` inputs |
| `feMorphology` | A `morphology` node. `radius` is one number or two in user units. A missing, empty or invalid radius, one with more than two numbers, and a zero are a radius of 1, as in resvg, and a negative one keeps the default. The node works inside the filter region |
| `feTile` | A `tile` node. It repeats the region of the node it reads. An `feOffset` without a region of its own has the region of the node it reads, which is what makes the usual flood, offset and tile chain work |
| `feConvolveMatrix` | A `convolve_matrix` node, inside the filter region. `order` is one whole number or two above zero, 3 by default, and `kernelMatrix` must hold `order` squared values, or the primitive is skipped as in resvg. The default `divisor` is the sum of the kernel, or 1 when that is zero, and a divisor of zero or a target outside the kernel fall back to the defaults. `edgeMode` is `duplicate` (default), `wrap` or `none`, and `preserveAlpha` is `true` or not. `kernelUnitLength` is not read |
| `feTurbulence` | A `turbulence` node, inside the filter region unless it has one of its own, which is also the tile of stitched noise. `baseFrequency` is one number or two, and 0 0 when it is missing, malformed or negative in either place, as in resvg. `numOctaves` is rounded, a negative count is 1 and the count stops at 255. `seed` is cut toward zero. `type` is `fractalNoise` or else `turbulence`, and `stitchTiles` is `stitch` or not. The frequency does not follow `primitiveUnits` |
| `feDisplacementMap` | A `displacement_map` node of its `in` and `in2`. `scale` is 0 by default, and in `objectBoundingBox` units it is multiplied by the mean of the box sides. `xChannelSelector` and `yChannelSelector` take `R`, `G` or `B`, and anything else is `A` |
| `feDiffuseLighting`, `feSpecularLighting` | A `lighting` node, inside the filter region unless it has one of its own, because the edge of the region is the edge of the surface. The first `feDistantLight`, `fePointLight` or `feSpotLight` child is the light, and a primitive without one is transparent black, as in resvg. `surfaceScale`, `diffuseConstant`, `specularConstant` and `specularExponent` are 1 when they are missing or malformed, the attributes of the light are 0 (the spot exponent is 1), and `limitingConeAngle` is the optional cone. `lighting-color` is a presentation property that is white by default, takes `currentColor`, and loses its alpha. `kernelUnitLength` is not read, and the positions of the light are in user units whatever `primitiveUnits` says |
| `feBlend` | A `blend` node. `mode` takes the blend modes of a layer, and an unknown one (`plus-lighter` included) is `normal` |
| `feComponentTransfer` | A `component_transfer` node. `feFuncR`, `G`, `B` and `A` take `identity`, `table`, `discrete`, `linear` and `gamma`. The last function of a channel wins, and a table without values, with a token that is not a number, or an unknown `type` leaves the channel as it is |
| `in`, `in2`, `result` | Names are read in order. A name no earlier primitive gave, or no `in`, reads the previous result, or the source graphic for the first. `SourceAlpha` is the layer alpha. `BackgroundImage`, `BackgroundAlpha`, `FillPaint` and `StrokePaint` read the source graphic, as resvg does. A result name used twice points at the latest |
| `x`, `y`, `width`, `height` on a primitive | The region of the node, cut to the filter region, and a node whose region lies outside it is transparent. A value that is not given is the filter region's. In `objectBoundingBox` units `x` and `y` are fractions of the box from its corner and `width` and `height` fractions of its size. No attribute, no region. A region without area leaves the filter unsupported |
| `feDropShadow` in a graph | Five nodes and a merge: the alpha of the input, blurred, moved, colored with a flood and put under the input |
| A filter on an empty group | Drawn when the region does not need a box (`userSpaceOnUse`), for example an `feFlood`. With box units there is nothing to measure and the element is not drawn |
| `filterUnits`, `x`, `y`, `width`, `height` | The region, as a clip on the layer. Both units work, the default is minus 10 percent and 120 percent. When the filter gives any of the four, the content is cut to the region too, in a layer of its own inside the filter layer, so that an effect at the edge sees nothing beyond it, as in resvg. A region left at its default holds the content nearly always, and the cut is left out |
| `primitiveUnits="objectBoundingBox"` | `stdDeviation`, `dx` and `dy` scale with the bounding box |
| `xlink:href` on a filter | Attributes and primitives are inherited. A reference to something else is ignored |
| `blur(5px)`, `drop-shadow(2px 3px 4px red)` | One layer each, without a region. `em` follows the font size of the element |
| `grayscale()`, `sepia()`, `saturate()`, `hue-rotate()`, `brightness()`, `contrast()`, `invert()`, `opacity()` | One `color_matrix` layer each, in sRGB. The amount is a number or a percentage and is 1 without one. A negative amount is reported. `grayscale`, `sepia`, `invert` and `opacity` stop at 1, the others can go above. `hue-rotate` takes `deg`, `grad`, `rad` or `turn`, and a bare number is degrees. An amount that changes nothing adds no layer |
| A `url()` that does not resolve, in a list with other filters | That entry is skipped, and the element is drawn with the others, as in resvg |

The element transform sits on the layer outside the filter layer, so distances are in the element's own units. A blur of 4 on an element scaled by 2 blurs by 8 pixels, on every renderer.

An element is not drawn when its only filter does not exist, is not a `filter`, has no primitives, has a region without area, or uses `objectBoundingBox` units on something without area (a vertical line). This follows resvg.

What the graph cannot express is reported and the element is drawn without that filter: `feImage`. The region of a primitive under a transform that rotates or skews is the box that holds the transformed rectangle, and resvg draws that case differently, which shows most in `feTile`.

## Encodings

`import_svg_bytes_with` and the command line read an SVG file from bytes. It can be UTF-8 (with or without a byte order mark), UTF-16 in either byte order (with a mark, or starting with `<` in two bytes), or any encoding the XML declaration names among ASCII, ISO-8859-1, ISO-8859-15, windows-1252 and windows-1251. The text is turned into UTF-8 before it is read, and the declaration is rewritten to say so. A file that names another encoding is refused with an error that says which, instead of being read as if it were UTF-8. Text without a declaration must be valid UTF-8. `import_svg` and `import_svg_with` still take text that is already decoded.

## What is reported and not imported

| SVG feature | Result |
|---|---|
| `filter` with `feImage` | Drawn without that filter |
| `filter` that points at a missing element, at something that is not a `filter`, or at a filter with no primitives or a region without area | The element is not drawn. A missing element or a non-`filter` inside a list that has other working filters is skipped instead |
| `mask` that is not `url(#id)`, a mask in a reference cycle, or `color-interpolation: linearRGB` on a mask | Drawn without it, or read as sRGB |
| `clip-path` that is not `url(#id)`, such as `circle()` | Drawn without it |
| `clip-path` on a child inside a `clipPath` | Ignored |
| A `clip-path` that points at a missing element, at something that is not a `clipPath`, or in a cycle | Drawn without it |
| Animation without a channel and the animations listed under [Animation](#animation) | The static frame is drawn |
| `pattern` paint on a stroke | Fallback color if given, otherwise none |
| A pattern that needs more than 4096 tiles for one shape (1024 when its content reaches past the tile), or that uses itself | The fill is left out, or for a pattern that uses itself the inner use of it |
| A marker that points at a missing element, at something that is not a `marker`, or in a reference cycle | Drawn without it |
| `marker-*` values that are not `url(#id)` | Drawn without markers |
| `foreignObject` | Skipped |
| `image` that is GIF, WebP or compressed SVG (`.svgz`), or points at a web address | Skipped, because MSX holds PNG and JPEG and the importer reads plain SVG |
| Animation inside an SVG `image` | The inner document is drawn as its static frame |
| An SVG `image` that already contains the document it sits in, or sits more than four documents deep | Skipped |
| `image-rendering` other than `auto` and `optimizeQuality` | Drawn with smooth scaling |
| `textPath` that does not point at an element with an outline, or has an unreadable `path` or a path with no length | Its text is skipped, with a warning |
| `textPath` inside a `textPath` | Ignored |
| `rotate`, and decoration lines, on a text on a path | Ignored |
| `spreadMethod` that is not `pad`, `reflect` or `repeat` | Imported as `pad`, with a warning |
| `context-fill` and `context-stroke` outside a marker or a `use` | Painted as none, because there is no context |
| A gradient used through `context-fill` or `context-stroke` | Fitted to the shape that is painted, not to the box of the context element |
| Blend modes beyond the nine above | Drawn normally |
| CSS selectors with sibling combinators (`+`, `~`), pseudo-classes other than `:first-child`, and pseudo-elements | The rule is skipped |
| Spans with different styles on one text line | The style of the line start is used |
| `vector-effect` | Ignored, with a warning when the value is not the initial one |

See [Encodings](#encodings) for files that are not UTF-8. Elements are capped at 200,000 shapes, so an exponentially nested `use` chain cannot run away. A `use` that refers back to itself is skipped.

## In the browser

The site has a [converter page](/convert/) that runs the importer in a WebAssembly build. An SVG is pasted, dropped on the editor or opened from disk. The page shows the `.msx` source the importer wrote, the original drawn by the browser next to the converted scene, and every warning. An animated SVG plays in the converted pane with a play bar, driven by the same frame resolver as `msx animate`. The original runs on the browser's own clock, so the two panes are not in step. The source can be copied or downloaded, and the compiled binary can be downloaded too. The conversion is the same code as `msx import`, and the preview is drawn from the written source parsed back, so the preview shows the file as saved.

The status of each SVG feature is on the [SVG parity](svg-parity.md) page.

## Checking an import

`scripts/svg-compare/` renders SVG files with the importer and the CPU renderer and compares each against reference renderers. The script `compare.py` takes a mode and a folder, `summarize.py` groups the result, and `sidebyside.py` writes a sheet of the importer output, the reference and the difference for chosen files. The scripts need `rsvg-convert`, Pillow and NumPy, and use the resvg test suite as an optional second reference.
