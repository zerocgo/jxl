package jxl

import (
	stdimage "image"
	"image/color"
	"io"
	"sync"
)

const (
	// Naked JPEG XL codestream magic bytes (RFC / ISO/IEC 18181-1).
	magicCodestream = "\xff\x0a"
	// ISOBMFF JPEG XL container signature box (ISO/IEC 18181-2).
	magicContainer = "\x00\x00\x00\x0cJXL \x0d\x0a\x87\x0a"
)

var registerOnce sync.Once

// RegisterFormat registers both raw JPEG XL codestreams ("\xff\x0a") and
// ISOBMFF JPEG XL containers ("\x00\x00\x00\x0cJXL \x0d\x0a\x87\x0a") with the
// Go standard library image package so image.Decode and image.DecodeConfig can
// decode JPEG XL images automatically.
//
// Calling RegisterFormat more than once is safe and idempotent.
func RegisterFormat() {
	registerOnce.Do(func() {
		stdimage.RegisterFormat("jxl", magicCodestream, decodeStdImage, decodeStdConfig)
		stdimage.RegisterFormat("jxl", magicContainer, decodeStdImage, decodeStdConfig)
	})
}

func decodeStdImage(r io.Reader) (stdimage.Image, error) {
	img, err := DecodeReader(r)
	if err != nil {
		return nil, err
	}
	return img, nil
}

func decodeStdConfig(r io.Reader) (stdimage.Config, error) {
	info, err := ProbeReader(r)
	if err != nil {
		return stdimage.Config{}, err
	}
	return stdimage.Config{
		ColorModel: color.NRGBAModel,
		Width:      int(info.Width),
		Height:     int(info.Height),
	}, nil
}

// DecodeNRGBA decodes the first frame of a JPEG XL image into a standard
// non-premultiplied *image.NRGBA.
func DecodeNRGBA(data []byte) (*stdimage.NRGBA, error) {
	img, err := ImageDecode(data)
	if err != nil {
		return nil, err
	}
	defer img.Close()
	return img.RenderNRGBA(0)
}

// DecodeReader reads all JPEG XL bytes from r and decodes the first frame into
// a standard non-premultiplied *image.NRGBA.
func DecodeReader(r io.Reader) (*stdimage.NRGBA, error) {
	data, err := io.ReadAll(r)
	if err != nil {
		return nil, err
	}
	return DecodeNRGBA(data)
}

// ProbeReader reads all JPEG XL bytes from r and returns its ImageInfo header
// metadata without rendering pixels.
func ProbeReader(r io.Reader) (ImageInfo, error) {
	data, err := io.ReadAll(r)
	if err != nil {
		return ImageInfo{}, err
	}
	return Probe(data)
}

// RenderNRGBA renders the keyframe at frameIndex directly into a newly
// allocated standard non-premultiplied *image.NRGBA.
func (o *Image) RenderNRGBA(frameIndex uint) (*stdimage.NRGBA, error) {
	info := o.Info()
	if frameIndex >= info.FrameCount {
		return nil, JxlErrorFrameOutOfRange{Frame: frameIndex, Count: info.FrameCount}
	}
	out := stdimage.NewNRGBA(stdimage.Rect(0, 0, int(info.Width), int(info.Height)))
	if _, err := o.RenderRgbaInto(frameIndex, out.Pix); err != nil {
		return nil, err
	}
	return out, nil
}

// RenderCroppedNRGBA renders the requested crop region of the keyframe at
// frameIndex directly into a newly allocated standard non-premultiplied
// *image.NRGBA.
func (o *Image) RenderCroppedNRGBA(frameIndex uint, crop CropRegion) (*stdimage.NRGBA, error) {
	info := o.Info()
	if frameIndex >= info.FrameCount {
		return nil, JxlErrorFrameOutOfRange{Frame: frameIndex, Count: info.FrameCount}
	}
	if crop.Width == 0 || crop.Height == 0 ||
		uint64(crop.X)+uint64(crop.Width) > uint64(info.Width) ||
		uint64(crop.Y)+uint64(crop.Height) > uint64(info.Height) {
		return nil, JxlErrorInvalidCrop{
			X:           crop.X,
			Y:           crop.Y,
			Width:       crop.Width,
			Height:      crop.Height,
			ImageWidth:  info.Width,
			ImageHeight: info.Height,
		}
	}
	out := stdimage.NewNRGBA(stdimage.Rect(0, 0, int(crop.Width), int(crop.Height)))
	if _, err := o.RenderCroppedRgbaInto(frameIndex, crop, out.Pix); err != nil {
		return nil, err
	}
	return out, nil
}
