import { describe, expect, it } from 'vitest';

import { label, menuVariants, variants, type Variant } from './hls';

const MASTER = `#EXTM3U
#EXT-X-VERSION:7
#EXT-X-INDEPENDENT-SEGMENTS
#EXT-X-STREAM-INF:BANDWIDTH=3000000,AVERAGE-BANDWIDTH=1500000,RESOLUTION=720x1280,FRAME-RATE=29.970,CODECS="avc1.64001f,mp4a.40.2",VIDEO-RANGE=SDR
720/index.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=6000000,AVERAGE-BANDWIDTH=3000000,RESOLUTION=1080x1920,FRAME-RATE=29.970,CODECS="avc1.640028,mp4a.40.2",VIDEO-RANGE=SDR
1080/index.m3u8
`;

const HDR_MASTER = `#EXTM3U
#EXT-X-STREAM-INF:BANDWIDTH=5000000,RESOLUTION=1920x1080,CODECS="hvc1.2.4.L123.B0,mp4a.40.2",VIDEO-RANGE=HLG
1080-hdr/index.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=3000000,RESOLUTION=1280x720,CODECS="avc1.64001f,mp4a.40.2",VIDEO-RANGE=SDR
720/index.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=6000000,RESOLUTION=1920x1080,CODECS="avc1.640028,mp4a.40.2",VIDEO-RANGE=SDR
1080/index.m3u8
`;

const base = 'https://photos.example/media/KEY/1-1/hls/master.m3u8';

describe('variants', () => {
  it('lists each rendition with its absolute playlist, size and range', () => {
    expect(variants(MASTER, base)).toEqual([
      {
        name: '720',
        url: 'https://photos.example/media/KEY/1-1/hls/720/index.m3u8',
        width: 720,
        height: 1280,
        range: 'SDR',
      },
      {
        name: '1080',
        url: 'https://photos.example/media/KEY/1-1/hls/1080/index.m3u8',
        width: 1080,
        height: 1920,
        range: 'SDR',
      },
    ]);
    expect(variants(HDR_MASTER, base)[0]).toMatchObject({ name: '1080-hdr', range: 'HLG' });
  });

  it('ignores anything that is not a variant', () => {
    expect(variants('#EXTM3U\n#EXT-X-VERSION:7\n', 'https://x.example/m.m3u8')).toEqual([]);
  });

  it('labels renditions by their size and range', () => {
    const v = (name: string, range: Variant['range']): Variant => ({
      name,
      url: '',
      width: 0,
      height: 0,
      range,
    });
    expect(label(v('2160', 'SDR'))).toBe('2160p');
    expect(label(v('1080-hdr', 'PQ'))).toBe('1080p HDR');
  });
});

describe('the quality menu', () => {
  const list = variants(HDR_MASTER, base);

  it('offers one entry per size, smallest first', () => {
    expect(menuVariants(list, false).map(label)).toEqual(['720p', '1080p']);
  });

  it('offers the HDR rendition where the display shows HDR', () => {
    expect(menuVariants(list, true).map(label)).toEqual(['720p', '1080p HDR']);
  });
});
