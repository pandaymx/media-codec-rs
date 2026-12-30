import init, {
  blur_image_png,
  decode_thumbhash_png,
  inspect_image,
  perceptual_score,
  score_grade,
  smart_crop_image,
  transcode_image,
  version,
} from './pkg/mcodec_wasm.js';

let readyPromise = null;

async function ensureInit() {
  if (!readyPromise) {
    readyPromise = init();
  }
  await readyPromise;
}

function base64ToBytes(b64) {
  const bin = atob(b64);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}

self.onmessage = async (ev) => {
  const { id, type, payload } = ev.data;
  try {
    await ensureInit();
    if (type === 'init') {
      self.postMessage({ id, ok: true, result: { version: version() } });
      return;
    }

    if (type === 'inspect') {
      const json = inspect_image(payload.bytes, payload.aspectRatio);
      const info = JSON.parse(json);
      const thPng = decode_thumbhash_png(base64ToBytes(info.thumbhash_base64));
      self.postMessage(
        { id, ok: true, result: { info, thumbhashPng: thPng.buffer } },
        [thPng.buffer],
      );
      return;
    }

    if (type === 'process') {
      const t0 = performance.now();
      let outBytes;
      let mime = 'image/png';
      let ext = 'png';
      let ssim = null;
      let grade = null;

      if (payload.mode === 'blur') {
        outBytes = blur_image_png(payload.bytes, payload.blurMode, payload.blurDiv);
        mime = 'image/png';
        ext = 'png';
      } else {
        const format = payload.format;
        const lossless = payload.lossless;
        mime =
          format === 'avif'
            ? 'image/avif'
            : format === 'jpeg'
              ? 'image/jpeg'
              : format === 'webp'
                ? 'image/webp'
                : 'image/png';
        ext = format === 'jpeg' ? 'jpg' : format;

        if (payload.mode === 'crop') {
          outBytes = smart_crop_image(
            payload.bytes,
            payload.aspectRatio,
            format,
            payload.quality,
            lossless,
            payload.maxSide,
            payload.targetKb,
            payload.minSsim,
          );
        } else {
          outBytes = transcode_image(
            payload.bytes,
            format,
            payload.quality,
            lossless,
            payload.maxSide,
            payload.targetKb,
            payload.minSsim,
            payload.pngColors,
            payload.pngDither,
            payload.avifSpeed,
            payload.autoOrient,
            payload.convertIcc,
          );
          if (format !== 'avif' && payload.maxSide === 0) {
            try {
              ssim = perceptual_score(payload.bytes, outBytes);
              grade = score_grade(ssim);
            } catch {
              ssim = null;
            }
          }
        }
      }

      const elapsedMs = performance.now() - t0;
      const copy = new Uint8Array(outBytes);
      self.postMessage(
        {
          id,
          ok: true,
          result: { buffer: copy.buffer, mime, ext, elapsedMs, ssim, grade },
        },
        [copy.buffer],
      );
      return;
    }

    throw new Error(`Unknown worker message type: ${type}`);
  } catch (err) {
    self.postMessage({ id, ok: false, error: err instanceof Error ? err.message : String(err) });
  }
};
