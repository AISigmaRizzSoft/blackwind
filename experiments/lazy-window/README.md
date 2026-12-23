# Experiment 3: lazy window

**Question:** can an app send its layout instead of pixels, and have the compositor lay it out and draw
it? Is that better than an ordinary buffer, and is it safe?

**Answer:** yes. The pixels are identical, resizing no longer waits for the app, and large windows use far
less memory. Small windows gain no memory, and drawing cost needs a stricter limit than used here.

![The same scene drawn by the compositor at two sizes](result.png)

One 2.5 KB scene, drawn by the compositor at two sizes. The app was not contacted for the second. The
checkered picture is a buffer node: pixels supplied by the app, standing in for video or custom drawing.

```bash
cargo build --release && ./target/release/bench
cargo test
```

Linux only; needs `fonts-dejavu-core`. The benchmark takes about 20 seconds.

## Results

Medians in milliseconds, from two runs on a 4-core cloud VM. All drawing is done by the CPU.

| Window | Mode | Resize | Resize, app busy 100 ms | Click to new frame | Redraw, unchanged | Memory, 4 windows |
|---|---|---:|---:|---:|---:|---:|
| 800x600 | buffer | 1.0–1.1 | 102 | 1.0 | 0.1–0.2 | 101 MiB |
| | lazy | 0.4–0.5 | 0.4–0.5 | 0.8 | 0.4–0.5 | 107 MiB |
| 1920x1080 | buffer | 2.9–5.6 | 105–108 | 2.5–5.2 | 0.7–0.8 | 174 MiB |
| | lazy | 1.1–1.2 | 1.1–1.2 | 1.4 | 1.1 | 131 MiB |
| 3840x2160 | buffer | 19–20 | 120–122 | 18–19 | 6.9–7.2 | 459 MiB |
| | lazy | 3.7–3.9 | 3.8 | 4.1–4.2 | 3.7–3.8 | 226 MiB |

Memory covers the compositor and all four apps, including the compositor's own output. Both modes use the
same renderer. Buffer mode gets favourable treatment: its buffers are allocated once and never
reallocated.

## What this means

- **The best result is resizing.** The scene holds layout rules, not positions, so a busy or hung app
  still resizes smoothly.
- **Memory savings grow with window size.** At 800x600 the extra font copy in the compositor costs more
  than the buffers it replaces.
- **Redrawing an unchanged window can cost more** (up to 1080p here), because there are no finished
  pixels to copy. The real compositor should redraw only damaged areas, and may cache some windows.
- These are CPU numbers. A GPU changes all of them, so measure again once there is a GPU renderer.

## Findings for the real design

- **Share fonts, and send each one once.** The first version parsed the font for every scene. That made
  lazy mode use *more* memory than buffers and took clicks to 31 ms at 800x600.
- **Clicks must carry the window size the user saw.** After a lazy resize the app doesn't know the current
  layout. Here it lays out again at that size before deciding what was clicked.
- **App code in the layout breaks the resize benefit.** Custom layout managers in GTK, or resize handlers
  in Qt, can't run in the compositor. Those parts must wait for the app or use a buffer node. How many
  real apps do this is not measured.

## Safety

The tests cover each of these:

- 200,000 randomly damaged scenes: no crash, none slow. About a quarter were still valid and got drawn.
- Limits on nodes, depth, total text and painted area. Total text matters because thousands of nodes can
  point at the same text.
- Scenes must be sealed so they can't change after checking. Pixel files must be sealed against
  shrinking, because reading a file that shrank kills the reader.
- An unknown version or refused scene falls back to a buffer, with the same pixels.

**Two gaps:**

- The costliest scene that passes every limit took 51–64 ms at 1920x1080, about four frames at 60 Hz.
  The real limit must be on drawing *time*, with slow windows moved to buffers.
- Font files from apps are parsed inside the compositor and were not attacked here. Prefer fonts already
  installed on the system, and parse any others in a separate process.
