// What the user gave to import: a build code, as upstream's import tab
// checks it while it is typed (importCodeHandle), the XML of a build, one
// of this app's links with the code after `#build=`, or a link to a build
// on another site, to download first.

import { type BuildLink, buildLink } from "./buildSites.ts";

export type Import = { valid: true; detail: string; args: { code: string } | { xml: string } | { link: BuildLink } } | { valid: false; detail: string };

const bad: Import = { valid: false, detail: "Invalid input" };

// Upstream's codes: zlib data in base64, with - and _ for + and /
async function inflate(code: string): Promise<string | null> {
  const b64 = code.replace(/\s+/g, "").replace(/-/g, "+").replace(/_/g, "/").replace(/=+$/, "");
  if (!b64 || !/^[A-Za-z0-9+/]+$/.test(b64)) return null;
  try {
    const bytes = Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
    const stream = new Blob([bytes]).stream().pipeThrough(new DecompressionStream("deflate"));
    return await new Response(stream).text();
  } catch {
    return null;
  }
}

const isBuild = (xml: string) => /<PathOfBuilding[\s>]/.test(xml);

export async function readImport(text: string): Promise<Import | null> {
  let t = text.trim();
  if (!t) return null;
  if (t.startsWith("<")) return isBuild(t) ? { valid: true, detail: "XML is valid", args: { xml: t } } : bad;
  const site = buildLink(t);
  if (site) return { valid: true, detail: `URL is valid (${site.label})`, args: { link: site } };
  const link = t.match(/#build=(\S+)$/);
  if (link) {
    try {
      t = decodeURIComponent(link[1]);
    } catch {
      return bad;
    }
  }
  const xml = await inflate(t);
  return xml && isBuild(xml) ? { valid: true, detail: "Code is valid", args: { code: t } } : bad;
}
