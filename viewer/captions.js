// Caption times are seconds from the recording's first frame, like the playback slider.
export function captionAt(captions, time) {
  const index = captions.findLastIndex(caption => caption.t <= time);
  if (index < 0) return { text: "", opacity: 0 };
  const caption = captions[index];
  const end = Math.min(caption.t + 12, captions[index + 1]?.t ?? Infinity);
  const remaining = end - time;
  return { text: remaining > 0 ? caption.text : "", opacity: Math.max(0, Math.min(1, remaining)) };
}

export async function loadCaptions(recordingUrl) {
  const url = new URL(recordingUrl, location.href);
  if (!url.pathname.endsWith(".jsonl.gz")) return [];
  url.pathname = url.pathname.replace(/\.jsonl\.gz$/, ".captions.json");
  try {
    const response = await fetch(url);
    if (!response.ok) return [];
    const captions = await response.json();
    if (!Array.isArray(captions) || !captions.every((caption, i) =>
      caption && Number.isFinite(caption.t) && caption.t >= 0 && typeof caption.text === "string" &&
      (i === 0 || caption.t > captions[i - 1].t))) return [];
    return captions;
  } catch {
    // Captions are optional; an unavailable sidecar must not interrupt playback.
    return [];
  }
}
