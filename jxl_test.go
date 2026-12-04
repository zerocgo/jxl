package jxl

import (
	"bytes"
	"errors"
	"os"
	"path/filepath"
	"testing"

	scarf "github.com/ekesti/scarf/runtime"
)

// Minimal valid JPEG XL codestream from jxl-oxide's own fixture.
var sampleJXL = []byte{
	0xff, 0x0a, 0x30, 0x54, 0x10, 0x09, 0x08, 0x06, 0x01, 0x00, 0x78, 0x00,
	0x4b, 0x38, 0x41, 0x3c, 0xb6, 0x3a, 0x51, 0xfe, 0x00, 0x47, 0x1e, 0xa0,
	0x85, 0xb8, 0x27, 0x1a, 0x48, 0x45, 0x84, 0x1b, 0x71, 0x4f, 0xa8, 0x3e,
	0x8e, 0x30, 0x03, 0x92, 0x84, 0x01,
}

func testLibPath(t testing.TB) string {
	t.Helper()
	if p := os.Getenv("SCARF_TEST_LIB"); p != "" {
		return p
	}
	return filepath.Join("target", "release", scarf.PlatformLibFilename(DefaultLibName))
}

func initDefaultForTest(t testing.TB) {
	t.Helper()
	SetDefaultOptions(scarf.WithPath(testLibPath(t)))
	if err := Init(); err != nil {
		t.Fatalf("Init: %v", err)
	}
}

func TestProbeAndDecode(t *testing.T) {
	initDefaultForTest(t)

	info, err := Probe(sampleJXL)
	if err != nil {
		t.Fatalf("Probe: %v", err)
	}
	if info.Width == 0 || info.Height == 0 {
		t.Fatalf("unexpected dimensions: %+v", info)
	}
	if info.FrameCount != 1 {
		t.Fatalf("FrameCount = %d, want 1", info.FrameCount)
	}
	if info.IsAnimated {
		t.Fatalf("IsAnimated = true, want false")
	}

	wantLen := uint(info.Width) * uint(info.Height) * 4

	nrgba, err := DecodeNRGBA(sampleJXL)
	if err != nil {
		t.Fatalf("DecodeNRGBA: %v", err)
	}
	if nrgba.Bounds().Dx() != int(info.Width) || nrgba.Bounds().Dy() != int(info.Height) {
		t.Fatalf("bounds = %v, want %dx%d", nrgba.Bounds(), info.Width, info.Height)
	}
	if uint(len(nrgba.Pix)) != wantLen {
		t.Fatalf("len(Pix) = %d, want %d", len(nrgba.Pix), wantLen)
	}
	if !info.HasAlpha {
		for i := 3; i < len(nrgba.Pix); i += 4 {
			if nrgba.Pix[i] != 255 {
				t.Fatalf("alpha byte at %d = %d, want 255", i, nrgba.Pix[i])
			}
		}
	}

	raw, err := DecodeRgba(sampleJXL)
	if err != nil {
		t.Fatalf("DecodeRgba: %v", err)
	}
	defer raw.Close()
	if !bytes.Equal(raw.Bytes(), nrgba.Pix) {
		t.Fatalf("DecodeRgba bytes differ from DecodeNRGBA")
	}
}

func TestImageObjectAndRenderInto(t *testing.T) {
	initDefaultForTest(t)

	img, err := ImageDecode(sampleJXL)
	if err != nil {
		t.Fatalf("ImageDecode: %v", err)
	}
	defer img.Close()

	info := img.Info()
	wantLen := uint(info.Width) * uint(info.Height) * 4

	dst := make([]byte, wantLen)
	frameInfo, err := img.RenderRgbaInto(0, dst)
	if err != nil {
		t.Fatalf("RenderRgbaInto: %v", err)
	}
	if frameInfo.Width != info.Width || frameInfo.Height != info.Height || frameInfo.ByteLen != wantLen {
		t.Fatalf("frameInfo = %+v, want %dx%d (%d bytes)", frameInfo, info.Width, info.Height, wantLen)
	}
	if frameInfo.DurationMs != 0 {
		t.Fatalf("DurationMs = %d, want 0", frameInfo.DurationMs)
	}

	owned, err := img.RenderRgba(0)
	if err != nil {
		t.Fatalf("RenderRgba: %v", err)
	}
	defer owned.Close()
	if !bytes.Equal(owned.Bytes(), dst) {
		t.Fatalf("RenderRgba bytes differ from RenderRgbaInto")
	}

	nrgba, err := img.RenderNRGBA(0)
	if err != nil {
		t.Fatalf("RenderNRGBA: %v", err)
	}
	if !bytes.Equal(nrgba.Pix, dst) {
		t.Fatalf("RenderNRGBA pixels differ from RenderRgbaInto")
	}
}

func TestTypedErrors(t *testing.T) {
	initDefaultForTest(t)

	img, err := ImageDecode(sampleJXL)
	if err != nil {
		t.Fatalf("ImageDecode: %v", err)
	}
	defer img.Close()

	info := img.Info()
	wantLen := uint(info.Width) * uint(info.Height) * 4

	// BufferTooSmall
	_, err = img.RenderRgbaInto(0, make([]byte, 4))
	var tooSmall JxlErrorBufferTooSmall
	if !errors.As(err, &tooSmall) || tooSmall.Need != wantLen || tooSmall.Got != 4 {
		t.Fatalf("expected JxlErrorBufferTooSmall{Need:%d Got:4}, got %T (%v)", wantLen, err, err)
	}

	// FrameOutOfRange
	_, err = img.RenderRgbaInto(1, make([]byte, wantLen))
	var oob JxlErrorFrameOutOfRange
	if !errors.As(err, &oob) || oob.Frame != 1 || oob.Count != 1 {
		t.Fatalf("expected JxlErrorFrameOutOfRange{Frame:1 Count:1}, got %T (%v)", err, err)
	}

	_, err = img.RenderRgba(2)
	var oobOwned JxlErrorFrameOutOfRange
	if !errors.As(err, &oobOwned) || oobOwned.Frame != 2 || oobOwned.Count != 1 {
		t.Fatalf("expected JxlErrorFrameOutOfRange{Frame:2 Count:1}, got %T (%v)", err, err)
	}

	_, err = img.RenderNRGBA(1)
	var oobNRGBA JxlErrorFrameOutOfRange
	if !errors.As(err, &oobNRGBA) || oobNRGBA.Frame != 1 || oobNRGBA.Count != 1 {
		t.Fatalf("expected JxlErrorFrameOutOfRange from RenderNRGBA, got %T (%v)", err, err)
	}

	// Invalid bytes return JxlErrorDecode
	_, err = Probe([]byte("not a valid jxl"))
	var decodeErr JxlErrorDecode
	if !errors.As(err, &decodeErr) {
		t.Fatalf("expected JxlErrorDecode from Probe, got %T (%v)", err, err)
	}

	_, err = ImageDecode([]byte{})
	var emptyErr JxlErrorDecode
	if !errors.As(err, &emptyErr) {
		t.Fatalf("expected JxlErrorDecode from ImageDecode(empty), got %T (%v)", err, err)
	}

	_, err = DecodeNRGBA([]byte("broken"))
	var nrgbaErr JxlErrorDecode
	if !errors.As(err, &nrgbaErr) {
		t.Fatalf("expected JxlErrorDecode from DecodeNRGBA, got %T (%v)", err, err)
	}
}
