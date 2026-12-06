// Zoom and pan for the full-resolution view: the maths, kept free of the
// DOM so it can be tested.

export interface View {
  /** Image pixels per screen pixel. */
  scale: number;
  /** Where the image's top left corner is, in screen pixels. */
  x: number;
  y: number;
}

export interface Size {
  width: number;
  height: number;
}

/** The whole image, centred in the frame. */
export function fit(image: Size, frame: Size): View {
  const scale = Math.min(frame.width / image.width, frame.height / image.height, 1);
  return {
    scale,
    x: (frame.width - image.width * scale) / 2,
    y: (frame.height - image.height * scale) / 2,
  };
}

/** Zooms by `factor` around a point on screen, which stays where it is.
 * The scale stays between fitting the frame and four screen pixels per
 * image pixel. */
export function zoomAt(
  view: View,
  factor: number,
  point: { x: number; y: number },
  image: Size,
  frame: Size,
): View {
  const min = fit(image, frame).scale;
  const scale = Math.min(Math.max(view.scale * factor, min), 4);
  const applied = scale / view.scale;
  return clamp(
    {
      scale,
      x: point.x - (point.x - view.x) * applied,
      y: point.y - (point.y - view.y) * applied,
    },
    image,
    frame,
  );
}

/** Keeps the image covering the frame where it is larger, and centred
 * where it is smaller. */
export function clamp(view: View, image: Size, frame: Size): View {
  const axis = (pos: number, length: number, room: number) =>
    length <= room ? (room - length) / 2 : Math.min(0, Math.max(room - length, pos));
  return {
    scale: view.scale,
    x: axis(view.x, image.width * view.scale, frame.width),
    y: axis(view.y, image.height * view.scale, frame.height),
  };
}
