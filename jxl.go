package jxl

import stdimage "image"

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
