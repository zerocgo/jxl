### jxl

[![CI](https://github.com/zerocgo/jxl/actions/workflows/ci.yml/badge.svg)](https://github.com/zerocgo/jxl/actions/workflows/ci.yml)
[![Go Reference](https://pkg.go.dev/badge/github.com/zerocgo/jxl.svg)](https://pkg.go.dev/github.com/zerocgo/jxl)

Zero-`cgo` Go bindings for [`jxl-oxide`](https://github.com/tirr-c/jxl-oxide) powered by [`scarf`](https://github.com/ekesti/scarf).

Probes and decodes JPEG XL images (still and animated, grayscale, RGB, RGBA, and CMYK) to RGBA8 buffers or `*image.NRGBA` with `CGO_ENABLED=0` across 64-bit `linux`, `darwin`, and `windows` (`amd64` and `arm64`).

#### Usage

```sh
go get github.com/zerocgo/jxl
```

```go
info, err := jxl.Probe(jxlBytes)
if err != nil {
	log.Fatal(err)
}

img, err := jxl.DecodeNRGBA(jxlBytes)
if err != nil {
	log.Fatal(err)
}

// Decode once and render keyframes directly into caller-allocated slices:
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
```

For zero-copy reads backed by Rust memory, call `jxl.DecodeRgba(data)` or `dec.RenderRgba(frameIndex)` to receive a `*runtime.OwnedBytes` view, or `dec.RenderRgbaInto(frameIndex, dst)` to render directly into a Go slice.

### License

[MIT](LICENSE). Made by [Ray](https://github.com/so1ve) & [Ekesti Labs](https://github.com/ekesti) with ♥️
