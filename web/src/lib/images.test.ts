import { describe, expect, it } from 'vitest';

import { HDR_MEDIA, picture, placeholderUrl, urlFor, type Image } from './images';

const src = (size: number, format: string, hdr = false) => ({
  url: `/media/k/1-1/${size}.${format}${hdr ? '?hdr' : ''}`,
  size: String(size),
  format,
  width: size,
  hdr,
});

const image: Image = {
  width: 1600,
  height: 1067,
  placeholder: null,
  sources: [800, 400, 1600].flatMap((w) => [src(w, 'jpeg'), src(w, 'webp'), src(w, 'avif')]),
};

describe('picture sources', () => {
  it('offers AVIF and WebP with every size, and JPEG as the image', () => {
    const p = picture(image)!;
    expect(p.sources.map((s) => s.type)).toEqual(['image/avif', 'image/webp']);
    expect(p.sources[0].srcset).toBe(
      '/media/k/1-1/400.avif 400w, /media/k/1-1/800.avif 800w, /media/k/1-1/1600.avif 1600w',
    );
    expect(p.src).toBe('/media/k/1-1/400.jpeg');
    expect(p.srcset.split(', ')).toHaveLength(3);
    expect(p.width).toBe(1600);
    expect(p.hdr).toBe(false);
  });

  it('offers HDR versions to HDR displays only, before the SDR ones', () => {
    const p = picture({
      ...image,
      sources: [...image.sources, src(800, 'avif', true), src(800, 'jpeg', true)],
    })!;
    expect(p.sources[0]).toMatchObject({ type: 'image/avif', media: HDR_MEDIA });
    expect(p.sources[1]).toMatchObject({ type: 'image/jpeg', media: HDR_MEDIA });
    expect(p.sources.slice(2).every((s) => s.media === undefined)).toBe(true);
    expect(p.srcset).not.toContain('?hdr');
    expect(p.hdr).toBe(true);
  });

  it('picks a size for preloading', () => {
    expect(urlFor(image, 700)).toBe('/media/k/1-1/800.jpeg');
    expect(urlFor(image, 5000)).toBe('/media/k/1-1/1600.jpeg');
  });

  it('has no picture or placeholder without data', () => {
    expect(picture({ ...image, sources: [] })).toBeUndefined();
    expect(placeholderUrl(image)).toBeUndefined();
  });
});
