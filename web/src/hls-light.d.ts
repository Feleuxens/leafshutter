// hls.js's light build leaves out subtitles, alternative audio tracks and
// DRM, which Leafshutter's streams don't use. Its API is the full build's.
declare module 'hls.js/light' {
  export * from 'hls.js';
  export { default } from 'hls.js';
}
