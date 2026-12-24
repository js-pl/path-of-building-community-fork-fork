// The sites that hold build codes (Modules/BuildSiteTools.lua): which links
// are theirs, and downloading the code of one. A page can read an answer
// only from a site that allows it (CORS), which few do: for the others the
// raw code opens in a tab, to copy from there.

type Site = { label: string; match: RegExp; id: RegExp; raw: string };

const site = (label: string, match: RegExp, id: RegExp, raw: string): Site => ({ label, match, id, raw });

const sites: Site[] = [
  site("Maxroll", /^https:\/\/maxroll\.gg\/poe\/pob\/./, /maxroll\.gg\/poe\/pob\/(.+)$/, "https://maxroll.gg/poe/api/pob/"),
  site("pob.codes", /^https:\/\/pob\.codes\/b\/./, /pob\.codes\/b\/([^?\s]+)/, "https://api.pob.codes/*/raw"),
  site("pobb.in", /^https:\/\/pobb\.in\/./, /pobb\.in\/(.+)$/, "https://pobb.in/pob/"),
  site("PoeNinja", /^https:\/\/poe\.ninja\/(poe1\/)?pob\/\w/, /poe\.ninja\/(?:poe1\/)?pob\/(\w+)$/, "https://poe.ninja/poe1/pob/raw/"),
  site("Pastebin.com", /^https:\/\/pastebin\.com\/\w/, /pastebin\.com\/(\w+)$/, "https://pastebin.com/raw/"),
  site("PastebinP.com", /^https:\/\/pastebinp\.com\/\w/, /pastebinp\.com\/(\w+)$/, "https://pastebinp.com/raw/"),
  site("Rentry.co", /^https:\/\/rentry\.co\/\w/, /rentry\.co\/(\w+)$/, "https://rentry.co/paste/*/raw"),
  site("poedb.tw", /^https:\/\/poedb\.tw\/./, /poedb\.tw\/pob\/(.+)$/, "https://poedb.tw/pob/*/raw"),
];

export type BuildLink = { label: string; raw: string };

// A link to a build on one of the sites, also as YouTube and Google
// redirect to it, and where its raw code is
export function buildLink(text: string): BuildLink | null {
  let t = text.trim();
  const redirect = t.match(/^https:\/\/www\.(?:youtube\.com\/redirect\?|google\.com\/url\?)(.+)$/);
  if (redirect) t = new URLSearchParams(redirect[1]).get("q") ?? t;
  if (/\s/.test(t)) return null;
  for (const s of sites) {
    const id = s.match.test(t) ? t.match(s.id)?.[1] : undefined;
    if (id) return { label: s.label, raw: s.raw.includes("*") ? s.raw.replace("*", id) : s.raw + id };
  }
  return null;
}

// The site cannot be read from a page, or not reached
export class CannotDownload extends Error {
  link: BuildLink;
  constructor(link: BuildLink) {
    super(`This page may not download from ${link.label}.`);
    this.link = link;
  }
}

export async function downloadBuild(link: BuildLink, get: typeof fetch = fetch): Promise<string> {
  let r: Response;
  try {
    r = await get(link.raw, { credentials: "omit", referrerPolicy: "no-referrer" });
  } catch {
    throw new CannotDownload(link);
  }
  if (!r.ok) throw new Error(`${link.label} has no build at this link (${r.status}).`);
  return (await r.text()).trim();
}
