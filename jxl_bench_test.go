package jxl

import "testing"

func BenchmarkProbe(b *testing.B) {
	initTestLib(b)
	b.ResetTimer()
	for b.Loop() {
		if _, err := Probe(sampleJXL); err != nil {
			b.Fatalf("Probe: %v", err)
		}
	}
}

func BenchmarkDecodeAndRenderRgbaInto(b *testing.B) {
	initTestLib(b)
	info, err := Probe(sampleJXL)
	if err != nil {
		b.Fatalf("Probe: %v", err)
	}
	dst := make([]byte, info.Width*info.Height*4)
	b.ResetTimer()
	for b.Loop() {
		img, err := ImageDecode(sampleJXL)
		if err != nil {
			b.Fatalf("ImageDecode: %v", err)
		}
		if _, err := img.RenderRgbaInto(0, dst); err != nil {
			img.Close()
			b.Fatalf("RenderRgbaInto: %v", err)
		}
		img.Close()
	}
}

func BenchmarkRenderRgbaInto(b *testing.B) {
	initTestLib(b)
	img, err := ImageDecode(sampleJXL)
	if err != nil {
		b.Fatalf("ImageDecode: %v", err)
	}
	defer img.Close()

	info := img.Info()
	dst := make([]byte, info.Width*info.Height*4)
	b.ResetTimer()
	for b.Loop() {
		if _, err := img.RenderRgbaInto(0, dst); err != nil {
			b.Fatalf("RenderRgbaInto: %v", err)
		}
	}
}
