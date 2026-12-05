import { describe, expect, it } from 'vitest';

import { label, variants } from './hls';

const MASTER = `#EXTM3U
#EXT-X-VERSION:7
#EXT-X-INDEPENDENT-SEGMENTS
#EXT-X-STREAM-INF:BANDWIDTH=3000000,AVERAGE-BANDWIDTH=1500000,RESOLUTION=720x1280,FRAME-RATE=29.970,CODECS="avc1.64001f,mp4a.40.2",VIDEO-RANGE=SDR
720/index.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=6000000,AVERAGE-BANDWIDTH=3000000,RESOLUTION=1080x1920,FRAME-RATE=29.970,CODECS="avc1.640028,mp4a.40.2",VIDEO-RANGE=SDR
1080/index.m3u8
`;

describe('variants', () => {
  it('lists each rendition with its absolute playlist and size', () => {
    const base = 'https://photos.example/media/KEY/1-1/hls/master.m3u8';
    expect(variants(MASTER, base)).toEqual([
      {
        name: '720',
        url: 'https://photos.example/media/KEY/1-1/hls/720/index.m3u8',
        width: 720,
        height: 1280,
      },
      {
        name: '1080',
        url: 'https://photos.example/media/KEY/1-1/hls/1080/index.m3u8',
        width: 1080,
        height: 1920,
      },
    ]);
  });

  it('ignores anything that is not a variant', () => {
    expect(variants('#EXTM3U\n#EXT-X-VERSION:7\n', 'https://x.example/m.m3u8')).toEqual([]);
  });

  it('labels renditions by their name', () => {
    expect(label({ name: '2160', url: '', width: 3840, height: 2160 })).toBe('2160p');
  });
});
