### jxl

[![CI](https://github.com/zerocgo/jxl/actions/workflows/ci.yml/badge.svg)](https://github.com/zerocgo/jxl/actions/workflows/ci.yml)
[![Go Reference](https://pkg.go.dev/badge/github.com/zerocgo/jxl.svg)](https://pkg.go.dev/github.com/zerocgo/jxl)

Zero-`cgo` Go bindings for [`jxl-oxide`](https://github.com/tirr-c/jxl-oxide) powered by [`scarf`](https://github.com/ekesti/scarf).

Probes and decodes JPEG XL images (still and animated, grayscale, RGB, RGBA, Display-P3, AdobeRGB, CMYK, and wide-gamut ICC profiles) with pure-Rust [`moxcms`](https://github.com/awxkee/moxcms) color management (zero C `lcms2` dependency) into RGBA8 buffers or `*image.NRGBA` with `CGO_ENABLED=0` across 64-bit `linux`, `darwin`, and `windows` (`amd64` and `arm64`).

#### Usage

```sh
go get github.com/zerocgo/jxl
```

```go
// Register with Go stdlib image.Decode / image.DecodeConfig
// (supports both raw codestreams and ISOBMFF containers):
jxl.RegisterFormat()
stdImg, format, err := image.Decode(bytes.NewReader(jxlBytes))
if err != nil {
	log.Fatal(err)
}
_, _ = stdImg, format

// Probe metadata or decode directly from bytes / io.Reader:
info, err := jxl.Probe(jxlBytes)
if err != nil {
	log.Fatal(err)
}

img, err := jxl.DecodeNRGBA(jxlBytes)
if err != nil {
	log.Fatal(err)
}

// Non-blocking cancellable async decode with context.Context:
ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
defer cancel()
asyncRgba, err := jxl.DecodeRgbaAsync(ctx, jxlBytes)
if err != nil {
	log.Fatal(err)
}
defer asyncRgba.Close()

// Decode once and render full keyframes or cropped regions directly into caller slices:
dec, err := jxl.ImageDecode(jxlBytes)
if err != nil {
	log.Fatal(err)
}
defer dec.Close()

buf := make([]byte, dec.Info().Width*dec.Info().Height*4)
for i := range dec.Info().FrameCount {
	frame, err := dec.RenderRgbaInto(i, buf)
	if err != nil {
		log.Fatal(err)
	}
	_ = frame.DurationMs
}

crop := jxl.CropRegion{X: 0, Y: 0, Width: 64, Height: 64}
cropped, err := dec.RenderCroppedNRGBA(0, crop)
if err != nil {
	log.Fatal(err)
}
_ = cropped
```

For zero-copy reads backed by Rust memory, call `jxl.DecodeRgba(data)`, `jxl.DecodeRgbaAsync(ctx, data)`, `dec.RenderRgba(frameIndex)`, or `dec.RenderCroppedRgba(frameIndex, crop)` to receive a `*scarf.OwnedBytes` view, or `dec.RenderRgbaInto` / `dec.RenderCroppedRgbaInto` to render directly into a Go slice.

#### Benchmarks

Measured on Linux `amd64` (Ryzen 7 PRO 8840HS, Go 1.27.3 `CGO_ENABLED=0`, release `cdylib` with `lto = "fat"`, reproducible via `just bench`):

| Workload | Time/op | Go Heap Allocs |
| --- | ---: | ---: |
| `Probe` JXL header | `1.52 µs` | `0 B` (`0 allocs`) |
| `Image.RenderRgbaInto` (decoded handle) | `497 µs` | `0 B` (`0 allocs`) |
| `ImageDecode` + `RenderRgbaInto` | `4.93 ms` | `123 B` (`5 allocs`) |

### License

[MIT](LICENSE). Made by [Ray](https://github.com/so1ve) & [Ekesti Labs](https://github.com/ekesti) with ♥️
