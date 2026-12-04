package jxl

import (
	"bytes"
	"context"
	"encoding/binary"
	"errors"
	stdimage "image"
	"image/color"
	"os"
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

func wrapISOBMFF(codestream []byte) []byte {
	var buf bytes.Buffer
	buf.WriteString(magicContainer)
	buf.WriteString("\x00\x00\x00\x14ftypjxl \x00\x00\x00\x00jxl ")
	var boxLen [4]byte
	binary.BigEndian.PutUint32(boxLen[:], uint32(8+len(codestream)))
	buf.Write(boxLen[:])
	buf.WriteString("jxlc")
	buf.Write(codestream)
	return buf.Bytes()
}

func initTestLib(t testing.TB) {
	t.Helper()
	if libPath := os.Getenv("SCARF_TEST_LIB"); libPath != "" {
		if err := Init(scarf.WithPath(libPath)); err != nil {
			t.Fatalf("Init: %v", err)
		}
		return
	}
	if err := Init(); err != nil {
		if os.Getenv("SCARF_REQUIRE_EMBEDDED") != "" {
			t.Fatalf("Init (embedded): %v", err)
		}
		t.Skipf("SCARF_TEST_LIB not set and embedded library unavailable: %v", err)
	}
}

func TestProbeAndDecode(t *testing.T) {
	initTestLib(t)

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
	initTestLib(t)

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

func TestRenderCroppedRgbaAndErrors(t *testing.T) {
	initTestLib(t)

	img, err := ImageDecode(sampleJXL)
	if err != nil {
		t.Fatalf("ImageDecode: %v", err)
	}
	defer img.Close()

	info := img.Info()
	full, err := img.RenderNRGBA(0)
	if err != nil {
		t.Fatalf("RenderNRGBA: %v", err)
	}

	cropW := max(info.Width/2, 1)
	cropH := max(info.Height/2, 1)
	cropX := min(uint32(1), info.Width-cropW)
	cropY := min(uint32(1), info.Height-cropH)
	crop := CropRegion{X: cropX, Y: cropY, Width: cropW, Height: cropH}

	wantLen := uint(crop.Width) * uint(crop.Height) * 4
	dst := make([]byte, wantLen)
	frameInfo, err := img.RenderCroppedRgbaInto(0, crop, dst)
	if err != nil {
		t.Fatalf("RenderCroppedRgbaInto: %v", err)
	}
	if frameInfo.Width != crop.Width || frameInfo.Height != crop.Height || frameInfo.ByteLen != wantLen {
		t.Fatalf("cropped frameInfo = %+v, want %dx%d (%d bytes)", frameInfo, crop.Width, crop.Height, wantLen)
	}

	for y := range int(crop.Height) {
		for x := range int(crop.Width) {
			off := (y*int(crop.Width) + x) * 4
			got := color.NRGBA{R: dst[off], G: dst[off+1], B: dst[off+2], A: dst[off+3]}
			want := full.NRGBAAt(int(crop.X)+x, int(crop.Y)+y)
			if got != want {
				t.Fatalf("cropped pixel (%d,%d) = %+v, want %+v", x, y, got, want)
			}
		}
	}

	ownedCrop, err := img.RenderCroppedRgba(0, crop)
	if err != nil {
		t.Fatalf("RenderCroppedRgba: %v", err)
	}
	defer ownedCrop.Close()
	if !bytes.Equal(ownedCrop.Bytes(), dst) {
		t.Fatalf("RenderCroppedRgba bytes differ from RenderCroppedRgbaInto")
	}

	croppedNRGBA, err := img.RenderCroppedNRGBA(0, crop)
	if err != nil {
		t.Fatalf("RenderCroppedNRGBA: %v", err)
	}
	if !bytes.Equal(croppedNRGBA.Pix, dst) {
		t.Fatalf("RenderCroppedNRGBA pixels differ from RenderCroppedRgbaInto")
	}

	// Ensure full-frame render still works after cropped render.
	afterFull, err := img.RenderNRGBA(0)
	if err != nil {
		t.Fatalf("RenderNRGBA after crop: %v", err)
	}
	if !bytes.Equal(afterFull.Pix, full.Pix) {
		t.Fatalf("full-frame pixels changed after cropped render")
	}

	// BufferTooSmall for cropped render
	_, err = img.RenderCroppedRgbaInto(0, crop, make([]byte, 2))
	var tooSmall JxlErrorBufferTooSmall
	if !errors.As(err, &tooSmall) || tooSmall.Need != wantLen || tooSmall.Got != 2 {
		t.Fatalf("expected JxlErrorBufferTooSmall{Need:%d Got:2}, got %T (%v)", wantLen, err, err)
	}

	// InvalidCrop cases
	badCrops := []CropRegion{
		{X: 0, Y: 0, Width: 0, Height: 1},
		{X: 0, Y: 0, Width: 1, Height: 0},
		{X: info.Width, Y: 0, Width: 1, Height: 1},
		{X: 0, Y: info.Height, Width: 1, Height: 1},
		{X: 1, Y: 0, Width: info.Width, Height: 1},
		{X: ^uint32(0), Y: 0, Width: 2, Height: 1},
	}
	for _, bad := range badCrops {
		_, err = img.RenderCroppedRgbaInto(0, bad, make([]byte, len(full.Pix)))
		var invalidCrop JxlErrorInvalidCrop
		if !errors.As(err, &invalidCrop) {
			t.Fatalf("RenderCroppedRgbaInto(%+v): expected JxlErrorInvalidCrop, got %T (%v)", bad, err, err)
		}
		if invalidCrop.ImageWidth != info.Width || invalidCrop.ImageHeight != info.Height {
			t.Fatalf("InvalidCrop image dims = %dx%d, want %dx%d",
				invalidCrop.ImageWidth, invalidCrop.ImageHeight, info.Width, info.Height)
		}

		_, err = img.RenderCroppedRgba(0, bad)
		if !errors.As(err, &invalidCrop) {
			t.Fatalf("RenderCroppedRgba(%+v): expected JxlErrorInvalidCrop, got %T (%v)", bad, err, err)
		}

		_, err = img.RenderCroppedNRGBA(0, bad)
		if !errors.As(err, &invalidCrop) {
			t.Fatalf("RenderCroppedNRGBA(%+v): expected JxlErrorInvalidCrop, got %T (%v)", bad, err, err)
		}
	}
}

func TestDecodeRgbaAsync(t *testing.T) {
	initTestLib(t)

	syncBytes, err := DecodeRgba(sampleJXL)
	if err != nil {
		t.Fatalf("DecodeRgba: %v", err)
	}
	defer syncBytes.Close()

	asyncBytes, err := DecodeRgbaAsync(context.Background(), sampleJXL)
	if err != nil {
		t.Fatalf("DecodeRgbaAsync: %v", err)
	}
	defer asyncBytes.Close()

	if !bytes.Equal(asyncBytes.Bytes(), syncBytes.Bytes()) {
		t.Fatalf("DecodeRgbaAsync bytes differ from DecodeRgba")
	}

	// Invalid bytes propagate JxlErrorDecode asynchronously
	_, err = DecodeRgbaAsync(context.Background(), []byte("not a valid jxl"))
	var decErr JxlErrorDecode
	if !errors.As(err, &decErr) {
		t.Fatalf("DecodeRgbaAsync(invalid): expected JxlErrorDecode, got %T (%v)", err, err)
	}

	// Pre-canceled context returns context.Canceled immediately
	ctx, cancel := context.WithCancel(context.Background())
	cancel()
	_, err = DecodeRgbaAsync(ctx, sampleJXL)
	if !errors.Is(err, context.Canceled) {
		t.Fatalf("DecodeRgbaAsync(canceled): got %v, want context.Canceled", err)
	}
}

func TestReaderAndStdlibRegisterFormat(t *testing.T) {
	initTestLib(t)

	// Idempotent registration
	RegisterFormat()
	RegisterFormat()

	wantInfo, err := Probe(sampleJXL)
	if err != nil {
		t.Fatalf("Probe: %v", err)
	}
	wantImg, err := DecodeNRGBA(sampleJXL)
	if err != nil {
		t.Fatalf("DecodeNRGBA: %v", err)
	}

	cases := []struct {
		name string
		data []byte
	}{
		{name: "codestream", data: sampleJXL},
		{name: "isobmff", data: wrapISOBMFF(sampleJXL)},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			info, err := ProbeReader(bytes.NewReader(tc.data))
			if err != nil {
				t.Fatalf("ProbeReader: %v", err)
			}
			if info != wantInfo {
				t.Fatalf("ProbeReader = %+v, want %+v", info, wantInfo)
			}

			gotReader, err := DecodeReader(bytes.NewReader(tc.data))
			if err != nil {
				t.Fatalf("DecodeReader: %v", err)
			}
			if !bytes.Equal(gotReader.Pix, wantImg.Pix) {
				t.Fatalf("DecodeReader pixels differ from DecodeNRGBA")
			}

			cfg, format, err := stdimage.DecodeConfig(bytes.NewReader(tc.data))
			if err != nil {
				t.Fatalf("image.DecodeConfig: %v", err)
			}
			if format != "jxl" {
				t.Fatalf("image.DecodeConfig format = %q, want %q", format, "jxl")
			}
			if cfg.Width != int(wantInfo.Width) || cfg.Height != int(wantInfo.Height) {
				t.Fatalf("image.DecodeConfig dims = %dx%d, want %dx%d", cfg.Width, cfg.Height, wantInfo.Width, wantInfo.Height)
			}
			if cfg.ColorModel != color.NRGBAModel {
				t.Fatalf("image.DecodeConfig ColorModel = %v, want color.NRGBAModel", cfg.ColorModel)
			}

			decoded, format, err := stdimage.Decode(bytes.NewReader(tc.data))
			if err != nil {
				t.Fatalf("image.Decode: %v", err)
			}
			if format != "jxl" {
				t.Fatalf("image.Decode format = %q, want %q", format, "jxl")
			}
			nrgba, ok := decoded.(*stdimage.NRGBA)
			if !ok {
				t.Fatalf("image.Decode returned %T, want *image.NRGBA", decoded)
			}
			if !bytes.Equal(nrgba.Pix, wantImg.Pix) {
				t.Fatalf("image.Decode pixels differ from DecodeNRGBA")
			}
		})
	}
}

func TestTypedErrors(t *testing.T) {
	initTestLib(t)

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
