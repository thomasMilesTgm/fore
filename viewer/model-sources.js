import { GOLF_VARIANTS } from "./golf-variants.js";
import { fetchResponse } from './download.js';
// Keep these revisions in step with scripts/fetch-models. No robot assets ship with the page.
export const MODEL_SOURCES = {
  rebot_arm: {
    path: 'urdf/ReBot_Arm_DM.urdf',
    remote: 'https://raw.githubusercontent.com/Seeed-Projects/reBot-DevArm/' +
      'afdbca95a088a2510375db7808abb2e0a36ac44b/Rebot_Arm_description/DM/',
  },
  rpo: {
    path: 'urdf/rpo.urdf',
    remote: 'https://raw.githubusercontent.com/Roboparty/roboto_origin/' +
      'd94afba45ef029c5f77a268751ee638cc64c84d0/modules/rpo_description/',
  },
};

// A local server can have models even on a non-localhost name. Try its URDF first, then the
// pinned upstream source. Relative mesh names resolve beside whichever URDF actually loaded.
export async function modelSource(name, base = document.baseURI, fetcher = fetch) {
  if (GOLF_VARIANTS[name]) {
    const source = await modelSource('rpo', base, fetcher);
    return { ...source, text: source.text.replace('</robot>', GOLF_VARIANTS[name] + '</robot>') };
  }
  if (name === 'golf-ball') return { url: new URL('models/golf-ball/ball.urdf', base).href,
    text: `<robot name="golf-ball"><link name="ball"><visual><geometry><sphere radius="0.021335"/></geometry></visual><collision><geometry><sphere radius="0.021335"/></geometry></collision></link></robot>` };
  const source = MODEL_SOURCES[name];
  if (!source) throw new Error(`Unknown model: ${name}`);
  const local = new URL(`models/${name}/${source.path}`, base).href;
  let failure;
  for (const url of [local, new URL(source.path, source.remote).href]) {
    try {
      const response = await fetchResponse(url, fetcher, 15000);
      const text = await response.text();
      if (!/<robot[\s>]/.test(text)) throw new Error('Invalid URDF');
      return { url, text };
    } catch (error) { failure = error; }
  }
  throw new Error(`URDF: ${failure.message}`, { cause: failure });
}
